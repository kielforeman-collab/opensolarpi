# Font assets (build-time inputs only)

The firmware renders text from a **pre-rasterized glyph atlas**
baked at build time by `build.rs`. These TTF files are inputs to
that step — they are NOT included in the firmware binary, and no
font parsing happens on the S3 at runtime.

## Files

- `Inter-Regular-subset.ttf` (9,768 bytes) — body text (legacy scale 2)
- `Inter-SemiBold-subset.ttf` (9,712 bytes) — values and headers (scale >= 3)

Both are subsets of [Inter](https://rsms.me/inter/) (SIL Open Font
License 1.1), cut to the 103 glyphs the UI uses: printable ASCII
plus `° · — ▲ ▼ ✓`. Inter is used because it is a clean,
open-licensed UI face with true small-size legibility; the subsets
keep the flash cost of the source fonts near zero (the atlas itself
is ~130 KB of coverage bytes — see the build log).

## Reproducing the subsets

From a full Inter install (the sources used here came from
`~/workspace/photocraft/assets/fonts/`):

```sh
TEXT=$(python3 -c "print(''.join(chr(c) for c in range(0x20,0x7f)) + '°·—▲▼✓')")
python3 -m fontTools.subset Inter-Regular.ttf --text="$TEXT" \
  --output-file=Inter-Regular-subset.ttf \
  --no-hinting --layout-features= --notdef-outline --recommended-glyphs --name-IDs=
python3 -m fontTools.subset Inter-SemiBold.ttf --text="$TEXT" \
  --output-file=Inter-SemiBold-subset.ttf \
  --no-hinting --layout-features= --notdef-outline --recommended-glyphs --name-IDs=
```

Hinting is dropped (the atlas is rendered unhinted at exact pixel
sizes) and layout features are stripped (the UI is all-caps with no
ligatures). If a new character is ever needed on screen, add it to
the `--text` set, re-run the subset, and add it to `CHARSET` in
`build.rs` — the host tests fail loudly on a missing glyph.
