"""Builds android-installer/flint-installer.apk: the patched app.bin of each model, as the byte ranges
that differ from the stock app.bin (the rest is identical to stock, so the installer serves zeros there
and rebuilds the full app.bin in memory before the OTA transfer asks for its ranges).

Needs what this machine already has: JDK 21, the Android SDK build-tools (aapt2, d8, zipalign,
apksigner) and platforms/android-35/android.jar. No network, no Gradle:

    uv run python android-installer/build_apk.py

The ranges are computed at the app.bin level, not over the OTA container: the patched app.bin is bigger
than the stock's and the stub sits past its end (docs/ota.md), so the container lengths differ. What the
watch pulls is the container - but only TEMP.bin (which holds app.bin, res_e and the fonts) and a short
range near its end differ, and on the watch's side that is an app.bin-length question the OTA protocol
answers by itself: it asks for ranges of the new image and the host serves them. The assets therefore
carry the whole patched app.bin (the stock one is what the watch already has; the installer serves the
new one offset-for-offset past the stock length as well), compressed by the APK. Flint images come from
target/flint/app-wp2.bin / app-wp3.bin (`wp2apps build firmwares/flint`).

Defaults for the stock app.bin: cmf-watch-utils' dumps (JX402_V1.0.0.73.bin / JX402_w3pro_V1.0.1.77.bin)
unpacked with fwkit via wp2apps.paths, its checkout taken from $CMF_WATCH_UTILS or ../../.sdk/cmf-watch-utils.
"""

import argparse
import os
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent


def ranges(a: bytes, b: bytes, gap: int = 4096) -> list[tuple[int, int]]:
    """Byte ranges where a differs from b (beyond b's end counts as differing: the stub lives there),
    merged across gaps of at most `gap` equal bytes."""
    n = max(len(a), len(b))
    out: list[tuple[int, int]] = []
    start = prev = None
    for i in range(n):
        if (a[i] if i < len(a) else 0) != (b[i] if i < len(b) else 0):
            if start is None:
                start = i
            elif i - prev > gap:
                out.append((start, prev - start + 1))
                start = i
            prev = i
    if start is not None:
        out.append((start, prev - start + 1))
    return out


def extract(fw: Path, stock: bytes, assets: Path, model: str) -> tuple[int, int]:
    a, b = fw.read_bytes(), stock
    rs = ranges(a, b)
    (assets / f"{model}.idx").write_text("".join(f"{o} {n}\n" for o, n in rs))
    (assets / f"{model}.bin").write_bytes(b"".join(a[o:o + n] for o, n in rs))
    return len(a), sum(n for _, n in rs)


def run(cmd: list[str]) -> None:
    print("+", " ".join(cmd), flush=True)
    subprocess.run(cmd, check=True)


def main() -> None:
    ap = argparse.ArgumentParser()
    utils = Path(os.environ.get("CMF_WATCH_UTILS", ROOT.parent.parent / ".sdk" / "cmf-watch-utils"))
    ap.add_argument("--sdk", default=str(Path(os.environ["LOCALAPPDATA"]) / "Android" / "Sdk"))
    ap.add_argument("--key", default=str(HERE / "flint-installer.keystore"), help="signing keystore (created if missing)")
    args = ap.parse_args()
    sdk = Path(args.sdk)
    bt = sorted((sdk / "build-tools").iterdir())[-1]
    android_jar = sdk / "platforms" / "android-35" / "android.jar"
    out = HERE / "build"
    assets = out / "assets"
    assets.mkdir(parents=True, exist_ok=True)
    sys.path.insert(0, str(ROOT / "src"))
    os.environ.setdefault("CMF_WATCH_UTILS", str(utils))
    from wp2apps import paths  # unpacks the stock images' app.bin (fwkit, in cmf-watch-utils)
    for model, stock_fn in (("wp2", paths.stock_app), ("wp3", paths.stock_app_wp3)):
        fw = ROOT / "target/flint" / f"app-{model}.bin"
        stock = stock_fn()
        total, differ = extract(fw, stock, assets, model)
        print(f"{model}: app.bin {len(stock)} -> {total} bytes, {differ} differ from stock "
              f"-> {differ / 1e6:.1f} MB of assets")
    run([str(bt / "aapt2.exe"), "compile", "--dir", str(HERE / "res"), "-o", str(out / "res.zip")])
    gen = out / "gen"
    run([str(bt / "aapt2.exe"), "link", "-o", str(out / "gen.apk"), "-I", str(android_jar),
         "--manifest", str(HERE / "AndroidManifest.xml"), "--java", str(gen), str(out / "res.zip")])
    java_srcs = [str(gen / "com/flint/installer/R.java")]
    java_srcs += [str(p) for p in sorted((HERE / "src").rglob("*.java"))]
    classes = out / "classes"
    classes.mkdir(exist_ok=True)
    run(["javac", "-source", "17", "-target", "17", "-cp", str(android_jar), "-d", str(classes), *java_srcs])
    run(["java", "-cp", str(bt / "lib" / "d8.jar"), "com.android.tools.r8.D8",
         "--release", "--min-api", "26", "--lib", str(android_jar),
         "--output", str(out), *[str(p) for p in sorted(classes.rglob("*.class"))]])
    run([str(bt / "aapt2.exe"), "link", "-o", str(out / "base.apk"), "-I", str(android_jar),
         "--manifest", str(HERE / "AndroidManifest.xml"), "-A", str(assets),
         "--auto-add-overlay", str(out / "res.zip")])
    base = zipfile.ZipFile(out / "base.apk", "a")
    base.write(out / "classes.dex", "classes.dex")
    base.close()
    run([str(bt / "zipalign.exe"), "-p", "4", str(out / "base.apk"), str(out / "aligned.apk")])
    key = Path(args.key)
    if not key.exists():
        run(["keytool", "-genkeypair", "-keystore", str(key), "-storepass", "flintinstaller",
             "-keypass", "flintinstaller", "-alias", "flint", "-keyalg", "RSA", "-keysize", "2048",
             "-validity", "10000", "-dname", "CN=Flint Installer, OU=Flint, O=Flint, C=XX"])
    apk = HERE / "flint-installer.apk"
    run([str(bt / "apksigner.bat"), "sign", "--ks", str(key), "--ks-pass", "pass:flintinstaller",
         "--key-pass", "pass:flintinstaller", "--out", str(apk), str(out / "aligned.apk")])
    run([str(bt / "apksigner.bat"), "verify", "--verbose", str(apk)])
    print(f"built {apk} ({apk.stat().st_size / 1e6:.1f} MB)")


if __name__ == "__main__":
    main()
