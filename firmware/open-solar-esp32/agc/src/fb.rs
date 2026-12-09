//! RGB565 framebuffer + wireframe drawing primitives for the AGC UI.
//!
//! The framebuffer size is a property of the panel, not a compile-time
//! constant: the 10.1-inch panel is 1280x800 and the 7-inch panel is
//! 800x480. `Fb::new()` is the 1280x800 default; `Fb::new_sized(w, h)`
//! builds any size. All primitives clip to the frame, and `clipped`
//! records whether any draw was clipped, so the host build can assert a
//! screen fits its bounds at either size.
//!
//! Everything is drawn in phosphor green on black: 2 px outlines, square
//! corners, no filled panels. Fully static — no animation state.
//!
//! Text-only UI (Dec 8, 2026): there are deliberately no bar-graph or
//! chart primitives here any more. Values are text; the only filled
//! shapes are the status dot and glyph pixels.

use crate::font;

/// Phosphor green #33FF66 as RGB565.
pub const GREEN: u16 = 0x37ec;
/// Dim green for secondary labels (half brightness, channel-wise).
pub const DIM: u16 = 0x1be6;
/// Pure black background.
pub const BLACK: u16 = 0x0000;

/// Default panel: 10.1-inch DSI, 1280x800.
pub const W: usize = 1280;
/// Default panel height.
pub const H: usize = 800;
/// 7-inch panel: 800x480.
pub const W_SMALL: usize = 800;
/// 7-inch panel height.
pub const H_SMALL: usize = 480;

pub struct Fb {
    pub buf: Vec<u16>,
    w: usize,
    h: usize,
    /// Set when any draw call was clipped at the frame edge. Screens must
    /// never clip; the host renderer asserts this per screen.
    pub clipped: bool,
}

impl Fb {
    pub fn new() -> Self {
        Self::new_sized(W, H)
    }

    pub fn new_sized(w: usize, h: usize) -> Self {
        Self {
            buf: vec![BLACK; w * h],
            w,
            h,
            clipped: false,
        }
    }

    pub fn width(&self) -> usize {
        self.w
    }

    pub fn height(&self) -> usize {
        self.h
    }

    pub fn clear(&mut self) {
        self.buf.fill(BLACK);
        self.clipped = false;
    }

    #[inline]
    fn in_bounds(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h
    }

    pub fn pixel(&mut self, x: i32, y: i32, c: u16) {
        if self.in_bounds(x, y) {
            self.buf[y as usize * self.w + x as usize] = c;
        } else {
            self.clipped = true;
        }
    }

    pub fn hline(&mut self, x0: i32, x1: i32, y: i32, c: u16) {
        if y < 0 || y >= self.h as i32 {
            self.clipped = true;
            return;
        }
        let (mut a, mut b) = (x0.min(x1), x0.max(x1));
        if a < 0 {
            a = 0;
            self.clipped = true;
        }
        if b >= self.w as i32 {
            b = self.w as i32 - 1;
            self.clipped = true;
        }
        for x in a..=b {
            self.buf[y as usize * self.w + x as usize] = c;
        }
    }

    pub fn vline(&mut self, x: i32, y0: i32, y1: i32, c: u16) {
        if x < 0 || x >= self.w as i32 {
            self.clipped = true;
            return;
        }
        let (mut a, mut b) = (y0.min(y1), y0.max(y1));
        if a < 0 {
            a = 0;
            self.clipped = true;
        }
        if b >= self.h as i32 {
            b = self.h as i32 - 1;
            self.clipped = true;
        }
        for y in a..=b {
            self.buf[y as usize * self.w + x as usize] = c;
        }
    }

    /// Filled rectangle, clipped.
    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: u16) {
        if w <= 0 || h <= 0 {
            return;
        }
        let x1 = x + w - 1;
        let y1 = y + h - 1;
        if x < 0 || y < 0 || x1 >= self.w as i32 || y1 >= self.h as i32 {
            self.clipped = true;
        }
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = x1.min(self.w as i32 - 1);
        let y1 = y1.min(self.h as i32 - 1);
        if x0 > x1 || y0 > y1 {
            return;
        }
        for yy in y0..=y1 {
            let row = yy as usize * self.w;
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

    /// Filled circle of radius `r` (used for the nominal dot).
    pub fn disc(&mut self, cx: i32, cy: i32, r: i32, c: u16) {
        for dy in -r..=r {
            let half = ((r * r - dy * dy) as f64).sqrt() as i32;
            self.hline(cx - half, cx + half, cy + dy, c);
        }
    }

    /// Text at `scale` (1 = 5x7 px per glyph). Scales 2/3/4/5 for the
    /// text-only UI: body text is scale 3 (21 px tall) by default, so
    /// nothing on screen is smaller than ~4 mm on either panel.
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
    fn sized_frame_is_black_and_clips_at_its_own_edge() {
        let mut fb = Fb::new_sized(W_SMALL, H_SMALL);
        assert_eq!(fb.buf.len(), W_SMALL * H_SMALL);
        assert_eq!(fb.width(), W_SMALL);
        assert_eq!(fb.height(), H_SMALL);
        fb.rect(10, 10, 100, 50, GREEN);
        assert!(!fb.clipped);
        // A draw past the small frame's right edge clips, even though it
        // would fit the large frame.
        fb.rect(750, 400, 200, 50, GREEN);
        assert!(fb.clipped);
    }

    #[test]
    fn draws_clip_and_flag() {
        let mut fb = Fb::new();
        fb.rect(10, 10, 100, 50, GREEN);
        assert!(!fb.clipped);
        fb.rect(1200, 700, 200, 200, GREEN);
        assert!(fb.clipped);
    }
}
