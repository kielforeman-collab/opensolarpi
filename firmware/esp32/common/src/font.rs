//! Fonts for the direct-draw UIs: one trait, two implementations.
//!
//! `Font` is the interface every framebuffer text call uses —
//! `text_width` for layout, `draw_text` for blitting. The implementations
//! are genuinely different and stay in their own crates:
//!
//! - `BitmapFont` (here): the 5x7 bitmap font for the AGC wireframe UI.
//!   Glyphs are written as 7 rows of 5 `#`/`.` characters (top to
//!   bottom) and converted to column bytes at compile time, so the art
//!   is what you read — no hand-computed hex tables to get wrong. Bit
//!   `r` of column `c` is row `r` (bit 0 = top row). One pixel of
//!   spacing between characters; scale 2x/3x/4x is applied by the
//!   framebuffer text routines.
//! - The pre-rasterized Inter atlas (`AtlasFont`) lives in
//!   `esp32-s3/crowpanel` (and, for the P4 Crow UI, in
//!   `esp32-p4/agc`) with its build.rs and assets and implements
//!   the same trait — the firmware never parses a font at runtime.
//!
//! Charset: printable ASCII (the AGC Network screen's keyboard edits
//! case-sensitive MQTT credentials, so lowercase and the symbol layer
//! must render truthfully — no silent uppercasing) plus the marker
//! glyphs the screens need (`° · — ▲ ▼ ✓`). The wireframe screens
//! themselves stay all-caps by writing their labels in caps.

use crate::fb::Fb;

/// The text interface: measure first, then blit. `draw_text` takes the
/// cap-top as `y`, matching the old bitmap convention so call sites in
/// every variant keep their meaning.
///
/// `draw_text` is generic over the framebuffer's font type on purpose:
/// a crate can share one framebuffer between two UIs that draw text
/// with different fonts (the AGC crate's `Fb<BitmapFont>` serves both
/// the wireframe UI and the Crow UI, which draws through `AtlasFont`).
/// The drawing font is `self`; the framebuffer's own font only matters
/// for its `text()` convenience calls.
pub trait Font: Default + Copy {
    /// Pixel width of `s` at `scale` (no trailing spacing after the
    /// last char).
    fn text_width(&self, s: &str, scale: u8) -> usize;
    /// Draw `s` with its cap-top at (`x`, `y`).
    fn draw_text<G: Font>(&self, fb: &mut Fb<G>, x: i32, y: i32, s: &str, scale: u8, color: u16);
}

/// The 5x7 bitmap font (AGC wireframe UI). Case is preserved:
/// passwords are case-sensitive, so the Network keyboard and edit
/// buffer must show what was actually typed.
#[derive(Default, Clone, Copy)]
pub struct BitmapFont;

impl Font for BitmapFont {
    fn text_width(&self, s: &str, scale: u8) -> usize {
        let n = s.chars().count();
        if n == 0 {
            0
        } else {
            (n * CHAR_ADV - 1) * scale as usize
        }
    }

    fn draw_text<G: Font>(&self, fb: &mut Fb<G>, x: i32, y: i32, s: &str, scale: u8, color: u16) {
        let sc = scale as i32;
        let mut x = x;
        for ch in s.chars() {
            let g = glyph_for(ch);
            for (col, bits) in g.iter().enumerate() {
                for row in 0..7 {
                    if bits & (1 << row) != 0 {
                        fb.fill_rect(x + col as i32 * sc, y + row * sc, sc, sc, color);
                    }
                }
            }
            x += 6 * sc;
        }
    }
}

pub const CHAR_W: usize = 5;
pub const CHAR_H: usize = 7;
/// Advance per character (glyph + 1 px spacing).
pub const CHAR_ADV: usize = 6;

