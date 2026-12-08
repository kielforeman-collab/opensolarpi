//! RGB565 framebuffer + wireframe drawing primitives for the AGC UI.
//!
//! One full 1280x800 frame (2 MB, lives in PSRAM on the ESP32-P4).
//! Everything is drawn in phosphor green on black: 2 px outlines, square
//! corners, no filled panels. Bars are outlined tracks with a solid green
//! level fill; charts are line-only. Fully static — no animation state.
//!
//! Every primitive clips to the frame. `clipped` records whether any draw
//! was clipped, so the host build can assert a screen fits its bounds
//! (the Dec 8 preview overflowed the title bar and the Flow screen).

use crate::font;

/// Phosphor green #33FF66 as RGB565.
pub const GREEN: u16 = 0x37ec;
/// Dim green for secondary labels (half brightness, channel-wise).
pub const DIM: u16 = 0x1be6;
/// Pure black background.
pub const BLACK: u16 = 0x0000;

pub const W: usize = 1280;
pub const H: usize = 800;

pub struct Fb {
    pub buf: Vec<u16>,
    /// Set when any draw call was clipped at the frame edge. Screens must
    /// never clip; the host renderer asserts this per screen.
    pub clipped: bool,
}

impl Fb {
    pub fn new() -> Self {
        Self {
            buf: vec![BLACK; W * H],
            clipped: false,
        }
    }

    pub fn clear(&mut self) {
        self.buf.fill(BLACK);
        self.clipped = false;
    }

    #[inline]
    fn in_bounds(x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && (x as usize) < W && (y as usize) < H
    }

    pub fn pixel(&mut self, x: i32, y: i32, c: u16) {
        if Self::in_bounds(x, y) {
            self.buf[y as usize * W + x as usize] = c;
        } else {
            self.clipped = true;
        }
    }

    pub fn hline(&mut self, x0: i32, x1: i32, y: i32, c: u16) {
        if y < 0 || y >= H as i32 {
            self.clipped = true;
            return;
        }
        let (mut a, mut b) = (x0.min(x1), x0.max(x1));
        if a < 0 {
            a = 0;
            self.clipped = true;
        }
        if b >= W as i32 {
            b = W as i32 - 1;
            self.clipped = true;
        }
        for x in a..=b {
            self.buf[y as usize * W + x as usize] = c;
        }
    }

    pub fn vline(&mut self, x: i32, y0: i32, y1: i32, c: u16) {
        if x < 0 || x >= W as i32 {
            self.clipped = true;
            return;
        }
        let (mut a, mut b) = (y0.min(y1), y0.max(y1));
        if a < 0 {
            a = 0;
            self.clipped = true;
        }
        if b >= H as i32 {
            b = H as i32 - 1;
            self.clipped = true;
        }
        for y in a..=b {
            self.buf[y as usize * W + x as usize] = c;
        }
    }

