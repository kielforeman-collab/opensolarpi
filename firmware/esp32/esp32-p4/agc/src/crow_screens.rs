//! Clean-room CrowPanel screens, ported to the P4 AGC build.
//!
//! The S3 CrowPanel UI (`../../esp32-s3/crowpanel/src/screens.rs`) running on the
//! 10.1-inch DSI panel: Flow-only home screen, Charging, Battery detail
//! (10 packs, 5 per page), Battery history, Generator, a hamburger
//! drawer and a persistent status strip. Navigation is hamburger-only:
//! NO bottom tab bar on embedded panels (Kiel, Dec 11/12 — the bottom
//! bar is mobile-web-only), matching the native hi-res layout.
//! Light is the default theme;
//! Dark and E-ink are switchable from the menu.
//!
//! This is a SECOND UI option in the AGC crate, alongside the green
//! wireframe text-only UI (`screens.rs`). The AGC menu gains a
//! "CLEAN-ROOM UI" row to enter it; the Crow drawer's menu gains an
//! "AGC UI" row to leave it. Nothing in `screens.rs` was removed.
//!
//! How the port works (the S3 layout is hardcoded 800x480):
//! the render code below still draws in 800x480 *logical* coordinates,
//! through `CrowFb`, which scales to the physical framebuffer — identity
//! at 800x480. At 1280x800, `render` dispatches to the native hi-res
//! layout in `crow_hires.rs` instead of scaling this one up: the
//! backport below is the small-panel path only now. Font scales map
//! the same way here (2 -> 3, 3 -> 5, 4 -> 6, 5 -> 8, 8 -> 13 at
//! 1.6x) — kept for the record, since this path no longer renders at
//! 1280x800. Hit-testing maps physical tap coordinates back to logical
//! ones before calling `hit_at` (1280x800 hit-tests natively in
//! `crow_hires`). The host renderer asserts no screen clips a draw at
//! either size, in every theme.
//!
//! Text here is the pre-rasterized Inter atlas (`crate::font::AtlasFont`,
//! baked per physical size by `build.rs`), NOT the 5x7 bitmap font the
//! wireframe UI uses: the atlas is generated at each size's physical
//! scales (2, 3, 4, 5, 8 at 800x480; 2, 3, 4, 6, 8, 9, 14 for the
//! native 1280x800 hi-res layout, plus 5 and 13 for the scaled
//! backport the host tests still render), so the 1280x800 glyphs are
//! rasterized at that size, never the 800x480 bitmaps scaled 1.6x.
//! The shared framebuffer stays `Fb<BitmapFont>` (the wireframe UI
//! needs it); the Crow text goes through the atlas via the `Font`
//! trait's cross-framebuffer `draw_text`.
//!
//! Deliberate P4 differences from the S3 source:
//! - E-ink is switchable in the GUI here: the P4 has no outside theme
//!   switch, so the drawer theme buttons are enabled in every theme
//!   (on S3 they are disabled in E-ink, fixed by the outside switch).
//!   The drawer note says so in one line.
//! - A sixth drawer row, "AGC UI", switches back to the wireframe UI.
//! - Generator Start/Stop stays LOCKED on its own screen only, exactly
//!   as on S3 — no write path anywhere in this crate.
//! - Dedup rules from the AGC UI hold here too: strings 1-4 appear only
//!   on the Solar flow card (as PV1/PV2 totals), the inverter card is
//!   aggregate only.

use crate::crow_theme::{Palette, Theme};
use crate::font::AtlasFont;
use crate::network::{self, NetAction, NetGeom, NetUi};
use open_solar_esp32_common::demo;
use open_solar_esp32_common::fb::Fb;
use open_solar_esp32_common::font::Font;
use open_solar_esp32_common::selection::BrandSelection;
use open_solar_esp32_model as m;

// ---------------------------------------------------------------------------
// Scaling: the S3 layout is hardcoded 800x480 logical coordinates.
// `CrowFb` scales those to the physical framebuffer (identity at
// 800x480; uniform 1.6x, vertically centred, at 1280x800) and maps font
// scales the same way, so text stays proportional to the cards.
// Hit-testing maps physical taps back to logical coordinates.
// ---------------------------------------------------------------------------

/// Geometry for one physical panel size.
#[derive(Clone, Copy, Debug)]
pub struct CrowScale {
    /// Logical -> physical, x.
    pub kx: f32,
    /// Logical -> physical, y.
    pub ky: f32,
    /// Physical x offset of logical origin.
    pub ox: i32,
    /// Physical y offset of logical origin.
    pub oy: i32,
}

impl CrowScale {
    /// Scale for a physical framebuffer size. 800x480 is identity;
    /// 1280x800 is uniform 1.6x (800 * 1.6 = 1280 exactly, 480 * 1.6 =
    /// 768, leaving 32 px vertical slack split top/bottom).
    pub fn for_size(w: i32, h: i32) -> Self {
        if w <= 800 {
            CrowScale {
                kx: 1.0,
                ky: 1.0,
                ox: 0,
                oy: 0,
            }
        } else {
            let k = w as f32 / W as f32;
            CrowScale {
                kx: k,
                ky: k,
                ox: 0,
                oy: (h - (H as f32 * k) as i32) / 2,
            }
        }
    }

    /// Font scale at this size: logical scale * k, rounded. At 1.6x:
    /// 2 -> 3, 3 -> 5, 4 -> 6, 5 -> 8, 8 -> 13.
    pub fn font_scale(self, scale: u8) -> u8 {
        ((scale as f32 * self.kx).round() as u8).max(1)
    }

    /// Thickness/dash/radius at this size (at least 1 px).
    pub fn thick(self, t: i32) -> i32 {
        ((t as f32 * self.kx).round() as i32).max(1)
    }

    pub fn sx(self, x: i32) -> i32 {
        self.ox + (x as f32 * self.kx).round() as i32
    }

    pub fn sy(self, y: i32) -> i32 {
        self.oy + (y as f32 * self.ky).round() as i32
    }

    /// Map a physical tap back to logical coordinates.
    pub fn to_logical(self, x: i32, y: i32) -> (i32, i32) {
        (
            ((x - self.ox) as f32 / self.kx).round() as i32,
            ((y - self.oy) as f32 / self.ky).round() as i32,
        )
    }
}

/// Logical width of text at `scale`, in logical px (so layout math in
/// the render code below stays in logical coordinates). Measured with
/// the AtlasFont (pre-rasterized Inter), not the framebuffer's bitmap
/// font — the Crow UI draws all of its text through the atlas.
fn tw(s: &str, scale: u8, sc: CrowScale) -> i32 {
    (AtlasFont.text_width(s, sc.font_scale(scale)) as f32 / sc.kx).round() as i32
}

/// Framebuffer view in 800x480 logical coordinates. Every method takes
/// logical coordinates and scales them onto the physical `Fb`.
pub struct CrowFb<'a> {
    fb: &'a mut Fb,
    sc: CrowScale,
}

impl<'a> CrowFb<'a> {
    pub fn new(fb: &'a mut Fb, sc: CrowScale) -> Self {
        Self { fb, sc }
    }

    /// Logical text width, for layout math inside the render code.
    pub fn text_width(&self, s: &str, scale: u8) -> i32 {
        tw(s, scale, self.sc)
    }

    pub fn clear_with(&mut self, c: u16) {
        self.fb.clear_with(c);
    }

    pub fn pixel(&mut self, x: i32, y: i32, c: u16) {
        self.fb.pixel(self.sc.sx(x), self.sc.sy(y), c);
    }

    pub fn hline(&mut self, x0: i32, x1: i32, y: i32, c: u16) {
        let (a, b) = (self.sc.sx(x0.min(x1)), self.sc.sx(x0.max(x1)));
        self.fb.hline(a, b, self.sc.sy(y), c);
    }

    pub fn vline(&mut self, x: i32, y0: i32, y1: i32, c: u16) {
        let (a, b) = (self.sc.sy(y0.min(y1)), self.sc.sy(y0.max(y1)));
        self.fb.vline(self.sc.sx(x), a, b, c);
    }

    pub fn hline_dashed(&mut self, x0: i32, x1: i32, y: i32, c: u16, dash: i32) {
        let (a, b) = (self.sc.sx(x0.min(x1)), self.sc.sx(x0.max(x1)));
        self.fb
            .hline_dashed(a, b, self.sc.sy(y), c, self.sc.thick(dash));
    }

