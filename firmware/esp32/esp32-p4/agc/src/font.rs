//! Smooth anti-aliased text for the P4 Crow UI: Inter, pre-rasterized.
//!
//! Same approach as the S3 CrowPanel crate (`../../esp32-s3/crowpanel`,
//! `src/font.rs` + `build.rs` + `assets/`): the glyphs are rasterized at
//! BUILD time into an atlas — the firmware never parses a font and never
//! rasterizes a curve. At runtime this module only looks glyphs up in the
//! atlas and blits coverage bytes:
//!
//! - Colour themes (Light/Dark): coverage alpha-blends the ink colour
//!   over whatever pixel is already in the framebuffer.
//! - E-ink: coverage >= 50% paints ink, anything less stays paper —
//!   pure 1-bit, no greys.
//!
//! Layout convention (kept from the old 5x7 bitmap font so no call
//! site changes meaning): `draw_text` takes the CAP TOP as `y`, and
//! `text_width` is the right edge of the last glyph's ink. Scales are
//! the legacy 1..8 numbers: scale 2 is body text, 3 sub-values, 4
//! live kW, 5 hero values, 8 the battery SoC. The em size per scale
//! is chosen so Inter's cap height matches the old glyph height
//! (7 px * scale); scale 2 renders Regular, scale >= 3 SemiBold.
//!
//! Per-size atlases: the P4 Crow UI runs at two physical sizes and the
//! atlas is baked per size (build.rs) — the glyphs at 1280x800 are
//! rasterized at their physical sizes, not the 800x480 bitmaps scaled
//! 1.6x. At 1280x800 the native hi-res layout (`crow_hires.rs`) draws
//! in physical coordinates, so its scales are baked as-is; the atlas
//! covers the physical scales each size requests:
//! - 800x480 (identity): 2, 3, 4, 5, 8 — same as the S3.
//! - 1280x800 (hi-res native + scaled backport for host tests):
//!   2, 3, 4, 5, 6, 8, 9, 13, 14.
//! - Host builds (the renderer draws both sizes in one binary):
//!   the union, 2, 3, 4, 5, 6, 8, 9, 13, 14.
//! Scales 13 and 14 only ever render a percentage (the battery SoC),
//! so they alone only bake digits + '%'. Scales 8 and 9 bake the
//! FULL charset: they render hero values like "6.53 KW", which are
//! full strings — the tests caught this (see build.rs).
//!
//! The screens are all-caps by writing their labels in caps; the
//! font itself preserves case. The Network screen edits
//! case-sensitive MQTT credentials, so scales 2-5 bake lowercase +
//! the keyboard symbol layer (build.rs `CHARSET_TEXT`) and neither
//! `text_width` nor `draw_text` uppercases — what was typed is what
//! shows. Larger scales bake A-Z only, as before.

use open_solar_esp32_common::fb::Fb;
use open_solar_esp32_common::font::Font;

/// Coverage atlas baked by build.rs (one u8 per pixel, row-major).
static ATLAS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/atlas.bin"));

// Generated lookup table (`GlyphMeta`, `glyph_meta`) — see build.rs.
include!(concat!(env!("OUT_DIR"), "/atlas.rs"));

/// Em size in px for a legacy scale: round(scale * 7 / 0.7275),
/// where 0.7275 is Inter's cap-height fraction (1490/2048).
/// Integer form: round(scale * 2800 / 291).
pub const fn em_px(scale: u8) -> i32 {
    (scale as i32 * 2800 + 145) / 291
}

/// Cap height in px for a legacy scale (Inter cap 1490/2048 em).
pub const fn cap_px(scale: u8) -> i32 {
    em_px(scale) * 1490 / 2048
}

/// The pre-rasterized Inter atlas as a `Font`: the firmware never
/// parses a font and never rasterizes a curve at runtime — it only
/// looks glyphs up in the build-time atlas and blits coverage bytes.
#[derive(Default, Clone, Copy)]
pub struct AtlasFont;

impl Font for AtlasFont {
    /// Pixel width of `s` at `scale`: the right edge of the last glyph's
    /// ink (no trailing advance), matching the old fixed-width metric's
    /// convention so centred/right-aligned call sites keep working.
    fn text_width(&self, s: &str, scale: u8) -> usize {
        let mut pen = 0.0f32;
        let mut right = 0.0f32;
        for ch in s.chars() {
            let Some(m) = glyph_meta(scale, ch) else {
                debug_assert!(
                    false,
                    "agc crow: glyph {ch:?} not in atlas at scale {scale}"
                );
                continue;
            };
            right = right.max(pen + m.dx as f32 + m.w as f32);
            pen += m.advance;
        }
        if right <= 0.0 {
            0
        } else {
            right.ceil() as usize
        }
    }