    /// Filled rectangle, clipped.
    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: u16) {
        if w <= 0 || h <= 0 {
            return;
        }
        let x1 = x + w - 1;
        let y1 = y + h - 1;
        if x < 0 || y < 0 || x1 >= W as i32 || y1 >= H as i32 {
            self.clipped = true;
        }
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = x1.min(W as i32 - 1);
        let y1 = y1.min(H as i32 - 1);
        if x0 > x1 || y0 > y1 {
            return;
        }
        for yy in y0..=y1 {
            let row = yy as usize * W;
            for xx in x0..=x1 {
                self.buf[row + xx as usize] = c;
            }
        }
    }

    /// 2 px outline rectangle, square corners.
    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: u16) {
        self.hline(x, x + w - 1, y, c);
        self.hline(x, x + w - 1, y + 1, c);
        self.hline(x, x + w - 1, y + h - 2, c);
        self.hline(x, x + w - 1, y + h - 1, c);
        self.vline(x, y, y + h - 1, c);
        self.vline(x + 1, y, y + h - 1, c);
        self.vline(x + w - 2, y, y + h - 1, c);
        self.vline(x + w - 1, y, y + h - 1, c);
    }

    /// Bresenham line, 1 px. `thick` draws a second parallel line for 2 px.
    pub fn line(&mut self, mut x0: i32, mut y0: i32, x1: i32, y1: i32, c: u16, thick: bool) {
        let dx = (x1 - x0).abs();
        let dy = -(y1 - y0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut err = dx + dy;
        loop {
            self.pixel(x0, y0, c);
            if thick {
                self.pixel(x0, y0 + 1, c);
            }
            if x0 == x1 && y0 == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x0 += sx;
            }
            if e2 <= dx {
                err += dx;
                y0 += sy;
            }
        }
    }

    /// Polyline through `pts` (pixel coords), 2 px lines.
    pub fn polyline(&mut self, pts: &[(i32, i32)], c: u16) {
        for w in pts.windows(2) {
            self.line(w[0].0, w[0].1, w[1].0, w[1].1, c, true);
        }
    }

    /// Filled circle of radius `r` (used for the nominal dot).
    pub fn disc(&mut self, cx: i32, cy: i32, r: i32, c: u16) {
        for dy in -r..=r {
            let half = ((r * r - dy * dy) as f64).sqrt() as i32;
            self.hline(cx - half, cx + half, cy + dy, c);
        }
    }

    /// Text at `scale` (1 = 5x7 px per glyph). `scale` 2/3/4 for headings.
    pub fn text(&mut self, mut x: i32, y: i32, s: &str, scale: u8, c: u16) {
        let sc = scale as i32;
        for ch in s.chars() {
            let g = font::glyph_for(ch.to_ascii_uppercase());
            for col in 0..5 {
                let bits = g[col];
                for row in 0..7 {
                    if bits & (1 << row) != 0 {
                        self.fill_rect(x + col as i32 * sc, y + row as i32 * sc, sc, sc, c);
                    }
                }
            }
            x += 6 * sc;
        }
    }

    /// Text right-aligned so its right edge is at `x_right`.
    pub fn text_right(&mut self, x_right: i32, y: i32, s: &str, scale: u8, c: u16) {
        let w = font::text_width(s, scale) as i32;
        self.text(x_right - w, y, s, scale, c);
    }

    /// Text centred on `cx`.
    pub fn text_center(&mut self, cx: i32, y: i32, s: &str, scale: u8, c: u16) {
        let w = font::text_width(s, scale) as i32;
        self.text(cx - w / 2, y, s, scale, c);
    }

    /// Outlined track with a solid green level fill: `frac` 0.0..=1.0.
    /// The fill stays 2 px inside the outline.
    pub fn bar(&mut self, x: i32, y: i32, w: i32, h: i32, frac: f32, c: u16) {
        self.rect(x, y, w, h, c);
        let f = frac.clamp(0.0, 1.0);
        let fw = ((w - 4) as f32 * f) as i32;
        if fw > 0 {
            self.fill_rect(x + 2, y + 2, fw, h - 4, c);
        }
    }

    /// Deviation mini-bar: a centre-zero track. `dev` -1.0..=1.0 of the
    /// half-track; fills from the centre toward the deviation, solid when
    /// in tolerance, hollow (outline only) when out of tolerance.
    pub fn dev_bar(&mut self, x: i32, y: i32, w: i32, h: i32, dev: f32, in_tol: bool) {
        self.rect(x, y, w, h, GREEN);
        // Centre tick.
        self.vline(x + w / 2, y, y + h - 1, GREEN);
        let half = (w - 4) / 2;
        let d = (dev.clamp(-1.0, 1.0) * half as f32) as i32;
        if d == 0 {
            return;
        }
        if in_tol {
            if d > 0 {
                self.fill_rect(x + 2 + half, y + 2, d, h - 4, GREEN);
            } else {
                self.fill_rect(x + 2 + half + d, y + 2, -d, h - 4, GREEN);
            }
        } else {
            // Out of tolerance: hollow marker — outline the deviation span.
            let (a, b) = if d > 0 {
                (x + 2 + half, x + 2 + half + d)
            } else {
                (x + 2 + half + d, x + 2 + half)
            };
            self.rect(a, y + 2, b - a, h - 4, GREEN);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_is_black_and_sized() {
        let fb = Fb::new();
        assert_eq!(fb.buf.len(), W * H);
        assert!(fb.buf.iter().all(|&p| p == BLACK));
    }

    #[test]
    fn draws_clip_and_flag() {
        let mut fb = Fb::new();
        fb.rect(10, 10, 100, 50, GREEN);
        assert!(!fb.clipped);
        fb.rect(1200, 700, 200, 200, GREEN);
        assert!(fb.clipped);
    }

    #[test]
    fn bar_fill_fraction() {
        let mut fb = Fb::new();
        fb.bar(0, 0, 104, 20, 0.5, GREEN);
        // Middle of the fill is green; past the fill is black (inside track).
        assert_eq!(fb.buf[10 * W + 10], GREEN);
        assert_eq!(fb.buf[10 * W + 90], BLACK);
    }
}
