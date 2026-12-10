//! RGB565 framebuffer + drawing primitives for the direct-draw UIs.
//!
//! One framebuffer for every variant: the panel size is a property of
//! the panel, not a compile-time constant — `Fb::new_sized(w, h)` builds
//! any size (1280x800 P4 default, 800x480 CrowPanel). All primitives clip
//! to the frame, and `clipped` records whether any draw was clipped, so
//! the host build can assert a screen fits its bounds at either size.
//!
//! Drawing is wireframe-first (thin outlines, minimal fills); colour
//! comes from the caller's palette. Corners are square. `mono` switches
//! text blits to 1-bit thresholding for E-ink output (pure
//! black-on-white, no greys).
//!
//! Text goes through the `Font` in the framebuffer (`Fb<F: Font>`):
//! the 5x7 bitmap font is the default (`BitmapFont`, AGC), and the
//! pre-rasterized Inter atlas (`AtlasFont`, crowpanel) is the other
//! implementation. Same call sites, same metrics convention — `y` is
//! the cap-top, `text_width` is the right edge of the last glyph's ink.

use super::font::{BitmapFont, Font};

/// Pure black.
pub const BLACK: u16 = 0x0000;
/// Pure white.
pub const WHITE: u16 = 0xffff;

/// Default panel: 10.1-inch DSI, 1280x800.
pub const W: usize = 1280;
/// Default panel height.
pub const H: usize = 800;
/// 7-inch panel: 800x480.
pub const W_SMALL: usize = 800;
/// 7-inch panel height.
pub const H_SMALL: usize = 480;

pub struct Fb<F: Font = BitmapFont> {
    pub buf: Vec<u16>,
    w: usize,
    h: usize,
    /// Set when any draw call was clipped at the frame edge. Screens must
    /// never clip; the host renderer asserts this per screen.
    pub clipped: bool,
    /// E-ink mode: text blits threshold coverage to 1-bit instead of
    /// alpha-blending, so E-ink output stays pure black-on-white.
    /// Set by `screens::render` from the active theme.
    pub mono: bool,
    /// The font this framebuffer draws text with.
    font: F,
}

impl<F: Font + Default> Default for Fb<F> {
    fn default() -> Self {
        Self::new()
    }
}

impl<F: Font> Fb<F> {
    /// The default-size framebuffer (1280x800). The font is `F::default()`.
    pub fn new() -> Self
    where
        F: Default,
    {
        Self::new_sized(W, H)
    }

    pub fn new_sized(w: usize, h: usize) -> Self
    where
        F: Default,
    {
        Self {
            buf: vec![BLACK; w * h],
            w,
            h,
            clipped: false,
            mono: false,
            font: F::default(),
        }
    }
}

