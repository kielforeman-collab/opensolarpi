//! Smooth anti-aliased text for the CrowPanel UI: Inter, pre-rasterized.
//!
//! The glyphs are rasterized at BUILD time (build.rs renders the Inter
//! subsets in `assets/` into an atlas) — the firmware never parses a
//! font and never rasterizes a curve. At runtime this module only
//! looks glyphs up in the atlas and blits coverage bytes:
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
//! The monitoring UI is all-caps by design (call sites pass
//! uppercase literals), but text renders exactly as given: scales
//! 2-3 bake printable ASCII so the Network screen's typed values
//! (SSIDs, passwords — case-sensitive) show as entered. Scales 4-5
//! bake only the all-caps set; hero values never show typed text.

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
                    "crowpanel: glyph {ch:?} not in atlas at scale {scale}"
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
    fn draw_text<G: Font>(&self, fb: &mut Fb<G>, x: i32, y: i32, s: &str, scale: u8, color: u16) {
        let baseline = y + cap_px(scale);
        let mut pen = x as f32;
        for ch in s.chars() {
            let Some(m) = glyph_meta(scale, ch) else {
                debug_assert!(
                    false,
                    "crowpanel: glyph {ch:?} not in atlas at scale {scale}"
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
    // Scales 2-3: printable ASCII (Network keyboard + typed values).
    const CHARSET_TEXT: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789 .:%/-+()<>=°·!▲▼✓—,;@#$^&*_[]{}'\"?\\`~|";

    #[test]
    fn scale_sizes_match_old_glyph_heights() {
        // Old 5x7 glyph height was 7 px * scale; Inter cap height must
        // land on the same pixels (em = round(scale*7/0.7275)).
        assert_eq!(em_px(2), 19);
        assert_eq!(em_px(3), 29);
        assert_eq!(em_px(4), 38);
        assert_eq!(em_px(5), 48);
        assert_eq!(em_px(8), 77);
        assert_eq!(cap_px(2), 13);
        assert_eq!(cap_px(3), 21);
        assert_eq!(cap_px(5), 34);
        assert_eq!(cap_px(8), 56);
    }

    #[test]
    fn atlas_covers_the_ui_charset() {
        for scale in [2u8, 3, 4, 5] {
            let charset = if scale <= 3 { CHARSET_TEXT } else { CHARSET };
            for ch in charset.chars() {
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
        // Scale 8 is percentage-only (plus "—" for the no-live-SoC hero).
        for ch in "0123456789%—".chars() {
            assert!(glyph_meta(8, ch).is_some(), "missing {ch:?} at scale 8");
        }
        // Lowercase/symbols bake at text scales only (2-3): typed
        // values render as entered; hero scales stay all-caps.
        assert!(glyph_meta(2, 'a').is_some());
        assert!(glyph_meta(3, '@').is_some());
        assert!(glyph_meta(4, 'a').is_none());
    }

    #[test]
    fn text_width_is_proportional_and_monotonic() {
        assert_eq!(AtlasFont.text_width("", 2), 0);
        assert!(AtlasFont.text_width("AB", 2) > 0);
        assert!(AtlasFont.text_width("WWWWW", 2) > AtlasFont.text_width("IIIII", 2));
        assert!(AtlasFont.text_width("AB", 5) > AtlasFont.text_width("AB", 2));
        // Scale 8 only bakes digits + '%' (it only ever renders a
        // percentage), so compare widths with a percentage there.
        assert!(AtlasFont.text_width("82%", 8) > AtlasFont.text_width("82%", 5));
        // Case is preserved (passwords are case-sensitive): lowercase
        // measures differently from uppercase.
        assert_ne!(
            AtlasFont.text_width("solar", 2),
            AtlasFont.text_width("SOLAR", 2)
        );
    }
}