    pub fn vline_dashed(&mut self, x: i32, y0: i32, y1: i32, c: u16, dash: i32) {
        let (a, b) = (self.sc.sy(y0.min(y1)), self.sc.sy(y0.max(y1)));
        self.fb
            .vline_dashed(self.sc.sx(x), a, b, c, self.sc.thick(dash));
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: u16) {
        let x0 = self.sc.sx(x);
        let y0 = self.sc.sy(y);
        let x1 = self.sc.sx(x + w);
        let y1 = self.sc.sy(y + h);
        self.fb.fill_rect(x0, y0, x1 - x0, y1 - y0, c);
    }

    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: u16) {
        self.rect_thick(x, y, w, h, c, 2);
    }

    pub fn rect1(&mut self, x: i32, y: i32, w: i32, h: i32, c: u16) {
        self.rect_thick(x, y, w, h, c, 1);
    }

    pub fn rect_thick(&mut self, x: i32, y: i32, w: i32, h: i32, c: u16, t: i32) {
        let x0 = self.sc.sx(x);
        let y0 = self.sc.sy(y);
        let x1 = self.sc.sx(x + w);
        let y1 = self.sc.sy(y + h);
        self.fb
            .rect_thick(x0, y0, x1 - x0, y1 - y0, c, self.sc.thick(t));
    }

    pub fn rect_dashed(&mut self, x: i32, y: i32, w: i32, h: i32, c: u16, dash: i32) {
        let x0 = self.sc.sx(x);
        let y0 = self.sc.sy(y);
        let x1 = self.sc.sx(x + w);
        let y1 = self.sc.sy(y + h);
        self.fb
            .rect_dashed(x0, y0, x1 - x0, y1 - y0, c, self.sc.thick(dash));
    }

    pub fn line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, c: u16, thick: bool) {
        self.fb.line(
            self.sc.sx(x0),
            self.sc.sy(y0),
            self.sc.sx(x1),
            self.sc.sy(y1),
            c,
            thick && self.sc.kx > 1.0,
        );
    }

    pub fn line_dashed(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, c: u16, dash: i32) {
        self.fb.line_dashed(
            self.sc.sx(x0),
            self.sc.sy(y0),
            self.sc.sx(x1),
            self.sc.sy(y1),
            c,
            self.sc.thick(dash),
        );
    }

    pub fn polyline(&mut self, pts: &[(i32, i32)], c: u16, thick: bool) {
        let mapped: Vec<(i32, i32)> = pts
            .iter()
            .map(|&(x, y)| (self.sc.sx(x), self.sc.sy(y)))
            .collect();
        self.fb.polyline(&mapped, c, thick);
    }

    pub fn polyline_dashed(&mut self, pts: &[(i32, i32)], c: u16, dash: i32) {
        let mapped: Vec<(i32, i32)> = pts
            .iter()
            .map(|&(x, y)| (self.sc.sx(x), self.sc.sy(y)))
            .collect();
        self.fb.polyline_dashed(&mapped, c, self.sc.thick(dash));
    }

    pub fn disc(&mut self, cx: i32, cy: i32, r: i32, c: u16) {
        self.fb
            .disc(self.sc.sx(cx), self.sc.sy(cy), self.sc.thick(r), c);
    }

    pub fn disc_outline(&mut self, cx: i32, cy: i32, r: i32, c: u16) {
        self.fb
            .disc_outline(self.sc.sx(cx), self.sc.sy(cy), self.sc.thick(r), c);
    }

    pub fn triangle(&mut self, ax: i32, ay: i32, s: i32, dir: &str, c: u16) {
        self.fb
            .triangle(self.sc.sx(ax), self.sc.sy(ay), self.sc.thick(s), dir, c);
    }

    pub fn diamond(&mut self, cx: i32, cy: i32, r: i32, c: u16) {
        self.fb
            .diamond(self.sc.sx(cx), self.sc.sy(cy), self.sc.thick(r), c);
    }

    /// Text through the pre-rasterized Inter atlas (`AtlasFont`), NOT
    /// the framebuffer's bitmap font: the shared `Fb<BitmapFont>` serves
    /// both the wireframe UI and this one, and the Crow text is drawn
    /// with the atlas at the physical scale for this panel size.
    pub fn text(&mut self, x: i32, y: i32, s: &str, scale: u8, c: u16) {
        AtlasFont.draw_text(
            self.fb,
            self.sc.sx(x),
            self.sc.sy(y),
            s,
            self.sc.font_scale(scale),
            c,
        );
    }

    pub fn text_right(&mut self, x_right: i32, y: i32, s: &str, scale: u8, c: u16) {
        // Right edge in logical coords: measure in logical width, then
        // place the physical text so its right edge lands on sx(x_right).
        let w = tw(s, scale, self.sc);
        let x = self.sc.sx(x_right - w);
        AtlasFont.draw_text(self.fb, x, self.sc.sy(y), s, self.sc.font_scale(scale), c);
    }

    pub fn text_center(&mut self, cx: i32, y: i32, s: &str, scale: u8, c: u16) {
        let w = tw(s, scale, self.sc);
        let x = self.sc.sx(cx - w / 2);
        AtlasFont.draw_text(self.fb, x, self.sc.sy(y), s, self.sc.font_scale(scale), c);
    }
}

/// Panel width (px).
pub const W: i32 = 800;
/// Panel height (px).
pub const H: i32 = 480;
/// Status strip height (px).
pub const STRIP_H: i32 = 56;
/// Content bottom edge (px): 12 px margin, no bottom tab bar.
pub const CONTENT_BOTTOM: i32 = H - 12;
/// Side margin (px).
pub const MARGIN: i32 = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrowScreen {
    Flow,
    Charging,
    Battery,
    History,
    Generator,
    /// Inverter detail: every decoded register, paged (drawer row).
    Inverter,
    /// Ethernet/MQTT/UPDATE settings (drawer NETWORK row, `network.rs`).
    Network,
}

impl CrowScreen {
    pub const ALL: [CrowScreen; 7] = [
        CrowScreen::Flow,
        CrowScreen::Charging,
        CrowScreen::Battery,
        CrowScreen::History,
        CrowScreen::Generator,
        CrowScreen::Inverter,
        CrowScreen::Network,
    ];
}

/// UI state owned by the main loop (not the model).
#[derive(Clone, Copy, Debug)]
pub struct Ui {
    pub screen: CrowScreen,
    pub theme: Theme,
    pub drawer_open: bool,
    /// Battery detail page: 0 = packs 1-5, 1 = packs 6-10.
    pub battery_page: u8,
    /// Inverter detail page.
    pub detail_page: u8,
    /// Milliseconds since boot, for the flow-dot crawl (colour themes).
    pub anim_ms: u64,
    /// Network screen state (tab + Ethernet editor), shared with the
    /// wireframe UI so it survives switching between them.
    pub net: NetUi,
}