    /// Draw `s` with its cap-top at (`x`, `y`). In colour themes each
    /// coverage byte alpha-blends over the framebuffer; in E-ink mode
    /// (`fb.mono`) coverage >= 128 paints ink and anything less is left
    /// alone, so the output stays pure black-on-white.
    ///
    /// Unlike `Fb::text`, this draws into ANY framebuffer — the AGC
    /// crate shares one `Fb<BitmapFont>` between the wireframe UI and
    /// the Crow UI, and the Crow text goes through this font, not the
    /// framebuffer's own.
    fn draw_text<G: Font>(&self, fb: &mut Fb<G>, x: i32, y: i32, s: &str, scale: u8, color: u16) {
        let baseline = y + cap_px(scale);
        let mut pen = x as f32;
        for ch in s.chars() {
            let Some(m) = glyph_meta(scale, ch) else {
                debug_assert!(
                    false,
                    "agc crow: glyph {ch:?} not in atlas at scale {scale}"
                );
                continue;
            };
            if m.w > 0 && m.h > 0 {
                let ox = (pen + m.dx as f32).round() as i32;
                let oy = (baseline as f32 + m.dy as f32).round() as i32;
                let base = m.offset as usize;
                let w = m.w as usize;
                for row in 0..m.h as usize {
                    for col in 0..w {
                        let cov = ATLAS[base + row * w + col];
                        if cov == 0 {
                            continue;
                        }
                        if fb.mono {
                            if cov >= 128 {
                                fb.pixel(ox + col as i32, oy + row as i32, color);
                            }
                        } else {
                            fb.blend_pixel(ox + col as i32, oy + row as i32, color, cov);
                        }
                    }
                }
            }
            pen += m.advance;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHARSET: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789 .:%/-+()<>=°·!▲▼✓—,;";

    #[test]
    fn scale_sizes_match_old_glyph_heights() {
        // Old 5x7 glyph height was 7 px * scale; Inter cap height must
        // land on the same pixels (em = round(scale*7/0.7275)).
        assert_eq!(em_px(2), 19);
        assert_eq!(em_px(3), 29);
        assert_eq!(em_px(4), 38);
        assert_eq!(em_px(5), 48);
        assert_eq!(em_px(6), 58);
        assert_eq!(em_px(8), 77);
        assert_eq!(em_px(13), 125);
        assert_eq!(cap_px(2), 13);
        assert_eq!(cap_px(3), 21);
        assert_eq!(cap_px(5), 34);
        assert_eq!(cap_px(6), 42);
        assert_eq!(cap_px(8), 56);
        assert_eq!(cap_px(13), 90);
    }

    #[test]
    fn atlas_covers_the_ui_charset() {
        // Host builds bake the union of both physical sizes' scales,
        // so the host renderer can draw 800x480 and 1280x800 from one
        // binary. ESP builds bake only their own size's scales.
        for scale in [2u8, 3, 4, 5, 6, 8, 9] {
            for ch in CHARSET.chars() {
                let m = glyph_meta(scale, ch);
                assert!(m.is_some(), "missing {ch:?} at scale {scale}");
                let m = m.unwrap();
                assert!(m.advance > 0.0, "zero advance {ch:?} at scale {scale}");
                if ch != ' ' {
                    assert!(m.w > 0 && m.h > 0, "empty outline {ch:?} at scale {scale}");
                    // Some ink somewhere in the bitmap.
                    let base = m.offset as usize;
                    let has_ink = ATLAS[base..base + m.w as usize * m.h as usize]
                        .iter()
                        .any(|&c| c > 0);
                    assert!(has_ink, "blank glyph {ch:?} at scale {scale}");
                }
            }
        }
        // Scale 8 is the full charset too: at 1280x800 it renders
        // logical scale 5 (hero values), which are full strings.
        // Only scale 13 is percentage-only (plus "—" for the no-live-SoC hero).
        for scale in [13u8, 14] {
            for ch in "0123456789%—".chars() {
                assert!(
                    glyph_meta(scale, ch).is_some(),
                    "missing {ch:?} at scale {scale}"
                );
            }
        }
        // Lowercase + symbol layer baked at text scales (Network
        // keyboard); hero scales stay A-Z only.
        for scale in [2u8, 3, 4, 5] {
            for ch in "abcdefghijklmnopqrstuvwxyz@#$^&*_[]{}'\"?\\`~|".chars() {
                let m = glyph_meta(scale, ch);
                assert!(m.is_some(), "missing {ch:?} at scale {scale}");
                assert!(m.unwrap().advance > 0.0);
            }
        }
        assert!(glyph_meta(6, 'a').is_none());
    }

    #[test]
    fn text_width_is_proportional_and_monotonic() {
        assert_eq!(AtlasFont.text_width("", 2), 0);
        assert!(AtlasFont.text_width("AB", 2) > 0);
        assert!(AtlasFont.text_width("WWWWW", 2) > AtlasFont.text_width("IIIII", 2));
        assert!(AtlasFont.text_width("AB", 5) > AtlasFont.text_width("AB", 2));
        // Scale 8/13 only bake digits + '%' (they only ever render a
        // percentage), so compare widths with a percentage there.
        assert!(AtlasFont.text_width("82%", 8) > AtlasFont.text_width("82%", 5));
        assert!(AtlasFont.text_width("82%", 13) > AtlasFont.text_width("82%", 8));
        // Case is preserved (passwords are case-sensitive): lowercase
        // measures with its own advances, not the uppercase ones.
        assert!(AtlasFont.text_width("solar", 2) > 0);
        assert_ne!(
            AtlasFont.text_width("solar", 2),
            AtlasFont.text_width("SOLAR", 2)
        );
    }
}