const fn glyph(rows: [&str; 7]) -> [u8; 5] {
    let mut cols = [0u8; 5];
    let mut r = 0;
    while r < 7 {
        let b = rows[r].as_bytes();
        let mut c = 0;
        while c < 5 {
            if b[c] == b'#' {
                cols[c] |= 1 << r;
            }
            c += 1;
        }
        r += 1;
    }
    cols
}

/// Column bytes for `ch`. Unknown characters render as blank.
pub fn glyph_for(ch: char) -> [u8; 5] {
    match ch {
        'A' => glyph([
            ".###.", "#...#", "#...#", "#####", "#...#", "#...#", "#...#",
        ]),
        'B' => glyph([
            "####.", "#...#", "#...#", "####.", "#...#", "#...#", "####.",
        ]),
        'C' => glyph([
            ".###.", "#...#", "#....", "#....", "#....", "#...#", ".###.",
        ]),
        'D' => glyph([
            "####.", "#...#", "#...#", "#...#", "#...#", "#...#", "####.",
        ]),
        'E' => glyph([
            "#####", "#....", "#....", "####.", "#....", "#....", "#####",
        ]),
        'F' => glyph([
            "#####", "#....", "#....", "####.", "#....", "#....", "#....",
        ]),
        'G' => glyph([
            ".###.", "#...#", "#....", "#.###", "#...#", "#...#", ".###.",
        ]),
        'H' => glyph([
            "#...#", "#...#", "#...#", "#####", "#...#", "#...#", "#...#",
        ]),
        'I' => glyph([
            ".###.", "..#..", "..#..", "..#..", "..#..", "..#..", ".###.",
        ]),
        'J' => glyph([
            "..###", "...#.", "...#.", "...#.", "...#.", "#..#.", ".##..",
        ]),
        'K' => glyph([
            "#...#", "#..#.", "#.#..", "##...", "#.#..", "#..#.", "#...#",
        ]),
        'L' => glyph([
            "#....", "#....", "#....", "#....", "#....", "#....", "#####",
        ]),
        'M' => glyph([
            "#...#", "##.##", "#.#.#", "#.#.#", "#...#", "#...#", "#...#",
        ]),
        'N' => glyph([
            "#...#", "##..#", "#.#.#", "#..##", "#...#", "#...#", "#...#",
        ]),
        'O' => glyph([
            ".###.", "#...#", "#...#", "#...#", "#...#", "#...#", ".###.",
        ]),
        'P' => glyph([
            "####.", "#...#", "#...#", "####.", "#....", "#....", "#....",
        ]),
        'Q' => glyph([
            ".###.", "#...#", "#...#", "#...#", "#.#.#", "#..#.", ".##.#",
        ]),
        'R' => glyph([
            "####.", "#...#", "#...#", "####.", "#.#..", "#..#.", "#...#",
        ]),
        'S' => glyph([
            ".####", "#....", "#....", ".###.", "....#", "....#", "####.",
        ]),
        'T' => glyph([
            "#####", "..#..", "..#..", "..#..", "..#..", "..#..", "..#..",
        ]),
        'U' => glyph([
            "#...#", "#...#", "#...#", "#...#", "#...#", "#...#", ".###.",
        ]),
        'V' => glyph([
            "#...#", "#...#", "#...#", "#...#", "#...#", ".#.#.", "..#..",
        ]),
        'W' => glyph([
            "#...#", "#...#", "#...#", "#.#.#", "#.#.#", "##.##", "#...#",
        ]),
        'X' => glyph([
            "#...#", "#...#", ".#.#.", "..#..", ".#.#.", "#...#", "#...#",
        ]),
        'Y' => glyph([
            "#...#", "#...#", ".#.#.", "..#..", "..#..", "..#..", "..#..",
        ]),
        'Z' => glyph([
            "#####", "....#", "...#.", "..#..", ".#...", "#....", "#####",
        ]),
        '0' => glyph([
            ".###.", "#...#", "#...#", "#...#", "#...#", "#...#", ".###.",
        ]),
        '1' => glyph([
            "..#..", ".##..", "..#..", "..#..", "..#..", "..#..", ".###.",
        ]),
        '2' => glyph([
            ".###.", "#...#", "....#", "...#.", "..#..", ".#...", "#####",
        ]),
        '3' => glyph([
            "#####", "...#.", "..#..", "...#.", "....#", "#...#", ".###.",
        ]),
        '4' => glyph([
            "...#.", "..##.", ".#.#.", "#..#.", "#####", "...#.", "...#.",
        ]),
        '5' => glyph([
            "#####", "#....", "####.", "....#", "....#", "#...#", ".###.",
        ]),
        '6' => glyph([
            "..##.", ".#...", "#....", "####.", "#...#", "#...#", ".###.",
        ]),
        '7' => glyph([
            "#####", "....#", "...#.", "..#..", "..#..", "..#..", "..#..",
        ]),
        '8' => glyph([
            ".###.", "#...#", "#...#", ".###.", "#...#", "#...#", ".###.",
        ]),
        '9' => glyph([
            ".###.", "#...#", "#...#", ".####", "....#", "...#.", ".##..",
        ]),
        ' ' => glyph([
            ".....", ".....", ".....", ".....", ".....", ".....", ".....",
        ]),
        '.' => glyph([
            ".....", ".....", ".....", ".....", ".....", ".##..", ".##..",
        ]),
        ':' => glyph([
            ".....", ".##..", ".##..", ".....", ".##..", ".##..", ".....",
        ]),
        '%' => glyph([
            "##..#", "##.#.", "...#.", "..#..", ".#...", "#.##.", "#..##",
        ]),
        '/' => glyph([
            "....#", "...#.", "...#.", "..#..", ".#...", ".#...", "#....",
        ]),
        '-' => glyph([
            ".....", ".....", ".....", "#####", ".....", ".....", ".....",
        ]),
        // Em dash — same full-width bar as the hyphen. Live mode renders
        // "—" for unknown readings (e.g. generator last run); a missing
        // glyph would render as a blank and read as a bug.
        '—' => glyph([
            ".....", ".....", ".....", "#####", ".....", ".....", ".....",
        ]),
        '+' => glyph([
            ".....", "..#..", "..#..", "#####", "..#..", "..#..", ".....",
        ]),
        '(' => glyph([
            "...##", "..#..", ".#...", ".#...", ".#...", "..#..", "...##",
        ]),
        ')' => glyph([
            "##...", "..#..", "...#.", "...#.", "...#.", "..#..", "##...",
        ]),
        '<' => glyph([
            "...#.", "..#..", ".#...", "#....", ".#...", "..#..", "...#.",
        ]),
        '>' => glyph([
            ".#...", "..#..", "...#.", "....#", "...#.", "..#..", ".#...",
        ]),
        '=' => glyph([
            ".....", ".....", "#####", ".....", "#####", ".....", ".....",
        ]),
        // Degree sign (small ring, top rows only).
        '°' => glyph([
            ".###.", "#...#", "#...#", ".###.", ".....", ".....", ".....",
        ]),
        // Middle dot.
        '·' => glyph([
            ".....", ".....", ".##..", ".##..", ".....", ".....", ".....",
        ]),
        '!' => glyph([
            "..#..", "..#..", "..#..", "..#..", "..#..", ".....", "..#..",
        ]),
        // Up triangle (charging direction marker) — from crowpanel.
        '▲' => glyph([
            "..#..", ".###.", "#####", "#####", "#####", ".....", ".....",
        ]),
        // Down triangle (discharging direction marker) — from crowpanel.
        '▼' => glyph([
            ".....", ".....", "#####", "#####", ".###.", "..#..", ".....",
        ]),
        // Check mark (no-alarms pill) — from crowpanel.
        '✓' => glyph([
            "....#", "....#", "...#.", "#..#.", "#.#..", ".#...", ".....",
        ]),
        // Lowercase (Network keyboard / credential buffers). X-height
        // is rows 2-6; ascenders reach row 0, descenders end at row 6
        // (the 7-row cell has no below-baseline room).
        'a' => glyph([
            ".....", ".....", ".###.", "....#", ".####", "#...#", ".###.",
        ]),
        'b' => glyph([
            "#....", "#....", "#.##.", "##..#", "#...#", "#...#", "####.",
        ]),
        'c' => glyph([
            ".....", ".....", ".###.", "#...#", "#....", "#...#", ".###.",
        ]),
        'd' => glyph([
            "....#", "....#", ".##.#", "#..##", "#...#", "#...#", ".####",
        ]),
        'e' => glyph([
            ".....", ".....", ".###.", "#...#", "#####", "#....", ".###.",
        ]),
        'f' => glyph([
            "..##.", ".#...", ".#...", "####.", ".#...", ".#...", ".#...",
        ]),
        'g' => glyph([
            ".....", ".....", ".####", "#...#", "#...#", ".####", ".###.",
        ]),
        'h' => glyph([
            "#....", "#....", "#.##.", "##..#", "#...#", "#...#", "#...#",
        ]),
        'i' => glyph([
            "..#..", ".....", ".##..", "..#..", "..#..", "..#..", ".###.",
        ]),
        'j' => glyph([
            "...#.", ".....", "..##.", "...#.", "...#.", "#..#.", ".##..",
        ]),
        'k' => glyph([
            "#....", "#....", "#..#.", "#.#..", "##...", "#.#..", "#..#.",
        ]),
        'l' => glyph([
            ".##..", "..#..", "..#..", "..#..", "..#..", "..#..", ".###.",
        ]),
        'm' => glyph([
            ".....", ".....", "##.#.", "#.#.#", "#.#.#", "#...#", "#...#",
        ]),
        'n' => glyph([
            ".....", ".....", "#.##.", "##..#", "#...#", "#...#", "#...#",
        ]),
        'o' => glyph([
            ".....", ".....", ".###.", "#...#", "#...#", "#...#", ".###.",
        ]),
        'p' => glyph([
            ".....", ".....", "####.", "#...#", "####.", "#....", "#....",
        ]),
        'q' => glyph([
            ".....", ".....", ".####", "#...#", ".####", "....#", "....#",
        ]),
        'r' => glyph([
            ".....", ".....", "#.##.", "##..#", "#....", "#....", "#....",
        ]),
        's' => glyph([
            ".....", ".....", ".####", "#....", ".###.", "....#", "####.",
        ]),
        't' => glyph([
            ".#...", ".#...", "####.", ".#...", ".#...", ".#..#", "..##.",
        ]),
        'u' => glyph([
            ".....", ".....", "#...#", "#...#", "#...#", "#..##", ".##.#",
        ]),
        'v' => glyph([
            ".....", ".....", "#...#", "#...#", "#...#", ".#.#.", "..#..",
        ]),
        'w' => glyph([
            ".....", ".....", "#...#", "#.#.#", "#.#.#", "#.#.#", ".#.#.",
        ]),
        'x' => glyph([
            ".....", ".....", "#...#", ".#.#.", "..#..", ".#.#.", "#...#",
        ]),
        'y' => glyph([
            ".....", ".....", "#...#", "#...#", ".####", "....#", ".###.",
        ]),
        'z' => glyph([
            ".....", ".....", "#####", "...#.", "..#..", ".#...", "#####",
        ]),
        // Symbol layer + remaining printable ASCII.
        '@' => glyph([
            ".###.", "#...#", "#.###", "#.#.#", "#.###", "#....", ".###.",
        ]),
        '#' => glyph([
            ".#.#.", ".#.#.", "#####", ".#.#.", "#####", ".#.#.", ".#.#.",
        ]),
        '$' => glyph([
            "..#..", ".####", "#.#..", ".###.", "..#.#", "####.", "..#..",
        ]),
        '^' => glyph([
            "..#..", ".#.#.", ".....", ".....", ".....", ".....", ".....",
        ]),
        '&' => glyph([
            ".##..", "#..#.", "#.#..", ".#...", "#.#.#", "#..#.", ".##.#",
        ]),
        '*' => glyph([
            ".....", "#.#.#", ".###.", "#####", ".###.", "#.#.#", ".....",
        ]),
        '_' => glyph([
            ".....", ".....", ".....", ".....", ".....", ".....", "#####",
        ]),
        '[' => glyph([
            ".###.", ".#...", ".#...", ".#...", ".#...", ".#...", ".###.",
        ]),
        ']' => glyph([
            ".###.", "...#.", "...#.", "...#.", "...#.", "...#.", ".###.",
        ]),
        '{' => glyph([
            "...##", "..#..", "..#..", ".##..", "..#..", "..#..", "...##",
        ]),
        '}' => glyph([
            "##...", "..#..", "..#..", "..##.", "..#..", "..#..", "##...",
        ]),
        ';' => glyph([
            ".....", ".##..", ".##..", ".....", ".##..", ".##..", ".#...",
        ]),
        '\'' => glyph([
            "..#..", "..#..", ".#...", ".....", ".....", ".....", ".....",
        ]),
        '"' => glyph([
            ".#.#.", ".#.#.", ".#.#.", ".....", ".....", ".....", ".....",
        ]),
        ',' => glyph([
            ".....", ".....", ".....", ".....", ".##..", ".##..", ".#...",
        ]),
        '?' => glyph([
            ".###.", "#...#", "....#", "...#.", "..#..", ".....", "..#..",
        ]),
        '\\' => glyph([
            "#....", "#....", ".#...", "..#..", "...#.", "....#", "....#",
        ]),
        '`' => glyph([
            ".#...", ".#...", "..#..", ".....", ".....", ".....", ".....",
        ]),
        '~' => glyph([
            ".....", ".....", ".##.#", "#.##.", ".....", ".....", ".....",
        ]),
        '|' => glyph([
            "..#..", "..#..", "..#..", "..#..", "..#..", "..#..", "..#..",
        ]),
        _ => [0; 5],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_glyphs_fit_5x7() {
        // Every supported char must map to exactly 5 columns; spot-check
        // a few glyphs have pixels (i.e. the row art parsed).
        for ch in "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789 .:%/-+()<>=°·!▲▼✓—".chars() {
            let g = glyph_for(ch);
            assert_eq!(g.len(), 5);
        }
        // Marker glyphs the clean-room UI draws must have pixels —
        // a missing marker renders as a blank and reads as a bug.
        for ch in "▲▼✓—".chars() {
            assert!(
                glyph_for(ch).iter().any(|c| *c != 0),
                "marker {ch} has no pixels"
            );
        }
        assert_ne!(glyph_for('A'), [0; 5]);
        assert_ne!(glyph_for('8'), [0; 5]);
        assert_eq!(glyph_for(' '), [0; 5]);
        // Printable ASCII all render (Network keyboard / credential
        // buffers): every non-space char has ink, and case is real —
        // 'a' is not 'A' (passwords are case-sensitive).
        for ch in (0x21u8..=0x7e).map(char::from) {
            assert!(glyph_for(ch).iter().any(|c| *c != 0), "blank glyph {ch:?}");
        }
        assert_ne!(glyph_for('a'), glyph_for('A'));
        assert_ne!(glyph_for('g'), glyph_for('G'));
    }

    #[test]
    fn text_width_scales() {
        assert_eq!(BitmapFont.text_width("AB", 1), 11);
        assert_eq!(BitmapFont.text_width("AB", 2), 22);
        assert_eq!(BitmapFont.text_width("", 3), 0);
    }
}
