# Flint firmware (CMF Watch Pro 2 / 3 Pro)

Flint is a firmware for the CMF Watch Pro 2 and Watch 3 Pro, built on the latest upstream
[Ember](https://github.com/fmctools/cmf-watch-sdk) shell (`firmwares/ember`) with three Flint-only changes:

1. **Phone Call restored on both watches** (dialer, contacts, recents, incoming-call popup path).
2. **Exercise + Exercise Records restored on the Watch Pro 2 only**, without its 19 `.ajs` animation
   videos (the GO screen renders without them; `/NAND2:` keeps its 48 MB).
3. **Vibration in 10 % steps on the Watch Pro 2** — Settings > Haptic is Off, then 10 %, 20 % … 100 %,
   with scaled preview buzzes; the bundled App Loader is **version 9** (ongoing-activity chip +
   hiding installed apps).

Everything else is Ember's: the stock Stopwatch/Timers/Alarms, hidden installed apps, the ongoing chip,
the figOS music screen, quick settings, page dots, Google Sans fonts, and `/NAND2:`.

This repository tracks upstream Ember **commit-for-commit**: the `sync-ember` workflow
(`.github/workflows/sync-ember.yml`) merges every new `fmctools/cmf-watch-sdk@main` commit every 30
minutes, refreshes Flint's stub copies, and triggers a rebuild. The `flint` workflow
(`.github/workflows/flint.yml`) tests, builds, and publishes draft releases carrying the full OTA
images, TEMP-only Actions images, and the standalone `loader-v9.wp2app`. Binaries are release assets
only — never committed.

Build locally: `scripts/build-fw flint --ota` (needs stock firmware from cmf-watch-utils; see
`docs/firmwares.md`, "Flint"). Flashing goes through the stock OTA client
(`tools/ota_client.py` in cmf-watch-utils) with the full `fw-flint-*.bin`.

Testing: WP2 features verified on a physical Watch Pro 2 (2026-12-27; rebases since then are
emulator-verified). **The Watch 3 Pro build is not hardware-tested.**
