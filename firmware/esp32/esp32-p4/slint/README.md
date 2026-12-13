# Slint — ESP32-P4 Slint GUI variant (formerly `muse`)

Renamed from `muse` to `slint` on Dec 12, 2026 (Kiel): `muse` was the
Dec 8 head-to-head codename; the variant is named for its framework.
OTA variant id is now `slint-p4` (was `muse-p4`).

This folder holds Wintermute's implementation of the OpenSolarPi ESP32 light
monitor, built per `../PLAN.md`.

- Work starts only after Kiel has reviewed the plan.
- Everything in here belongs to this implementation; do not touch `../gemini/`.
  **No cheating:** do not read `../gemini/` — no looking in the other folder
  until Kiel compares the two.
- Mark assumptions clearly. Do not invent Modbus register maps, board/display
  SKUs, or generator-start capability — those need live hardware verification
  (see PLAN.md §10–§11).
- GUI reference: `../reference/gui-preview.html` is an export of the exact
  approved preview. Match it exactly — screens, layout, labels, colours,
  sizes, and behaviour. The values in it are SAMPLE data, not real readings;
  reproduce the presentation, not the numbers.

## Borrowed from Gemini (2026-12-08, branch `muse/borrow-gemini`)

Kiel compared the two implementations, lifted the no-peeking rule above,
and asked for Gemini's stronger ideas to be folded in here. The patterns
were reimplemented fresh against our crates — no Gemini code was copied:
timestamp staleness (`STALE_AFTER_MS`, per-domain poll timestamps),
the compile-time generator lock + authorize gate + always-visible banner,
the OTA signing policy (RSA-3072 only, no silent updates — policy only,
no apply code), the test discipline (model-crate tests for staleness,
slider clamps, lock refusal, CRC-16), and embedded subset fonts
(DejaVu Sans subsets built for our exact glyph set, `assets/fonts/`).
The Battery screen overflow at 1280x800 found in the same comparison
was fixed in this branch too.

## Host tests

One command runs every firmware host suite (all variants + shared
crates, no ESP toolchain needed):

```sh
bash firmware/esp32/build.sh --test
```

Slint's own suites: `cargo test --lib --target x86_64-unknown-linux-gnu`
in this folder (action transitions in `src/actions.rs` — shared by
firmware and simulator — plus `ui_glue` view mapping), and
`cargo test` in `simulator/` (touch-deadlock regression, `push_state`
honesty: stale dashes, generator lock, MQTT masking, OTA
install-only-when-verified-newer, structural renders of every screen
and theme, drawer-reachability / no-bottom-tab-bar guard). Renders
are asserted structurally, not byte-compared — animation timing makes
PNG bytes nondeterministic; run the simulator binary to eyeball them.
