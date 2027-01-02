# Flint Installer (Android)

A tiny one-screen app that installs the Flint firmware on a CMF Watch Pro 2 or Watch 3 Pro over
Bluetooth, for people who do not have a computer handy. It carries the latest Flint app.bin (only the
bytes that differ from the stock app.bin of the same model - about 1 MB of the ~3 MB image), pairs
with the watch on first use (the pairing challenge Nothing X uses: `AT GETSECRET` + `0x8047/0x8048`),
reconnects with the saved authkey afterwards, and runs the same OTA transfer the desktop client does
(`0x9052`/`0x9040`, then the watch pulls its ranges frame by frame). The protocol code is a port of
cmf-watch-utils' `cmf_watch.py` + `ota_client.py` (AGPL-3.0 upstream - this port is a clean-room
reimplementation from the documented wire format in docs/ota.md and the frame/crypto constants, not a
copy of their code).

## Build

    uv run python android-installer/build_apk.py

Needs what's already on the build machine: JDK 21, the Android SDK (platforms/android-35 +
build-tools for aapt2/d8/zipalign/apksigner), and a cmf-watch-utils checkout for the stock app.bin
($CMF_WATCH_UTILS). No Gradle, no network. The script extracts the differing ranges, compiles the
Java sources, packages and signs `flint-installer.apk` (self-signed with `flint-installer.keystore`,
created on first run - keep it, or Android will refuse updates signed with a different key).

## Use

1. Close Nothing X (it holds the watch's Bluetooth connection and would fight the installer).
2. Open the app, tap "Find my watch", then "Install Flint".
3. Keep the phone near the watch and the app open. The watch reboots when done; Flint shows as
   `<version>-flint` in Settings > About.

Like every install path here, the first run on a real watch should be watched closely - this has been
verified by build and protocol review, not yet by a phone-to-watch transfer.