impl Default for Ui {
    fn default() -> Self {
        Self {
            screen: CrowScreen::Flow,
            theme: Theme::Light,
            drawer_open: false,
            battery_page: 0,
            detail_page: 0,
            anim_ms: 0,
            net: NetUi::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    OpenDrawer,
    CloseDrawer,
    Goto(CrowScreen),
    BatteryPagePrev,
    BatteryPageNext,
    DetailPrev,
    DetailNext,
    ThemeLight,
    ThemeDark,
    /// P4 only: a third drawer button switches to E-ink (on S3 the
    /// theme is fixed by the outside switch, so there is no such button).
    ThemeEink,
    GenStart,
    GenStop,
    /// Tap on the locked generator button: no-op (rendered as locked).
    GenLocked,
    /// Drawer row "AGC UI": leave the clean-room UI for the wireframe UI.
    SwitchToAgc,
    /// Drawer INVERTER row: cycle the installed inverter brand.
    CycleInverter,
    /// Drawer BATTERY row: cycle the installed battery brand.
    CycleBattery,
    /// Network screen tap (tabs/fields/keyboard, `network.rs`).
    Net(NetAction),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    pub fn cx(self) -> i32 {
        self.x + self.w / 2
    }

    pub fn cy(self) -> i32 {
        self.y + self.h / 2
    }
}

/// All hit-testable rectangles, computed once per panel size.
pub struct Layout {
    pub hamburger: Rect,
    pub flow_solar: Rect,
    pub flow_inv: Rect,
    pub flow_home: Rect,
    pub flow_gen: Rect,
    pub flow_batt: Rect,
    pub gen_button: Rect,
    pub pager_prev: Rect,
    pub pager_next: Rect,
    pub pager_pill: Rect,
    pub drawer_close: Rect,
    pub drawer_items: [Rect; 8],
    pub brand_inv_row: Rect,
    pub brand_batt_row: Rect,
    pub theme_light_btn: Rect,
    pub theme_dark_btn: Rect,
    pub theme_eink_btn: Rect,
}

impl Layout {
    pub fn for_800x480() -> Self {
        Self {
            hamburger: Rect::new(12, 6, 44, 44),
            // No bottom tab bar: flow cards fill strip..CONTENT_BOTTOM
            // (56..468), two 200 px rows with a 12 px gap.
            flow_solar: Rect::new(12, 56, 216, 200),
            flow_inv: Rect::new(244, 56, 312, 200),
            flow_home: Rect::new(572, 56, 216, 200),
            flow_gen: Rect::new(12, 268, 216, 200),
            flow_batt: Rect::new(244, 268, 544, 200),
            gen_button: Rect::new(24, 354, 180, 56),
            // Large pill pager buttons (Kiel, Dec 11): 150x72 touch
            // targets filling the row between the pack cards (end
            // y=372) and the bottom margin, PAGE pill same height.
            pager_prev: Rect::new(170, 384, 150, 72),
            pager_next: Rect::new(480, 384, 150, 72),
            pager_pill: Rect::new(332, 384, 136, 72),
            drawer_close: Rect::new(240, 8, 44, 44),
            // Drawer rows stretch to fill the full drawer height:
            // seven nav rows (NETWORK + AGC UI included), two brand
            // rows, theme buttons — no dead space at the bottom.
            drawer_items: [
                Rect::new(8, 52, 280, 33),
                Rect::new(8, 88, 280, 33),
                Rect::new(8, 124, 280, 33),
                Rect::new(8, 160, 280, 33),
                Rect::new(8, 196, 280, 33),
                Rect::new(8, 232, 280, 33),
                Rect::new(8, 268, 280, 33),
                Rect::new(8, 304, 280, 33),
            ],
            brand_inv_row: Rect::new(8, 342, 280, 38),
            brand_batt_row: Rect::new(8, 384, 280, 38),
            theme_light_btn: Rect::new(16, 428, 88, 42),
            theme_dark_btn: Rect::new(112, 428, 88, 42),
            theme_eink_btn: Rect::new(208, 428, 88, 42),
        }
    }
}

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

/// Word-wrap `s` to lines no wider than `max_w` logical px at
/// `scale` (widths measured through the CrowFb, i.e. at the mapped
/// font scale, so a wrapped line fits at either physical size).
pub fn wrap(fb: &CrowFb, s: &str, max_w: i32, scale: u8) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in s.split(' ') {
        let trial = if cur.is_empty() {
            word.to_string()
        } else {
            format!("{} {}", cur, word)
        };
        if fb.text_width(&trial, scale) <= max_w {
            cur = trial;
        } else {
            if !cur.is_empty() {
                lines.push(cur);
            }
            cur = word.to_string();
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

fn fmt1(v: Option<f32>) -> String {
    match v {
        Some(x) => format!("{:.1}", x),
        None => "—".to_string(),
    }
}

fn kw(v: Option<f32>) -> String {
    match v {
        Some(x) => format!("{:.1} KW", x),
        None => "— KW".to_string(),
    }
}

fn kwh(v: Option<f32>) -> String {
    match v {
        Some(x) => format!("{:.1} KWH", x),
        None => "— KWH".to_string(),
    }
}

/// MPPT totals: PV1 = strings 1+2, PV2 = strings 3+4.
/// `None` when no string on that MPPT is live — "PV1 — KW", never a
/// 0.0 total for missing data.
fn mppt_kw(s: &m::SystemState, mppt: u8) -> Option<f32> {
    let mut sum = 0.0f32;
    let mut any = false;
    for st in s.strings.iter().flatten() {
        if st.mppt == mppt {
            sum += st.kw;
            any = true;
        }
    }
    if any {
        Some(sum)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Render entry point
// ---------------------------------------------------------------------------

/// Render the clean-room UI into a physical framebuffer of any
/// supported size. 1280x800 uses the native hi-res layout
/// (`crow_hires`); 800x480 keeps the S3 backport.
pub fn render(fb: &mut Fb, s: &m::SystemState, ui: &Ui) {
    if fb.width() == 1280 && fb.height() == 800 {
        // Same stale-reading gate as the backport path.
        let gated = s.gated_for_display();
        crate::crow_hires::render(fb, &gated, ui);
        return;
    }
    let sc = CrowScale::for_size(fb.width() as i32, fb.height() as i32);
    let mut cfb = CrowFb::new(fb, sc);
    render_inner(&mut cfb, s, ui);
}

/// Test-only: render the 800x480 backport scaled 1.6x into a 1280x800
/// framebuffer — the layout the hi-res module replaces. Lets the
/// hi-res tests prove the new layout is genuinely different.
#[cfg(test)]
pub fn render_scaled_1280_for_test(fb: &mut Fb, s: &m::SystemState, ui: &Ui) {
    let sc = CrowScale::for_size(1280, 800);
    let mut cfb = CrowFb::new(fb, sc);
    render_inner(&mut cfb, s, ui);
}

/// Hit-test a physical tap. 1280x800 uses the native hi-res layout
/// (coordinates are already physical); 800x480 maps to logical
/// coordinates first.
pub fn hit_at_physical(
    x: i32,
    y: i32,
    s: &m::SystemState,
    ui: &Ui,
    w: i32,
    h: i32,
) -> Option<Action> {
    if w == 1280 && h == 800 {
        return crate::crow_hires::hit_at(x, y, s, ui);
    }
    let sc = CrowScale::for_size(w, h);
    let (lx, ly) = sc.to_logical(x, y);
    hit_at(lx, ly, s, ui, &Layout::for_800x480())
}

fn render_inner(fb: &mut CrowFb, s: &m::SystemState, ui: &Ui) {
    let pal = ui.theme.palette();
    fb.clear_with(pal.bg);
    // Stale readings render "—", never a frozen or zero number: gate
    // the state once here, so every screen below reads gated values.
    // Demo data is fresh by construction, so this is a no-op for the
    // simulator and the host renders.
    let s = s.gated_for_display();
    match ui.screen {
        CrowScreen::Flow => render_flow(fb, &s, ui, &pal),
        CrowScreen::Charging => render_charging(fb, &s, ui, &pal),
        CrowScreen::Battery => render_battery(fb, &s, ui, &pal),
        CrowScreen::History => render_history(fb, &s, ui, &pal),
        CrowScreen::Generator => render_generator(fb, &s, ui, &pal),
        CrowScreen::Inverter => render_inverter_detail(fb, &s, ui, &pal),
        CrowScreen::Network => {
            network::render_crow(fb, &s, &ui.net, &NetGeom::crow_800x480(), &pal)
        }
    }
    render_strip(fb, &s, ui, &pal);
    if ui.drawer_open {
        render_drawer(fb, &s, ui, &pal);
    }
    // Keyboard overlay last: it covers the bottom while editing.
    if ui.screen == CrowScreen::Network {
        network::render_crow_keyboard(fb, &s, &ui.net, &NetGeom::crow_800x480(), &pal);
    }
}

/// Card outline in the theme's weight, with the node colour on top in
/// colour themes. E-ink: plain 3 px black outline (colour is black).
fn card_outline(fb: &mut CrowFb, r: Rect, pal: &Palette) {
    fb.fill_rect(r.x, r.y, r.w, r.h, pal.panel);
    fb.rect_thick(r.x, r.y, r.w, r.h, pal.line, pal.outline_w);
}

/// Coloured top rule on a flow card (colour themes only; E-ink has no
/// colour to rule with — the outline carries it).
fn top_rule(fb: &mut CrowFb, r: Rect, c: u16, pal: &Palette) {
    if pal.outline_w == 1 {
        fb.fill_rect(r.x, r.y, r.w, 4, c);
    }
}

fn section_header(fb: &mut CrowFb, title: &str, sub: &[&str], pal: &Palette) {
    fb.text(MARGIN, 66, title, 3, pal.ink);
    let mut y = 96;
    for line in sub {
        fb.text(MARGIN, y, line, 2, pal.muted);
        y += 18;
    }
}

// ---------------------------------------------------------------------------
// Status strip
// ---------------------------------------------------------------------------

fn render_strip(fb: &mut CrowFb, s: &m::SystemState, _ui: &Ui, pal: &Palette) {
    fb.fill_rect(0, 0, W, STRIP_H, pal.panel);
    fb.hline(0, W - 1, STRIP_H - 1, pal.line);
    if pal.outline_w > 1 {
        fb.hline(0, W - 1, STRIP_H - 2, pal.line);
        fb.hline(0, W - 1, STRIP_H - 3, pal.line);
    }

    // Hamburger (44x44).
    let ham = Layout::for_800x480().hamburger;
    fb.rect_thick(ham.x, ham.y, ham.w, ham.h, pal.line, pal.outline_w);
    for i in 0..3 {
        let y = ham.y + 13 + i * 9;
        fb.fill_rect(ham.x + 10, y, 24, 3, pal.ink);
    }

    // State word + dot.
    let running = demo::gen_running(s.gen_kw);
    let (word, dot_c) = if running {
        ("GEN RUNNING", pal.gen)
    } else {
        match demo::batt_direction(s.batt_kw).0 {
            "CHARGING" => ("CHARGING", pal.batt),
            "DISCHARGING" => ("DISCHARGING", pal.batt),
            _ => ("IDLE", pal.muted),
        }
    };
    if pal.outline_w > 1 {
        // E-ink: square dot, diamond when the generator runs.
        if running {
            fb.diamond(76, 28, 7, pal.ink);
        } else {
            fb.fill_rect(69, 21, 14, 14, pal.ink);
        }
    } else {
        fb.disc(76, 28, 6, dot_c);
    }
    fb.text(92, 21, word, 2, pal.ink);

    // Right-aligned group: alarm pill | freshness | clock.
    let clock = &s.clock_hhmm;
    let clock_w = fb.text_width(clock, 2);
    let clock_x = W - MARGIN - clock_w;
    fb.text(clock_x, 21, clock, 2, pal.ink);

    // Never "LIVE - 0 S AGO" with no poll yet, and never "LIVE" for a
    // stale poll: the word is the freshness truth on the strip.
    let (fresh, fresh_live): (String, bool) = if s.demo_mode {
        (
            if pal.outline_w > 1 {
                "DEMO - STATIC".to_string()
            } else {
                "DEMO - SAMPLE".to_string()
            },
            true,
        )
    } else if pal.outline_w > 1 {
        ("STATIC - FULL REFRESH".to_string(), true)
    } else {
        match s.inverter_ts_ms {
            None => ("NO LIVE DATA".to_string(), false),
            Some(ts) => {
                let secs = (s.now_ms.saturating_sub(ts) / 1000).min(99);
                if s.inverter_is_stale() {
                    (format!("STALE - {} S AGO", secs), false)
                } else {
                    (format!("LIVE - {} S AGO", secs), true)
                }
            }
        }
    };
    let fresh_w = fb.text_width(&fresh, 2);
    let fresh_x = clock_x - 16 - fresh_w;
    // Freshness dot (green in colour themes when live, dim otherwise;
    // E-ink has none — the word carries it).
    if pal.outline_w == 1 {
        fb.disc(
            fresh_x - 12,
            28,
            4,
            if fresh_live { pal.alarm_dot } else { pal.muted },
        );
    }
    fb.text(fresh_x, 21, &fresh, 2, pal.muted);

    // Alarm pill: worst alarm only (none in demo — "✓ NO ALARMS").
    let pill_text = "✓ NO ALARMS";
    let pill_w = fb.text_width(pill_text, 2) + 24;
    let pill_x = fresh_x - 12 - pill_w;
    fb.fill_rect(pill_x, 10, pill_w, 36, pal.alarm_bg);
    fb.rect_thick(pill_x, 10, pill_w, 36, pal.line, pal.outline_w);
    fb.text_center(pill_x + pill_w / 2, 21, pill_text, 2, pal.alarm_ink);
}

// ---------------------------------------------------------------------------
// Flow (home)
// ---------------------------------------------------------------------------

fn render_flow(fb: &mut CrowFb, s: &m::SystemState, ui: &Ui, pal: &Palette) {
    let lay = Layout::for_800x480();

    // Flow lines BEHIND the cards (visible only in the gaps, as in the
    // mockup). Arrowheads point into the receiving node.
    draw_flow_lines(fb, s, ui, pal);

    // Solar (top-left).
    let r = lay.flow_solar;
    card_outline(fb, r, pal);
    top_rule(fb, r, pal.solar, pal);
    fb.text(r.x + 12, r.y + 16, "SOLAR", 2, pal.muted);
    fb.text(r.x + 12, r.y + 56, &kw(s.solar_kw), 5, pal.ink);
    fb.text(
        r.x + 12,
        r.y + 118,
        &format!("{} TODAY", kwh(s.solar_today_kwh)),
        2,
        pal.muted,
    );
    fb.text(
        r.x + 12,
        r.y + 142,
        &format!("PV1 {}", kw(mppt_kw(s, 1))),
        2,
        pal.muted,
    );
    fb.text(
        r.x + 12,
        r.y + 166,
        &format!("PV2 {}", kw(mppt_kw(s, 2))),
        2,
        pal.muted,
    );

    // Inverter (top-centre, dark card in Light, light card in Dark).
    let r = lay.flow_inv;
    fb.fill_rect(r.x, r.y, r.w, r.h, pal.inv_bg);
    fb.rect_thick(r.x, r.y, r.w, r.h, pal.line, pal.outline_w);
    let sel = BrandSelection::from_keys(Some(&s.inverter_brand), Some(&s.battery_brand));
    fb.text(
        r.x + 12,
        r.y + 16,
        &format!("INVERTER - {}", sel.inverter_model_short()),
        2,
        pal.inv_label,
    );
    let dir = if demo::gen_running(s.gen_kw) {
        "GEN / BATTERY"
    } else if demo::batt_direction(s.batt_kw).0 == "DISCHARGING" {
        "BATTERY / HOME"
    } else {
        "SOLAR / BATTERY"
    };
    fb.text(r.x + 12, r.y + 56, dir, 3, pal.inv_ink);
    fb.text(
        r.x + 12,
        r.y + 118,
        "OUT 120/240 V - 60 HZ",
        2,
        pal.inv_label,
    );
    let sc = demo::self_consumed_pct(s.load_today_kwh, s.solar_today_kwh);
    // "SELF-CONSUMED TODAY 100%" is one char too wide for the card, so
    // the 100% form drops "TODAY".
    let sc_line = match sc {
        Some(v) if v >= 99.5 => format!("SELF-CONSUMED {:.0}%", v),
        Some(v) => format!("SELF-CONSUMED TODAY {:.0}%", v),
        None => "SELF-CONSUMED TODAY —%".to_string(),
    };
    fb.text(r.x + 12, r.y + 142, &sc_line, 2, pal.inv_label);
    fb.text(
        r.x + 12,
        r.y + 166,
        &format!("GRID {}", kw(s.grid_kw)),
        2,
        pal.inv_label,
    );

    // Home load (top-right).
    let r = lay.flow_home;
    card_outline(fb, r, pal);
    top_rule(fb, r, pal.home, pal);
    if pal.outline_w > 1 {
        // E-ink: home node is double-ruled.
        fb.rect1(r.x + 5, r.y + 5, r.w - 10, r.h - 10, pal.line);
    }
    fb.text(r.x + 12, r.y + 16, "HOME LOAD", 2, pal.muted);
    fb.text(r.x + 12, r.y + 56, &kw(s.load_kw), 5, pal.ink);
    fb.text(
        r.x + 12,
        r.y + 118,
        &format!("{} TODAY", kwh(s.load_today_kwh)),
        2,
        pal.muted,
    );
    let discharge = match s.batt_kw {
        Some(kw) if kw < 0.0 => Some(-kw),
        Some(_) => Some(0.0),
        None => None,
    };
    fb.text(
        r.x + 12,
        r.y + 142,
        &match discharge {
            Some(d) => format!("BACKUP {:.1} KW", d),
            None => "BACKUP — KW".to_string(),
        },
        2,
        pal.muted,
    );

    // Generator (bottom-left).
    let r = lay.flow_gen;
    card_outline(fb, r, pal);
    top_rule(fb, r, pal.gen, pal);
    if pal.outline_w > 1 && !demo::gen_running(s.gen_kw) {
        // E-ink: generator node is dashed while idle.
        fb.rect_dashed(r.x, r.y, r.w, r.h, pal.line, 8);
    }
    fb.text(r.x + 12, r.y + 16, "GENERATOR", 2, pal.muted);
    if demo::gen_running(s.gen_kw) {
        fb.text(r.x + 12, r.y + 56, "RUNNING", 4, pal.ink);
        fb.text(r.x + 12, r.y + 104, &kw(s.gen_kw), 3, pal.ink);
    } else {
        fb.text(r.x + 12, r.y + 56, "OFF", 5, pal.ink);
        fb.text(r.x + 12, r.y + 104, &kw(s.gen_kw), 3, pal.ink);
    }
    fb.text(
        r.x + 12,
        r.y + 140,
        if demo::gen_running(s.gen_kw) {
            "CHARGING BATTERY"
        } else {
            "STANDBY"
        },
        2,
        pal.muted,
    );
    fb.text(
        r.x + 12,
        r.y + 176,
        &format!("{} H RUN TOTAL", s.gen_runtime_h),
        2,
        pal.muted,
    );

    // Battery (bottom, spanning columns 2-3). SoC is the largest number
    // on the screen.
    let r = lay.flow_batt;
    card_outline(fb, r, pal);
    top_rule(fb, r, pal.batt, pal);
    fb.text(r.x + 12, r.y + 16, "BATTERY", 2, pal.muted);
    fb.text(
        r.x + 12,
        r.y + 56,
        &match s.batt_soc {
            Some(v) => format!("{:.0}%", v),
            None => "—%".to_string(),
        },
        8,
        pal.ink,
    );
    let (dir_word, dir_kw) = demo::batt_direction(s.batt_kw);
    let dir_line = if dir_word == "IDLE" {
        format!("{} - {} KW", dir_word, fmt1(dir_kw.map(|k| k.abs())))
    } else if dir_word == "CHARGING" {
        format!("▲ {} - {} KW", dir_word, fmt1(dir_kw.map(|k| k.abs())))
    } else {
        format!("▼ {} - {} KW", dir_word, fmt1(dir_kw.map(|k| k.abs())))
    };
    fb.text(r.x + 166, r.y + 60, &dir_line, 3, pal.batt);
    // Progress bar (SoC). No live SoC: the bar stays empty under "—%".
    let bar = Rect::new(r.x + 166, r.y + 102, 340, 16);
    fb.rect_thick(bar.x, bar.y, bar.w, bar.h, pal.line, pal.outline_w);
    let frac = s
        .batt_soc
        .map(|v| v.clamp(0.0, 100.0) / 100.0)
        .unwrap_or(0.0);
    let fill_w = ((bar.w - 2 * pal.outline_w) as f32 * frac) as i32;
    if fill_w > 0 {
        fb.fill_rect(
            bar.x + pal.outline_w,
            bar.y + pal.outline_w,
            fill_w,
            bar.h - 2 * pal.outline_w,
            pal.batt,
        );
    }
    fb.text(r.x + 166, r.y + 138, "10 X RX-LFP48100", 2, pal.muted);
    fb.text(
        r.x + 166,
        r.y + 158,
        &format!("{} OF 51.2 KWH STORED", fmt1(s.batt_kwh)),
        2,
        pal.muted,
    );
    let eta = demo::hours_to_full(s.batt_kw, s.batt_kwh);
    let eta_line = match eta {
        Some(h) => format!("ETA {:.1} H TO FULL - RESERVE 20%", h),
        None => "NOT CHARGING - RESERVE 20%".to_string(),
    };
    fb.text(r.x + 166, r.y + 178, &eta_line, 2, pal.muted);
}

/// Flow lines in the gaps between cards, with arrowheads. Colour themes
/// add crawling dots on the active paths; E-ink is static arrowheads.
fn draw_flow_lines(fb: &mut CrowFb, s: &m::SystemState, ui: &Ui, pal: &Palette) {
    // Segments are source -> target, so the crawl dot and the arrowhead
    // both travel toward the receiving node.
    let running = demo::gen_running(s.gen_kw);
    let (dir_word, _) = demo::batt_direction(s.batt_kw);
    let charging = dir_word == "CHARGING";
    // Solar and home segments are live only while those readings exist
    // and flow: a "— KW" card must not sit at the end of a crawling
    // dot. (Demo data is always live, so demo renders are unchanged.)
    let solar_live = s.solar_kw.is_some_and(|kw| kw > 0.0);
    let home_live = s.load_kw.is_some_and(|kw| kw > 0.0);
    let segs: [(i32, i32, i32, i32, u16, bool, &str); 4] = [
        (228, 156, 242, 156, pal.solar, solar_live, "right"), // solar -> inverter
        (556, 156, 570, 156, pal.home, home_live, "right"),   // inverter -> home
        (400, 256, 400, 268, pal.batt, charging, "down"),     // inverter -> battery
        (120, 268, 120, 256, pal.gen, running, "up"),         // generator -> inverter
    ];
    for (x0, y0, x1, y1, c, active, dir) in segs {
        if active {
            fb.line(x0, y0, x1, y1, c, false);
        } else {
            // Idle path: dashed (E-ink) or thin muted (colour themes).
            if pal.outline_w > 1 {
                fb.line_dashed(x0, y0, x1, y1, c, 4);
            } else {
                fb.line(x0, y0, x1, y1, pal.muted, false);
            }
        }
        // Arrowhead at the receiving end, fully inside the gap.
        let (ax, ay) = match dir {
            "right" => (x1 - 4, y1),
            "down" => (x1, y1 - 4),
            _ => (x1, y1 + 4), // "up": apex points up, base below
        };
        fb.triangle(ax, ay, 4, dir, c);
        // Crawling dot on active paths (colour themes only).
        if pal.flow_dots && active {
            let len = ((x1 - x0).abs() + (y1 - y0).abs()).max(1);
            let t = ((ui.anim_ms / 60) % len as u64) as i32;
            let (dx, dy) = if x1 != x0 {
                (x0 + t * (x1 - x0).signum(), y0)
            } else {
                (x0, y0 + t * (y1 - y0).signum())
            };
            fb.disc(dx, dy, 3, c);
        }
    }
}

// ---------------------------------------------------------------------------
// Charging (drawer only)
// ---------------------------------------------------------------------------

fn render_charging(fb: &mut CrowFb, s: &m::SystemState, ui: &Ui, pal: &Palette) {
    let _ = ui;
    section_header(
        fb,
        "CHARGING",
        &["WHERE THE BATTERY CHARGE IS COMING FROM, AND HOW LONG IS LEFT"],
        pal,
    );
    let cards = [
        Rect::new(12, 140, 376, 158),
        Rect::new(412, 140, 376, 158),
        Rect::new(12, 310, 376, 158),
        Rect::new(412, 310, 376, 158),
    ];
    // Card 1: charge rate.
    let r = cards[0];
    card_outline(fb, r, pal);
    fb.text(r.x + 12, r.y + 10, "CHARGE RATE", 2, pal.muted);
    fb.text(r.x + 12, r.y + 44, &kw(s.batt_kw), 4, pal.ink);
    for (i, line) in wrap(
        fb,
        "INTO THE BATTERY BANK RIGHT NOW - DIRECTION IS ALWAYS A WORD: CHARGING OR DISCHARGING",
        352,
        2,
    )
    .iter()
    .enumerate()
    {
        fb.text(r.x + 12, r.y + 94 + i as i32 * 18, line, 2, pal.muted);
    }
    // Card 2: source.
    let r = cards[1];
    card_outline(fb, r, pal);
    fb.text(r.x + 12, r.y + 10, "SOURCE", 2, pal.muted);
    fb.text(r.x + 12, r.y + 44, "SOLAR FIRST", 4, pal.ink);
    for (i, line) in wrap(
        fb,
        "SOLAR SURPLUS CHARGES THE BANK; THE GENERATOR ONLY ADDS CHARGE WHILE IT IS RUNNING.",
        352,
        2,
    )
    .iter()
    .enumerate()
    {
        fb.text(r.x + 12, r.y + 94 + i as i32 * 18, line, 2, pal.muted);
    }
    // Card 3: time to full.
    let r = cards[2];
    card_outline(fb, r, pal);
    fb.text(r.x + 12, r.y + 10, "TIME TO FULL", 2, pal.muted);
    let eta = demo::hours_to_full(s.batt_kw, s.batt_kwh);
    fb.text(
        r.x + 12,
        r.y + 44,
        &match eta {
            Some(h) => format!("{:.1} H", h),
            None => "— H".to_string(),
        },
        4,
        pal.ink,
    );
    for (i, line) in wrap(
        fb,
        "AT THE CURRENT CHARGE RATE - RESERVE FLOOR STAYS AT 20%",
        352,
        2,
    )
    .iter()
    .enumerate()
    {
        fb.text(r.x + 12, r.y + 94 + i as i32 * 18, line, 2, pal.muted);
    }
    // Card 4: stored now.
    let r = cards[3];
    card_outline(fb, r, pal);
    fb.text(r.x + 12, r.y + 10, "STORED NOW", 2, pal.muted);
    fb.text(
        r.x + 12,
        r.y + 44,
        &format!("{} KWH", fmt1(s.batt_kwh)),
        4,
        pal.ink,
    );
    for (i, line) in wrap(
        fb,
        "OF 51.2 KWH TOTAL ACROSS 10 X RX-LFP48100 PACKS",
        352,
        2,
    )
    .iter()
    .enumerate()
    {
        fb.text(r.x + 12, r.y + 94 + i as i32 * 18, line, 2, pal.muted);
    }
}

/// One large pill-shaped pager button: filled accent when enabled,
/// muted outline when disabled, label centred. Drawn as a rect with
/// semicircular ends (discs at both ends).
fn pager_button(fb: &mut CrowFb, r: Rect, label: &str, enabled: bool, pal: &Palette) {
    let rad = r.h / 2;
    let cy = r.y + rad;
    if enabled {
        fb.fill_rect(r.x + rad, r.y, r.w - 2 * rad, r.h, pal.accent);
        fb.disc(r.x + rad, cy, rad, pal.accent);
        fb.disc(r.x + r.w - rad, cy, rad, pal.accent);
        fb.text_center(r.cx(), r.y + 24, label, 3, pal.bg);
    } else {
        fb.disc_outline(r.x + rad, cy, rad, pal.muted);
        fb.disc_outline(r.x + r.w - rad, cy, rad, pal.muted);
        // Cover the inner halves of the two circles so only the
        // pill outline remains, then redraw the straight edges.
        fb.fill_rect(r.x + rad, r.y + 1, r.w - 2 * rad, r.h - 2, pal.bg);
        fb.hline(r.x + rad, r.x + r.w - rad, r.y, pal.muted);
        fb.hline(r.x + rad, r.x + r.w - rad, r.y + r.h - 1, pal.muted);
        fb.text_center(r.cx(), r.y + 24, label, 3, pal.muted);
    }
}

// ---------------------------------------------------------------------------
// Battery detail (10 packs, 5 per page)
// ---------------------------------------------------------------------------

fn render_battery(fb: &mut CrowFb, s: &m::SystemState, ui: &Ui, pal: &Palette) {
    let lay = Layout::for_800x480();
    section_header(
        fb,
        "BATTERY - 10 PACKS",
        &[
            "51.2 V NOMINAL - 1,000 AH - 51.2 KWH TOTAL",
            "TAP PREV OR NEXT TO FLIP PACKS",
        ],
        pal,
    );
    let page = (ui.battery_page as usize).min(1);
    for i in 0..5 {
        let idx = page * 5 + i;
        let x = 12 + (i as i32) * 157;
        let r = Rect::new(x, 140, 145, 232);
        card_outline(fb, r, pal);
        fb.text(r.x + 8, r.y + 12, &format!("PACK {}", idx + 1), 2, pal.ink);
        fb.text(r.x + 6, r.y + 34, "RX-LFP48100", 2, pal.muted);
        let pack = s.packs[idx];
        let soc_txt = match pack {
            Some(p) => format!("{:.0}%", p.soc),
            None => "—%".to_string(),
        };
        fb.text(r.x + 8, r.y + 84, &soc_txt, 5, pal.batt);
        // Mini SoC bar. No live pack: the bar stays empty under "—%".
        let bar = Rect::new(r.x + 8, r.y + 150, 129, 10);
        fb.rect_thick(bar.x, bar.y, bar.w, bar.h, pal.line, 1);
        let fill_w = match pack {
            Some(p) => ((bar.w - 2) as f32 * (p.soc.clamp(0.0, 100.0) / 100.0)) as i32,
            None => 0,
        };
        if fill_w > 0 {
            fb.fill_rect(bar.x + 1, bar.y + 1, fill_w, bar.h - 2, pal.batt);
        }
        let volts = match pack {
            Some(p) => format!("{:.1}V {}C", p.volts, p.temp_c as i32),
            None => "— V — C".to_string(),
        };
        fb.text(r.x + 8, r.y + 178, &volts, 2, pal.muted);
        // Pack health from the model's deviation rule (nominal within
        // 0.1 V of the 53.0 V mini-track centre).
        let health_word = match pack {
            None => "—",
            Some(p) if demo::pack_healthy(&p) => "HEALTHY",
            Some(_) => "CHECK",
        };
        fb.text(r.x + 8, r.y + 202, health_word, 2, pal.muted);
    }

    // Pager: large pill buttons flanking the dark "PAGE n OF 2"
    // pill. Enabled = accent fill, disabled = muted outline; the
    // whole 150x64 rect is the touch target.
    pager_button(fb, lay.pager_prev, "< PREV", page == 1, pal);
    pager_button(fb, lay.pager_next, "NEXT >", page == 0, pal);
    let pill = lay.pager_pill;
    fb.fill_rect(pill.x, pill.y, pill.w, pill.h, pal.ink);
    fb.text_center(
        pill.cx(),
        pill.y + 28,
        &format!("PAGE {} OF 2", page + 1),
        2,
        pal.bg,
    );
}

// ---------------------------------------------------------------------------
// Battery history
// ---------------------------------------------------------------------------

fn render_history(fb: &mut CrowFb, s: &m::SystemState, ui: &Ui, pal: &Palette) {
    let _ = ui;
    section_header(
        fb,
        "TODAY - POWER AND CHARGE",
        &["KW IS THE RATE NOW - KWH IS THE TOTAL OVER TIME"],
        pal,
    );
    let card = Rect::new(12, 126, 776, 300);
    card_outline(fb, card, pal);

    // Plot area: x 64..776, y 150..378 (0..6 kW).
    let px0 = 64i32;
    let px1 = 776i32;
    let py_top = 150i32;
    let py_bot = 378i32;
    let y_of = |kw: f32| -> i32 {
        py_bot - ((kw.clamp(0.0, 6.0) / 6.0) * (py_bot - py_top) as f32) as i32
    };
    let x_of = |i: usize| -> i32 { px0 + (i as i32) * (px1 - px0) / 16 };

    // Recorded history only: the curves are synthesised from the
    // sample day in demo mode, and the gateway records no history yet
    // in live mode — so without a load curve the chart stays empty
    // (gridlines + axes only) instead of showing a fabricated day.
    let have_history = s.demo_mode || s.load_curve.is_some();
    let (solar, home, batt) = if have_history {
        demo::history_curves(s)
    } else {
        ([0.0; 17], [0.0; 17], [0.0; 17])
    };
    if have_history {
        // Solar: filled under-curve in colour themes, dashed in E-ink.
        // (Fill first, gridlines after, so the fill cannot paint over them.)
        let solar_pts: Vec<(i32, i32)> = (0..17).map(|i| (x_of(i), y_of(solar[i]))).collect();
        if pal.outline_w > 1 {
            fb.polyline_dashed(&solar_pts, pal.solar, 6);
        } else {
            // Simple scanline fill: fill between curve and bottom per x.
            for i in 0..16 {
                let (x0, y0) = solar_pts[i];
                let (x1, y1) = solar_pts[i + 1];
                let steps = (x1 - x0).max(1);
                for k in 0..=steps {
                    let x = x0 + k;
                    let y = y0 + (y1 - y0) * k / steps;
                    fb.vline(x, y, py_bot, pal.solar_tint);
                }
            }
            fb.polyline(&solar_pts, pal.solar, false);
        }
    }
    // Gridlines at 0/2/4/6 kW.
    for g in [0.0f32, 2.0, 4.0, 6.0] {
        let y = y_of(g);
        fb.hline(px0, px1, y, pal.line);
        fb.text(16, y - 7, &format!("{} KW", g as i32), 2, pal.muted);
    }
    // X labels.
    for (h, x) in [(6, 64), (10, 241), (14, 419), (18, 597)] {
        fb.text(x - 18, 386, &format!("{:02}:00", h), 2, pal.muted);
    }
    // Last label right-aligned to the plot edge (centring it would run
    // off the frame).
    fb.text_right(px1, 386, "22:00", 2, pal.muted);
    if have_history {
        // Home: solid blue.
        let home_pts: Vec<(i32, i32)> = (0..17).map(|i| (x_of(i), y_of(home[i]))).collect();
        fb.polyline(&home_pts, pal.home, false);
        // Battery: SoC plotted on the kW axis (soc/100 * 6). Thick in E-ink.
        let batt_pts: Vec<(i32, i32)> = (0..17)
            .map(|i| (x_of(i), y_of(batt[i] / 100.0 * 6.0)))
            .collect();
        fb.polyline(&batt_pts, pal.batt, pal.outline_w > 1);
    } else {
        fb.text_center(
            (px0 + px1) / 2,
            256,
            "NO HISTORY RECORDED YET",
            2,
            pal.muted,
        );
    }

    // Legend, one row under the card. Line styles are E-ink-only:
    // in colour themes every sample is a solid line in its node colour
    // (the mockup's "dashed in E-ink" note); in E-ink, solar is dashed
    // and battery is thick.
    let eink = pal.outline_w > 1;
    let ly = 440;
    let mut lx = 12;
    let entries: [(&str, u16, &str); 3] = [
        ("SOLAR", pal.solar, if eink { "dashed" } else { "solid" }),
        ("HOME", pal.home, "solid"),
        ("BATTERY", pal.batt, if eink { "thick" } else { "solid" }),
    ];
    for (name, c, style) in entries {
        // Line sample.
        let sy = ly + 7;
        match style {
            "dashed" => fb.hline_dashed(lx, lx + 20, sy, c, 4),
            "thick" => {
                fb.hline(lx, lx + 20, sy - 1, c);
                fb.hline(lx, lx + 20, sy, c);
                fb.hline(lx, lx + 20, sy + 1, c);
            }
            _ => fb.hline(lx, lx + 20, sy, c),
        }
        lx += 26;
        let val = match name {
            "SOLAR" => format!("{} {}", name, kwh(s.solar_today_kwh)),
            "HOME" => format!("{} {}", name, kwh(s.load_today_kwh)),
            _ => {
                if have_history {
                    format!("{} {:.0}% TO {:.0}%", name, batt[0], batt[16])
                } else {
                    format!("{} —% TO —%", name)
                }
            }
        };
        fb.text(lx, ly, &val, 2, pal.ink);
        lx += fb.text_width(&val, 2) + 24;
    }
}

// ---------------------------------------------------------------------------
// Generator
// ---------------------------------------------------------------------------

fn render_generator(fb: &mut CrowFb, s: &m::SystemState, ui: &Ui, pal: &Palette) {
    let lay = Layout::for_800x480();
    let _ = ui;
    section_header(
        fb,
        "GENERATOR",
        &[
            "START / STOP LIVES HERE, REACHED FROM THE MENU",
            "KEPT OFF THE HOME SCREEN",
        ],
        pal,
    );
    let cards = [
        Rect::new(12, 140, 376, 158),
        Rect::new(412, 140, 376, 158),
        Rect::new(12, 310, 376, 158),
        Rect::new(412, 310, 376, 158),
    ];
    let running = demo::gen_running(s.gen_kw);

    // Card 1: state.
    let r = cards[0];
    card_outline(fb, r, pal);
    fb.text(r.x + 12, r.y + 10, "STATE", 2, pal.muted);
    if running {
        fb.text(r.x + 12, r.y + 44, "RUNNING", 4, pal.ink);
        for (i, line) in wrap(fb, &format!("{} - CHARGING BATTERY", kw(s.gen_kw)), 352, 2)
            .iter()
            .enumerate()
        {
            fb.text(r.x + 12, r.y + 96 + i as i32 * 18, line, 2, pal.muted);
        }
    } else {
        fb.text(r.x + 12, r.y + 44, "OFF", 5, pal.ink);
        for (i, line) in wrap(fb, &format!("{} - STANDBY", kw(s.gen_kw)), 352, 2)
            .iter()
            .enumerate()
        {
            fb.text(r.x + 12, r.y + 96 + i as i32 * 18, line, 2, pal.muted);
        }
    }

    // Card 2: run time.
    let r = cards[1];
    card_outline(fb, r, pal);
    fb.text(r.x + 12, r.y + 10, "RUN TIME", 2, pal.muted);
    fb.text(
        r.x + 12,
        r.y + 44,
        &format!("{} H", s.gen_runtime_h),
        5,
        pal.ink,
    );
    // Two short lines (the wrapped "TOTAL RUN HOURS - LAST RUN 6 DAYS
    // AGO - LAST RUN 1 H 24 MIN" orphaned "MIN" on a third line).
    fb.text(
        r.x + 12,
        r.y + 96,
        &format!("LAST RUN {}", s.gen_last_run.to_uppercase()),
        2,
        pal.muted,
    );
    fb.text(
        r.x + 12,
        r.y + 114,
        &format!("DURATION {}", s.gen_last_run_h_text().to_uppercase()),
        2,
        pal.muted,
    );

    // Card 3: start / stop — the ONLY place this control exists.
    // LOCKED until a live Modbus link is verified (gen_locked).
    let r = cards[2];
    card_outline(fb, r, pal);
    fb.text(r.x + 12, r.y + 10, "START / STOP", 2, pal.muted);
    let btn = lay.gen_button;
    let locked = s.gen_locked;
    let btn_c = if locked { pal.muted } else { pal.accent };
    fb.rect_thick(btn.x, btn.y, btn.w, btn.h, btn_c, 2);
    let btn_label = if running { "GEN STOP" } else { "GEN START" };
    fb.text_center(btn.cx(), btn.y + 18, btn_label, 3, btn_c);
    if locked {
        fb.text(btn.x + btn.w + 12, btn.y + 12, "LOCKED", 2, pal.warn);
        fb.text(btn.x + btn.w + 12, btn.y + 32, "NO LIVE LINK", 2, pal.warn);
    }
    fb.text(
        r.x + 12,
        r.y + 116,
        "LARGE CONTROL, 56 PX TARGET -",
        2,
        pal.muted,
    );
    fb.text(r.x + 12, r.y + 134, "ON THIS SCREEN ONLY", 2, pal.muted);

    // Card 4: quick charge.
    let r = cards[3];
    card_outline(fb, r, pal);
    fb.text(r.x + 12, r.y + 10, "QUICK CHARGE", 2, pal.muted);
    fb.text(r.x + 12, r.y + 40, "1 H", 5, pal.ink);
    fb.text(r.x + 12, r.y + 90, "AVAILABLE WHEN RUNNING", 2, pal.muted);
    for (i, line) in wrap(
        fb,
        "DIVERTS GENERATOR OUTPUT TO THE BATTERY BANK FOR 1 HOUR.",
        352,
        2,
    )
    .iter()
    .enumerate()
    {
        fb.text(r.x + 12, r.y + 112 + i as i32 * 18, line, 2, pal.muted);
    }
}

// ---------------------------------------------------------------------------
// Inverter detail: every decoded register, labelled, paged.
// ---------------------------------------------------------------------------

fn render_inverter_detail(fb: &mut CrowFb, s: &m::SystemState, ui: &Ui, pal: &Palette) {
    let sel = BrandSelection::from_keys(Some(&s.inverter_brand), Some(&s.battery_brand));
    section_header(
        fb,
        &format!("INVERTER - {}", sel.inverter_model_short()),
        &["ALL READINGS - READ ONLY"],
        pal,
    );
    let rows = &s.detail_rows;
    if rows.is_empty() {
        fb.text(
            MARGIN,
            160,
            "NO DATA - INVERTER NOT ANSWERING",
            2,
            pal.muted,
        );
        return;
    }
    const PER_PAGE: usize = 10;
    let pages = rows.len().div_ceil(PER_PAGE).max(1);
    let page = (ui.detail_page as usize).min(pages - 1);
    let mut y = 132;
    for row in rows.iter().skip(page * PER_PAGE).take(PER_PAGE) {
        fb.text(MARGIN, y, &row.label.to_uppercase(), 2, pal.ink);
        let vw = fb.text_width(&row.value, 2);
        fb.text(W - MARGIN - vw, y, &row.value, 2, pal.ink);
        y += 24;
    }
    let lay = Layout::for_800x480();
    for (r, label) in [(lay.pager_prev, "PREV"), (lay.pager_next, "NEXT")] {
        fb.rect_thick(r.x, r.y, r.w, r.h, pal.line, pal.outline_w);
        fb.text_center(r.cx(), r.y + 26, label, 2, pal.ink);
    }
    fb.text_center(
        lay.pager_pill.cx(),
        lay.pager_pill.y + 26,
        &format!("{} / {}", page + 1, pages),
        2,
        pal.muted,
    );
    if let Some(code) = s.fault_code {
        if code != 0 {
            fb.text(MARGIN, 384, &format!("FAULT {code}"), 2, pal.gen);
        }
    }
}

// ---------------------------------------------------------------------------
// Hamburger drawer
// ---------------------------------------------------------------------------

fn render_drawer(fb: &mut CrowFb, s: &m::SystemState, ui: &Ui, pal: &Palette) {
    let lay = Layout::for_800x480();
    fb.fill_rect(0, 0, 296, H, pal.panel);
    fb.vline(295, 0, H - 1, pal.line);
    if pal.outline_w > 1 {
        fb.vline(294, 0, H - 1, pal.line);
        fb.vline(293, 0, H - 1, pal.line);
    }
    fb.text(16, 20, "MENU", 3, pal.ink);
    let close = lay.drawer_close;
    fb.rect_thick(close.x, close.y, close.w, close.h, pal.line, pal.outline_w);
    fb.text_center(close.cx(), close.y + 12, "X", 3, pal.ink);

    // Seventh row switches back to the AGC wireframe UI (P4 only —
    // the S3 drawer has six rows including NETWORK).
    let net_label = network::drawer_network_label(s);
    let items: [(&str, Option<CrowScreen>); 8] = [
        ("FLOW", Some(CrowScreen::Flow)),
        ("CHARGING", Some(CrowScreen::Charging)),
        ("BATTERY DETAIL", Some(CrowScreen::Battery)),
        ("BATTERY HISTORY", Some(CrowScreen::History)),
        ("GENERATOR", Some(CrowScreen::Generator)),
        ("INVERTER DETAIL", Some(CrowScreen::Inverter)),
        (net_label.as_str(), Some(CrowScreen::Network)),
        ("AGC UI", None),
    ];
    for (i, (label, sc)) in items.iter().enumerate() {
        let r = lay.drawer_items[i];
        fb.fill_rect(r.x, r.y, r.w, r.h, pal.soft);
        let c = match sc {
            Some(s) if ui.screen == *s => pal.accent,
            _ => pal.ink,
        };
        // Scale 2: "BATTERY HISTORY" at scale 3 (270 px) would run into
        // the ">" arrow in a 296 px drawer; scale 2 (180 px) clears it.
        fb.text(r.x + 12, r.y + 9, label, 2, c);
        fb.text(r.x + r.w - 30, r.y + 9, ">", 2, pal.muted);
    }

    fb.hline(16, 280, 340, pal.line);
    let sel = BrandSelection::from_keys(Some(&s.inverter_brand), Some(&s.battery_brand));
    for (r, kind, value) in [
        (
            lay.brand_inv_row,
            format!("INVERTER - {}", sel.inverter_support_tag()),
            sel.inverter_name_fit(26),
        ),
        (
            lay.brand_batt_row,
            format!("BATTERY - {}", sel.battery_support_tag()),
            sel.battery_name_fit(26),
        ),
    ] {
        fb.fill_rect(r.x, r.y, r.w, r.h, pal.soft);
        fb.text(r.x + 12, r.y + 3, &kind, 2, pal.muted);
        fb.text(r.x + 12, r.y + 20, &value.to_uppercase(), 2, pal.ink);
        fb.text(r.x + r.w - 30, r.y + 12, ">", 2, pal.muted);
    }

    // Light / Dark / E-ink buttons. P4 difference from S3: there is no
    // outside theme switch on this panel, so all three buttons stay
    // enabled in every theme, E-ink included.
    let light_btn = lay.theme_light_btn;
    let dark_btn = lay.theme_dark_btn;
    let eink_btn = lay.theme_eink_btn;
    let draw_theme_btn = |fb: &mut CrowFb, r: Rect, label: &str, pressed: bool| {
        if pressed {
            fb.fill_rect(r.x, r.y, r.w, r.h, pal.ink);
            fb.text_center(r.cx(), r.y + 14, label, 2, pal.bg);
        } else {
            fb.rect_thick(r.x, r.y, r.w, r.h, pal.line, 1);
            fb.text_center(r.cx(), r.y + 14, label, 2, pal.ink);
        }
    };
    draw_theme_btn(fb, light_btn, "LIGHT", ui.theme == Theme::Light);
    draw_theme_btn(fb, dark_btn, "DARK", ui.theme == Theme::Dark);
    draw_theme_btn(fb, eink_btn, "E-INK", ui.theme == Theme::EInk);
}

// ---------------------------------------------------------------------------
// Hit testing
// ---------------------------------------------------------------------------

pub fn hit_at(x: i32, y: i32, s: &m::SystemState, ui: &Ui, lay: &Layout) -> Option<Action> {
    // Drawer first (it covers the left 37% of the screen).
    if ui.drawer_open {
        if lay.drawer_close.contains(x, y) {
            return Some(Action::CloseDrawer);
        }
        let screens = [
            CrowScreen::Flow,
            CrowScreen::Charging,
            CrowScreen::Battery,
            CrowScreen::History,
            CrowScreen::Generator,
            CrowScreen::Inverter,
            CrowScreen::Network,
        ];
        for (i, r) in lay.drawer_items.iter().enumerate() {
            if r.contains(x, y) {
                // Seventh row leaves the clean-room UI for the AGC UI.
                return Some(if i < 7 {
                    Action::Goto(screens[i])
                } else {
                    Action::SwitchToAgc
                });
            }
        }
        if lay.brand_inv_row.contains(x, y) {
            return Some(Action::CycleInverter);
        }
        if lay.brand_batt_row.contains(x, y) {
            return Some(Action::CycleBattery);
        }
        // P4: theme buttons work in every theme (no outside switch).
        if lay.theme_light_btn.contains(x, y) {
            return Some(Action::ThemeLight);
        }
        if lay.theme_dark_btn.contains(x, y) {
            return Some(Action::ThemeDark);
        }
        if lay.theme_eink_btn.contains(x, y) {
            return Some(Action::ThemeEink);
        }
        // Tap outside the drawer closes it.
        if x >= 296 {
            return Some(Action::CloseDrawer);
        }
        return None;
    }

    // Keyboard overlay first (it covers the bottom while editing);
    // taps above it still reach the hamburger, and leaving the
    // screen cancels the editor in the main loop.
    if ui.screen == CrowScreen::Network {
        let g = NetGeom::crow_800x480();
        if let Some(a) = network::keyboard_hit(s, &ui.net, &g, x, y) {
            return Some(Action::Net(a));
        }
    }

    if lay.hamburger.contains(x, y) {
        return Some(Action::OpenDrawer);
    }

    // No bottom tab bar: navigation is hamburger-drawer only.

    // Screen-specific targets.
    match ui.screen {
        CrowScreen::Flow => {
            if lay.flow_gen.contains(x, y) {
                return Some(Action::Goto(CrowScreen::Generator));
            }
            if lay.flow_batt.contains(x, y) {
                return Some(Action::Goto(CrowScreen::Battery));
            }
            None
        }
        CrowScreen::Battery => {
            if lay.pager_prev.contains(x, y) {
                return Some(Action::BatteryPagePrev);
            }
            if lay.pager_next.contains(x, y) {
                return Some(Action::BatteryPageNext);
            }
            None
        }
        CrowScreen::Inverter => {
            if lay.pager_prev.contains(x, y) {
                return Some(Action::DetailPrev);
            }
            if lay.pager_next.contains(x, y) {
                return Some(Action::DetailNext);
            }
            None
        }
        CrowScreen::Network => {
            network::network_hit(s, &ui.net, &NetGeom::crow_800x480(), x, y).map(Action::Net)
        }
        CrowScreen::Generator => {
            if lay.gen_button.contains(x, y) {
                if s.gen_locked {
                    return Some(Action::GenLocked);
                }
                return Some(if demo::gen_running(s.gen_kw) {
                    Action::GenStop
                } else {
                    Action::GenStart
                });
            }
            None
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> m::SystemState {
        let mut s = m::sample_state();
        demo::tick_demo(&mut s, 120.0);
        s
    }

    /// Both physical panel sizes the AGC build supports.
    const SIZES: [(i32, i32); 2] = [(800, 480), (1280, 800)];

    fn render_all_themes(screen: CrowScreen, w: i32, h: i32) -> Vec<Fb> {
        let s = state();
        let mut out = Vec::new();
        for theme in [Theme::Light, Theme::Dark, Theme::EInk] {
            let ui = Ui {
                screen,
                theme,
                ..Default::default()
            };
            let mut fb = Fb::new_sized(w as usize, h as usize);
            render(&mut fb, &s, &ui);
            assert!(
                !fb.clipped,
                "screen {:?} theme {:?} size {}x{} clipped",
                screen, theme, w, h
            );
            out.push(fb);
        }
        out
    }

    #[test]
    fn every_screen_renders_without_clipping_in_every_theme() {
        for (w, h) in SIZES {
            for sc in CrowScreen::ALL {
                render_all_themes(sc, w, h);
            }
        }
    }

    #[test]
    fn drawer_and_battery_page_two_render_without_clipping() {
        let s = state();
        for (w, h) in SIZES {
            for theme in [Theme::Light, Theme::Dark, Theme::EInk] {
                let mut fb = Fb::new_sized(w as usize, h as usize);
                let ui = Ui {
                    screen: CrowScreen::Flow,
                    theme,
                    drawer_open: true,
                    ..Default::default()
                };
                render(&mut fb, &s, &ui);
                assert!(!fb.clipped, "drawer theme {:?} {}x{} clipped", theme, w, h);
                let mut fb = Fb::new_sized(w as usize, h as usize);
                let ui = Ui {
                    screen: CrowScreen::Battery,
                    theme,
                    battery_page: 1,
                    ..Default::default()
                };
                render(&mut fb, &s, &ui);
                assert!(
                    !fb.clipped,
                    "battery page 2 theme {:?} {}x{} clipped",
                    theme, w, h
                );
            }
        }
    }

    #[test]
    fn running_generator_renders_without_clipping() {
        let mut s = state();
        s.gen_kw = Some(1.8);
        s.gen_v = Some(121.0);
        s.gen_locked = false;
        for (w, h) in SIZES {
            for theme in [Theme::Light, Theme::Dark, Theme::EInk] {
                let mut fb = Fb::new_sized(w as usize, h as usize);
                let ui = Ui {
                    screen: CrowScreen::Generator,
                    theme,
                    ..Default::default()
                };
                render(&mut fb, &s, &ui);
                assert!(
                    !fb.clipped,
                    "generator running theme {:?} {}x{} clipped",
                    theme, w, h
                );
                let mut fb = Fb::new_sized(w as usize, h as usize);
                let ui = Ui {
                    screen: CrowScreen::Flow,
                    theme,
                    ..Default::default()
                };
                render(&mut fb, &s, &ui);
                assert!(
                    !fb.clipped,
                    "flow gen-running theme {:?} {}x{} clipped",
                    theme, w, h
                );
            }
        }
    }

    #[test]
    fn live_fixture_states_render_without_clipping() {
        // Firmware live mode: a documented-brand install (values flow)
        // and the reference RUiXU install (probes answer, nothing
        // decodes — every reading "—"), plus both gone stale. Every
        // screen in every theme must render without clipping.
        let live = open_solar_esp32_common::gateway::fixture_live_state(
            "sigenergy",
            "sok",
            247,
            2,
            120_000,
        );
        let mut ruixu =
            open_solar_esp32_common::gateway::fixture_live_state("ruixu", "ruixu", 1, 2, 120_000);
        ruixu.now_ms = 120_000 + m::STALE_AFTER_MS + 1;
        assert!(ruixu.any_stale(), "aged reference fixture must be stale");
        for s in [&live, &ruixu] {
            for (w, h) in SIZES {
                for sc in CrowScreen::ALL {
                    for theme in [Theme::Light, Theme::Dark, Theme::EInk] {
                        let mut fb = Fb::new_sized(w as usize, h as usize);
                        let ui = Ui {
                            screen: sc,
                            theme,
                            ..Default::default()
                        };
                        render(&mut fb, s, &ui);
                        assert!(
                            !fb.clipped,
                            "live {:?} theme {:?} {}x{} clipped",
                            sc, theme, w, h
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn no_bottom_tab_bar_at_either_size() {
        // Kiel (Dec 11/12): bottom bar is mobile-web-only. Both the
        // 800x480 backport and the native 1280x800 layout navigate by
        // hamburger drawer only and use the reclaimed height.
        let s = state();
        let lay = Layout::for_800x480();
        assert_eq!(lay.flow_batt.y + lay.flow_batt.h, CONTENT_BOTTOM);
        for sc in [CrowScreen::History, CrowScreen::Charging] {
            let ui = Ui {
                screen: sc,
                ..Default::default()
            };
            for x in [100, 300, 500, 700] {
                assert_eq!(hit_at(x, 452, &s, &ui, &lay), None, "{sc:?} x={x}");
            }
        }
        let ui = Ui {
            drawer_open: true,
            ..Default::default()
        };
        for (i, sc) in CrowScreen::ALL.iter().enumerate() {
            let r = lay.drawer_items[i];
            assert!(r.h >= 33, "drawer row {i} too short: {}", r.h);
            assert_eq!(
                hit_at(r.cx(), r.cy(), &s, &ui, &lay),
                Some(Action::Goto(*sc)),
                "drawer row {i}"
            );
        }
        for (w, h) in SIZES {
            for sc in [CrowScreen::History, CrowScreen::Generator] {
                let ui = Ui {
                    screen: sc,
                    theme: Theme::EInk,
                    ..Default::default()
                };
                let mut fb = Fb::new_sized(w as usize, h as usize);
                render(&mut fb, &s, &ui);
                assert!(!fb.clipped);
                let bg = Theme::EInk.palette().bg;
                let (y0, y1) = if w == 1280 { (700, 786) } else { (424, 468) };
                let mut ink = false;
                for y in y0..y1 {
                    for x in 0..w as usize {
                        if fb.buf[y as usize * w as usize + x] != bg {
                            ink = true;
                        }
                    }
                }
                assert!(ink, "{sc:?} {w}x{h} should use reclaimed height");
            }
        }
    }

    #[test]
    fn hit_testing_covers_the_main_paths() {
        let s = state();
        let lay = Layout::for_800x480();
        let ui = Ui::default();
        assert_eq!(hit_at(34, 28, &s, &ui, &lay), Some(Action::OpenDrawer));
        // No bottom tabs: taps at the old tab bar on Flow land on the
        // cards that now fill that space.
        assert_eq!(
            hit_at(100, 452, &s, &ui, &lay),
            Some(Action::Goto(CrowScreen::Generator))
        );
        assert_eq!(
            hit_at(500, 452, &s, &ui, &lay),
            Some(Action::Goto(CrowScreen::Battery))
        );
        assert_eq!(
            hit_at(100, 320, &s, &ui, &lay),
            Some(Action::Goto(CrowScreen::Generator))
        );
        assert_eq!(
            hit_at(400, 320, &s, &ui, &lay),
            Some(Action::Goto(CrowScreen::Battery))
        );
        // Generator button is locked in the sample state.
        let ui_gen = Ui {
            screen: CrowScreen::Generator,
            ..Default::default()
        };
        assert_eq!(hit_at(100, 382, &s, &ui_gen, &lay), Some(Action::GenLocked));
        // Pager buttons.
        let ui_batt = Ui {
            screen: CrowScreen::Battery,
            ..Default::default()
        };
        assert_eq!(
            hit_at(491, 420, &s, &ui_batt, &lay),
            Some(Action::BatteryPageNext)
        );
        assert_eq!(
            hit_at(309, 420, &s, &ui_batt, &lay),
            Some(Action::BatteryPagePrev)
        );
        // Whole pill rect is the target, corners included; the PAGE
        // pill between them and the gaps hit nothing.
        assert_eq!((lay.pager_prev.w, lay.pager_prev.h), (150, 72));
        assert_eq!((lay.pager_next.w, lay.pager_next.h), (150, 72));
        assert_eq!(
            hit_at(175, 389, &s, &ui_batt, &lay),
            Some(Action::BatteryPagePrev)
        );
        assert_eq!(
            hit_at(625, 451, &s, &ui_batt, &lay),
            Some(Action::BatteryPageNext)
        );
        assert_eq!(hit_at(400, 420, &s, &ui_batt, &lay), None);
        assert_eq!(hit_at(326, 420, &s, &ui_batt, &lay), None);
        // Drawer: item -> Goto, outside tap -> CloseDrawer, sixth row
        // leaves the clean-room UI, theme buttons work in every theme
        // on P4 (no outside switch), E-ink included.
        let ui_drawer = Ui {
            drawer_open: true,
            ..Default::default()
        };
        assert_eq!(
            hit_at(100, 72, &s, &ui_drawer, &lay),
            Some(Action::Goto(CrowScreen::Flow))
        );
        assert_eq!(
            hit_at(100, 112, &s, &ui_drawer, &lay),
            Some(Action::Goto(CrowScreen::Charging))
        );
        assert_eq!(
            hit_at(100, 312, &s, &ui_drawer, &lay),
            Some(Action::SwitchToAgc)
        );
        assert_eq!(
            hit_at(500, 200, &s, &ui_drawer, &lay),
            Some(Action::CloseDrawer)
        );
        assert_eq!(
            hit_at(80, 449, &s, &ui_drawer, &lay),
            Some(Action::ThemeLight)
        );
        assert_eq!(
            hit_at(252, 449, &s, &ui_drawer, &lay),
            Some(Action::ThemeEink)
        );
        let ui_eink = Ui {
            drawer_open: true,
            theme: Theme::EInk,
            ..Default::default()
        };
        assert_eq!(
            hit_at(80, 449, &s, &ui_eink, &lay),
            Some(Action::ThemeLight)
        );
        // Brand rows cycle the installed brands.
        assert_eq!(
            hit_at(100, 357, &s, &ui_drawer, &lay),
            Some(Action::CycleInverter)
        );
        assert_eq!(
            hit_at(100, 401, &s, &ui_drawer, &lay),
            Some(Action::CycleBattery)
        );
        // Physical hit-testing at 1280x800 uses the native hi-res
        // layout: (200, 458) is the AGC UI drawer row there (drawer
        // rows stretch to fill the height), and the brand rows cycle
        // brands there too.
        assert_eq!(
            hit_at_physical(200, 458, &s, &ui_drawer, 1280, 800),
            Some(Action::SwitchToAgc)
        );
        assert_eq!(
            hit_at_physical(200, 577, &s, &ui_drawer, 1280, 800),
            Some(Action::CycleInverter)
        );
    }

    #[test]
    fn wrap_never_exceeds_max_width() {
        let mut fb0 = Fb::new_sized(800, 480);
        let cfb = CrowFb::new(&mut fb0, CrowScale::for_size(800, 480));
        let lines = wrap(
            &cfb,
            "SOLAR SURPLUS CHARGES THE BANK; THE GENERATOR ONLY ADDS CHARGE WHILE IT IS RUNNING.",
            352,
            2,
        );
        for line in &lines {
            assert!(
                AtlasFont.text_width(line, 2) as i32 <= 352,
                "line too wide: {}",
                line
            );
        }
        assert!(lines.len() >= 2);
    }
}