impl<F: Font> Fb<F> {
    /// E-ink (1-bit text) on or off. Colour themes leave this false.
    pub fn set_mono(&mut self, mono: bool) {
        self.mono = mono;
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

    /// Fill the whole frame with `c` (theme background).
    pub fn clear_with(&mut self, c: u16) {
        self.buf.fill(c);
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

    /// Alpha-blend `fg` over the pixel already in the framebuffer
    /// (`alpha` 0 = keep, 255 = replace). This is what makes the
    /// pre-rasterized glyphs look smooth: edge pixels are partial
    /// coverage, so they land as an in-between shade instead of a
    /// hard stair-step.
    pub fn blend_pixel(&mut self, x: i32, y: i32, fg: u16, alpha: u8) {
        if !self.in_bounds(x, y) {
            self.clipped = true;
            return;
        }
        if alpha == 0 {
            return;
        }
        let idx = y as usize * self.w + x as usize;
        if alpha == 255 {
            self.buf[idx] = fg;
            return;
        }
        let dst = self.buf[idx];
        let a = alpha as u32;
        let inv = 255 - a;
        // Expand both colours to 8-bit channels, lerp, repack to 565.
        let fr = ((fg >> 11) & 0x1F) as u32;
        let fg6 = ((fg >> 5) & 0x3F) as u32;
        let fb5 = (fg & 0x1F) as u32;
        let dr = ((dst >> 11) & 0x1F) as u32;
        let dg6 = ((dst >> 5) & 0x3F) as u32;
        let db5 = (dst & 0x1F) as u32;
        let r8 = ((((fr << 3) | (fr >> 2)) * a) + (((dr << 3) | (dr >> 2)) * inv)) / 255;
        let g8 = ((((fg6 << 2) | (fg6 >> 4)) * a) + (((dg6 << 2) | (dg6 >> 4)) * inv)) / 255;
        let b8 = ((((fb5 << 3) | (fb5 >> 2)) * a) + (((db5 << 3) | (db5 >> 2)) * inv)) / 255;
        self.buf[idx] = (((r8 & 0xF8) << 8) | ((g8 & 0xFC) << 3) | (b8 >> 3)) as u16;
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

    /// Dashed horizontal line (E-ink line-style coding). `dash` on,
    /// `dash` off, starting on.
    pub fn hline_dashed(&mut self, x0: i32, x1: i32, y: i32, c: u16, dash: i32) {
        let mut x = x0.min(x1);
        let end = x0.max(x1);
        let mut on = true;
        while x <= end {
            let seg_end = (x + dash - 1).min(end);
            if on {
                self.hline(x, seg_end, y, c);
            }
            on = !on;
            x = seg_end + 1;
        }
    }

    /// Dashed vertical line.
    pub fn vline_dashed(&mut self, x: i32, y0: i32, y1: i32, c: u16, dash: i32) {
        let mut y = y0.min(y1);
        let end = y0.max(y1);
        let mut on = true;
        while y <= end {
            let seg_end = (y + dash - 1).min(end);
            if on {
                self.vline(x, y, seg_end, c);
            }
            on = !on;
            y = seg_end + 1;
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
        self.rect_thick(x, y, w, h, c, 2);
    }

    /// 1 px outline rectangle, square corners.
    pub fn rect1(&mut self, x: i32, y: i32, w: i32, h: i32, c: u16) {
        self.rect_thick(x, y, w, h, c, 1);
    }

    /// Outline rectangle with an explicit thickness (E-ink uses 3 px).
    pub fn rect_thick(&mut self, x: i32, y: i32, w: i32, h: i32, c: u16, t: i32) {
        for i in 0..t {
            self.hline(x, x + w - 1, y + i, c);
            self.hline(x, x + w - 1, y + h - 1 - i, c);
            self.vline(x + i, y, y + h - 1, c);
            self.vline(x + w - 1 - i, y, y + h - 1, c);
        }
    }

    /// Dashed outline rectangle (E-ink generator node: dashed = idle).
    pub fn rect_dashed(&mut self, x: i32, y: i32, w: i32, h: i32, c: u16, dash: i32) {
        self.hline_dashed(x, x + w - 1, y, c, dash);
        self.hline_dashed(x, x + w - 1, y + h - 1, c, dash);
        self.vline_dashed(x, y, y + h - 1, c, dash);
        self.vline_dashed(x + w - 1, y, y + h - 1, c, dash);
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

    /// Polyline through `pts`. `thick` draws each segment 2 px.
    pub fn polyline(&mut self, pts: &[(i32, i32)], c: u16, thick: bool) {
        for w in pts.windows(2) {
            self.line(w[0].0, w[0].1, w[1].0, w[1].1, c, thick);
        }
    }

    /// Dashed polyline (E-ink solar curve: dashed = solar).
    pub fn polyline_dashed(&mut self, pts: &[(i32, i32)], c: u16, dash: i32) {
        for w in pts.windows(2) {
            self.line_dashed(w[0].0, w[0].1, w[1].0, w[1].1, c, dash);
        }
    }

    /// Dashed Bresenham line: `dash` pixels on, `dash` off.
    pub fn line_dashed(&mut self, mut x0: i32, mut y0: i32, x1: i32, y1: i32, c: u16, dash: i32) {
        let dx = (x1 - x0).abs();
        let dy = -(y1 - y0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut err = dx + dy;
        let mut step = 0i32;
        loop {
            if (step / dash) % 2 == 0 {
                self.pixel(x0, y0, c);
            }
            step += 1;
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

    /// Filled circle of radius `r` (status dots, pager buttons).
    pub fn disc(&mut self, cx: i32, cy: i32, r: i32, c: u16) {
        for dy in -r..=r {
            let half = ((r * r - dy * dy) as f64).sqrt() as i32;
            self.hline(cx - half, cx + half, cy + dy, c);
        }
    }

    /// Circle outline of radius `r` (pager buttons).
    pub fn disc_outline(&mut self, cx: i32, cy: i32, r: i32, c: u16) {
        for deg in (0..360).step_by(3) {
            let a = (deg as f64).to_radians();
            self.pixel(
                cx + (a.cos() * r as f64) as i32,
                cy + (a.sin() * r as f64) as i32,
                c,
            );
        }
    }

    /// Filled triangle with apex at (`ax`, `ay`) pointing `dir`
    /// (`"up"`, `"down"`, `"left"`, `"right"`), sized `s` (half-width).
    /// The apex is a point; the triangle widens away from it.
    /// Used for flow arrowheads.
    pub fn triangle(&mut self, ax: i32, ay: i32, s: i32, dir: &str, c: u16) {
        match dir {
            "up" => {
                for dy in 0..=s {
                    let half = dy;
                    self.hline(ax - half, ax + half, ay + dy, c);
                }
            }
            "down" => {
                for dy in 0..=s {
                    let half = dy;
                    self.hline(ax - half, ax + half, ay - dy, c);
                }
            }
            "left" => {
                for dx in 0..=s {
                    let half = dx;
                    self.vline(ax + dx, ay - half, ay + half, c);
                }
            }
            _ => {
                // "right"
                for dx in 0..=s {
                    let half = dx;
                    self.vline(ax - dx, ay - half, ay + half, c);
                }
            }
        }
    }

    /// Filled diamond (E-ink "generator running" marker).
    pub fn diamond(&mut self, cx: i32, cy: i32, r: i32, c: u16) {
        for dy in -r..=r {
            let half = r - dy.abs();
            self.hline(cx - half, cx + half, cy + dy, c);
        }
    }

    /// Text in this framebuffer's font: `y` is the cap-top. Scales are
    /// the legacy 1..8 numbers — body text is scale 2, labels scale 3,
    /// live kW scale 4, hero values scale 5, battery SoC scale 8.
    pub fn text(&mut self, x: i32, y: i32, s: &str, scale: u8, c: u16)
    where
        F: Copy,
    {
        let f = self.font;
        f.draw_text(self, x, y, s, scale, c);
    }

    /// Text right-aligned so its right edge is at `x_right`.
    pub fn text_right(&mut self, x_right: i32, y: i32, s: &str, scale: u8, c: u16)
    where
        F: Copy,
    {
        let w = self.font.text_width(s, scale) as i32;
        self.text(x_right - w, y, s, scale, c);
    }

    /// Text centred on `cx`.
    pub fn text_center(&mut self, cx: i32, y: i32, s: &str, scale: u8, c: u16)
    where
        F: Copy,
    {
        let w = self.font.text_width(s, scale) as i32;
        self.text(cx - w / 2, y, s, scale, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_is_black_and_sized() {
        let fb: Fb = Fb::new();
        assert_eq!(fb.buf.len(), W * H);
        assert!(fb.buf.iter().all(|&p| p == BLACK));
    }

    #[test]
    fn sized_frame_is_black_and_clips_at_its_own_edge() {
        let mut fb: Fb = Fb::new_sized(W_SMALL, H_SMALL);
        assert_eq!(fb.buf.len(), W_SMALL * H_SMALL);
        assert_eq!(fb.width(), W_SMALL);
        assert_eq!(fb.height(), H_SMALL);
        fb.rect(10, 10, 100, 50, WHITE);
        assert!(!fb.clipped);
        // A draw past the small frame's right edge clips, even though it
        // would fit the large frame.
        fb.rect(750, 400, 200, 50, WHITE);
        assert!(fb.clipped);
    }

    #[test]
    fn draws_clip_and_flag() {
        let mut fb: Fb = Fb::new();
        fb.rect(10, 10, 100, 50, WHITE);
        assert!(!fb.clipped);
        fb.rect(1200, 700, 200, 200, WHITE);
        assert!(fb.clipped);
    }

    #[test]
    fn blend_pixel_lerps_and_clamps() {
        let mut fb: Fb = Fb::new();
        fb.clear_with(WHITE);
        // Alpha 0 keeps the background.
        fb.blend_pixel(10, 10, BLACK, 0);
        assert_eq!(fb.buf[10 * W + 10], WHITE);
        // Alpha 255 replaces.
        fb.blend_pixel(10, 10, BLACK, 255);
        assert_eq!(fb.buf[10 * W + 10], BLACK);
        // Half black over white lands mid-grey (565 green channel
        // rounds to 31 or 32 out of 63 — accept either).
        fb.clear_with(WHITE);
        fb.blend_pixel(10, 10, BLACK, 128);
        let p = fb.buf[10 * W + 10];
        let g = (p >> 5) & 0x3F;
        assert!((30..=33).contains(&g), "mid blend green {g}");
        // Out of bounds flags clipped, like pixel().
        fb.blend_pixel(-1, 10, BLACK, 128);
        assert!(fb.clipped);
    }

    #[test]
    fn thick_dashed_and_triangles_do_not_clip_in_bounds() {
        let mut fb: Fb = Fb::new();
        fb.rect_thick(10, 10, 100, 50, WHITE, 3);
        fb.rect_dashed(200, 10, 100, 50, WHITE, 6);
        fb.triangle(400, 100, 8, "right", WHITE);
        fb.diamond(500, 100, 8, WHITE);
        fb.disc_outline(600, 100, 20, WHITE);
        fb.polyline(&[(10, 200), (100, 220), (200, 200)], WHITE, false);
        fb.polyline_dashed(&[(10, 250), (100, 270), (200, 250)], WHITE, 6);
        assert!(!fb.clipped);
    }
}
