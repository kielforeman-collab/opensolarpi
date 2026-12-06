//! Layout renderer: draws a parsed LCARdS Studio v2 layout document
//! in egui, following the Studio's own renderer
//! (`LcarsWidgetRenderer.tsx` + `powerFlow.ts` + `typography.ts` +
//! `alertBand.ts`) — same geometry, same colours, same live-data
//! rules. Anything the Studio does that this renderer deliberately
//! does not is listed in `DrawOutcome::notes` (and in the module docs
//! below), never silently dropped.
//!
//! Render rules carried over from the schema:
//! - A stale (> 5 s) or errored binding shows `—`, never a frozen
//!   number. A missing binding path shows `—` too.
//! - A percent-bound battery node resolves into its SoC secondary
//!   value; a power-flow node keeps the raw watts for its own
//!   formatter (`formatPower`) and the scaled display numeric.
//! - `demo`-source bindings have no live snapshot on the Pi, so they
//!   show the widget's static (demo) value; `home-assistant` bindings
//!   have no snapshot at all here and show `—`.
//! - The four headline values baked into the title-bar labels are the
//!   Studio's demo numbers — the bar carries no binding, so the
//!   renderer draws the label as authored. (A Studio-side fix —
//!   binding the title bar, or dropping the numbers from the label —
//!   is the honest follow-up; see the crate README.)
//! - Buttons / toggles / sliders in the layouts carry no config-path
//!   binding (the settings layouts themselves say DESIGN ONLY /
//!   STATIC), so they render at their authored values and do not
//!   write anything. The nav button-groups DO navigate (that is
//!   navigation, not a write), and the settings section lists open
//!   their subpage. Wiring layout controls to real API calls is a
//!   separate, safety-gated milestone.
//! - The alert symbol follows the app's live alert mode (fault → red,
//!   grid down → yellow, else the layout's condition), so a fault
//!   never shows a green band.
//! - Typography has no hard minimum: widget sizes render as authored,
//!   shrinking to fit only where the Studio does (hero values,
//!   bar labels).

use crate::layout::{
    self, AlertBandStyle, AlertCondition, AlertDisplay, Binding, BindingFormat,
    BindingSource, BindingStatus, ColorToken, Face, GridGeom, ItemStatus,
    LayoutDoc, PowerFlowNode, PowerFlowNodeKind, PowerFlowNodeState,
    ThemePalette, Widget, WidgetType,
};
use crate::lcars::{self, AlertMode};
use egui::{Align2, Color32, FontFamily, FontId, Painter, Pos2, Rect, Vec2};
use serde_json::Value;
use std::collections::HashMap;

// Studio panel colours (not theme tokens — fixed in the renderer).
const PANEL_BG: Color32 = Color32::from_rgb(0x05, 0x05, 0x07);
const PANEL_BG2: Color32 = Color32::from_rgb(0x06, 0x06, 0x08);
const TRACK_BG: Color32 = Color32::from_rgb(0x13, 0x15, 0x1B);
const GAUGE_TRACK: Color32 = Color32::from_rgb(0x1A, 0x1D, 0x24);
const SUBLABEL_GRAY: Color32 = Color32::from_rgb(0xA3, 0xA3, 0xA3);
const ROW_LABEL: Color32 = Color32::from_rgb(0xE5, 0xE5, 0xE5);
const DIM_GRAY: Color32 = Color32::from_rgb(0x88, 0x88, 0x88);

/// What a frame of layout rendering produced.
pub struct DrawOutcome {
    pub nav: LayoutNav,
    /// Honest gaps: unsupported widget types, fallbacks taken, etc.
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayoutNav {
    None,
    View(crate::View),
    SettingsSubpage(String),
    SettingsMenu,
}

/// Everything the renderer needs from the app each frame.
pub struct RenderData<'a> {
    /// Live `/api/v1/metrics` snapshot, if one has arrived.
    pub snapshot: Option<&'a Value>,
    /// True when the snapshot is at most 5 s old (schema §5.1).
    pub fresh: bool,
    /// Rolling live history per line-chart series, keyed
    /// `"<widget-id>:<series-id>"` (seeded from demo values, appended
    /// once per poll by the app; the renderer only reads it).
    pub chart_rolling: &'a HashMap<String, Vec<f64>>,
    pub alert_mode: AlertMode,
    /// egui time in seconds (animation clock).
    pub time: f32,
    /// Local clock string for strip clocks ("10:24:31").
    pub clock: String,
}

/// All six screens + 14 settings subpages, as loaded at startup.
/// A file that fails validation is listed in `errors` and its screen
/// falls back to the app's hand-coded view.
pub struct LayoutScreens {
    pub docs: HashMap<String, LayoutDoc>,
    pub errors: Vec<String>,
    /// Where the docs came from: "embedded" or a disk folder path.
    pub source: String,
}

pub fn load_all_screens() -> LayoutScreens {
    let mut docs = HashMap::new();
    let mut errors = Vec::new();
    let mut from_disk = false;
    for (stem, _) in layout::SCREENS.iter().chain(layout::SETTING_SUBPAGES.iter()) {
        match layout::load_screen(stem) {
            Ok(doc) => {
                docs.insert(stem.to_string(), doc);
            }
            Err(e) => errors.push(format!("{stem}: {e}")),
        }
    }
    if layout::layout_dirs().iter().any(|d| d.is_dir()) {
        from_disk = true;
    }
    LayoutScreens {
        docs,
        errors,
        source: if from_disk {
            "layouts/ folder (disk override)"
        } else {
            "embedded"
        }
        .to_string(),
    }
}

impl LayoutScreens {
    pub fn get(&self, stem: &str) -> Option<&LayoutDoc> {
        self.docs.get(stem)
    }
}

/// Screen file stem for an app view.
pub fn stem_for_view(view: crate::View) -> &'static str {
    match view {
        crate::View::WarpCore => "opensolarpi-power-flow",
        crate::View::Energy => "opensolarpi-energy",
        crate::View::Devices => "opensolarpi-devices",
        crate::View::Controls => "opensolarpi-controls",
        crate::View::Alerts => "opensolarpi-alerts",
        crate::View::Settings => "opensolarpi-settings",
    }
}

fn view_for_label(label: &str) -> Option<crate::View> {
    match label {
        "POWER FLOW" => Some(crate::View::WarpCore),
        "ENERGY" => Some(crate::View::Energy),
        "DEVICES" => Some(crate::View::Devices),
        "CONTROLS" => Some(crate::View::Controls),
        "ALERTS" => Some(crate::View::Alerts),
        "SETTINGS" => Some(crate::View::Settings),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Typography (Studio defaults — typography.ts DEFAULT_ROLE_SIZES)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Typo {
    value: f32,
    label: f32,
    sublabel: f32,
}

fn typo(w: &Widget) -> Typo {
    let (dv, dl, ds) = match w.widget_type {
        WidgetType::Elbow => (14.0, 14.0, 10.0),
        WidgetType::Bar => (24.0, 24.0, 11.0),
        WidgetType::TextBar => (30.0, 30.0, 12.0),
        WidgetType::BarPanel | WidgetType::Cap => (14.0, 14.0, 12.0),
        WidgetType::Button => (16.0, 16.0, 11.0),
        WidgetType::FlatsideButton => (16.0, 16.0, 10.0),
        WidgetType::ButtonGroup => (14.0, 14.0, 10.0),
        WidgetType::Keypad => (12.0, 12.0, 10.0),
        WidgetType::Slider | WidgetType::Toggle | WidgetType::Accordion => {
            (14.0, 14.0, 12.0)
        }
        WidgetType::Readout => (30.0, 12.0, 10.0),
        WidgetType::BarGraph => (11.0, 12.0, 9.0),
        WidgetType::Gauge => (22.0, 12.0, 8.0),
        WidgetType::Cascade => (11.0, 11.0, 10.0),
        WidgetType::StatusList => (11.0, 12.0, 11.0),
        WidgetType::PowerFlow | WidgetType::PowerNode | WidgetType::FlowLine => {
            (30.0, 16.0, 14.0)
        }
        WidgetType::Dpad | WidgetType::AlertSymbol => (14.0, 16.0, 14.0),
        WidgetType::Group => (14.0, 14.0, 11.0),
        WidgetType::HeroReadout => (64.0, 16.0, 14.0),
        WidgetType::StatusStrip => (16.0, 16.0, 14.0),
        WidgetType::LineChart => (16.0, 16.0, 14.0),
        // Not in the Studio's default table; same as a plain label.
        _ => (14.0, 14.0, 12.0),
    };
    Typo {
        value: w.font_size.map(|v| v as f32).unwrap_or(dv),
        label: w.label_size.map(|v| v as f32).unwrap_or(dl),
        sublabel: w.sublabel_size.map(|v| v as f32).unwrap_or(ds),
    }
}

// ---------------------------------------------------------------------------
// Small drawing helpers
// ---------------------------------------------------------------------------

fn antonio(size: f32) -> FontId {
    FontId::new(size.max(6.0), FontFamily::Name(lcars::FONT_ANTONIO.into()))
}

fn antonio_bold(size: f32) -> FontId {
    FontId::new(size.max(6.0), FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into()))
}

fn mono(size: f32) -> FontId {
    FontId::monospace(size.max(6.0))
}

fn text(p: &Painter, pos: Pos2, align: Align2, s: &str, size: f32, color: Color32) {
    p.text(pos, align, s, antonio(size), color);
}

fn text_bold(p: &Painter, pos: Pos2, align: Align2, s: &str, size: f32, color: Color32) {
    p.text(pos, align, s, antonio_bold(size), color);
}

fn text_mono(p: &Painter, pos: Pos2, align: Align2, s: &str, size: f32, color: Color32) {
    p.text(pos, align, s, mono(size), color);
}

/// Truncate with an ellipsis to fit `max_w` px at `size` px.
/// Char width for bold Antonio is ~0.62 em/char (measured against the
/// embedded font; the old 0.55 estimate let long labels overflow).
const CHAR_W: f32 = 0.62;

fn truncate(s: &str, max_w: f32, size: f32) -> String {
    let char_w = size * CHAR_W;
    // 1 px slack: the char-width estimate is approximate, and a
    // sub-pixel overshoot must not cost a whole character ("GEN
    // STANDB…" for a label that fits to within 0.1 px).
    if char_w <= 0.0 || s.chars().count() as f32 * char_w <= max_w + 1.0 {
        return s.to_string();
    }
    let budget = ((max_w / char_w) as usize).saturating_sub(1);
    format!("{}…", s.chars().take(budget).collect::<String>())
}

/// Shrink a font size so `s` fits `max_w` px (hero values, bar labels),
/// never below `min` px.
fn fit_size(s: &str, size: f32, max_w: f32, min: f32) -> f32 {
    let approx = s.chars().count() as f32 * size * CHAR_W;
    if approx <= max_w || approx <= 0.0 {
        size
    } else {
        (size * max_w / approx).max(min)
    }
}

fn alpha(c: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a.clamp(0.0, 1.0) * 255.0) as u8)
}

/// Rounded-rect outline as a point path, independent radius per corner
/// (nw/ne/se/sw, live px). Same sampling approach as warp.rs.
fn rr_path(rect: Rect, nw: f32, ne: f32, se: f32, sw: f32) -> Vec<Pos2> {
    use std::f32::consts::PI;
    let mut pts = Vec::new();
    let arc = |pts: &mut Vec<Pos2>, cx: f32, cy: f32, r: f32, a0: f32, a1: f32| {
        if r <= 0.0 {
            // Square corner: emit the corner point itself. Without
            // this, an all-square rect produces zero points and
            // `path_fill` draws nothing (nav buttons and bar fills
            // were invisible because of it).
            pts.push(Pos2::new(cx, cy));
            return;
        }
        let span = (a1 - a0).abs();
        let n = ((r * span / 3.0).ceil() as usize).clamp(4, 64);
        for i in 0..=n {
            let a = a0 + (a1 - a0) * (i as f32 / n as f32);
            pts.push(Pos2::new(cx + r * a.cos(), cy + r * a.sin()));
        }
    };
    arc(&mut pts, rect.min.x + nw, rect.min.y + nw, nw, PI, 3.0 * PI / 2.0);
    arc(&mut pts, rect.max.x - ne, rect.min.y + ne, ne, -PI / 2.0, 0.0);
    arc(&mut pts, rect.max.x - se, rect.max.y - se, se, 0.0, PI / 2.0);
    arc(&mut pts, rect.min.x + sw, rect.max.y - sw, sw, PI / 2.0, PI);
    pts
}

fn path_fill(p: &Painter, pts: Vec<Pos2>, color: Color32) {
    if pts.len() < 3 {
        return;
    }
    p.add(egui::Shape::Path(egui::epaint::PathShape {
        points: pts,
        closed: true,
        fill: color,
        stroke: egui::Stroke::NONE.into(),
    }));
}

fn rect_fill_r(p: &Painter, rect: Rect, radius: f32, color: Color32) {
    if radius <= 0.0 {
        p.rect_filled(rect, 0.0, color);
    } else {
        path_fill(p, rr_path(rect, radius, radius, radius, radius), color);
    }
}

/// A panel header strip: rounded top corners, square bottom (drawn as
/// a rounded rect with its lower half squared off).
fn header_strip(p: &Painter, rect: Rect, radius: f32, color: Color32) {
    path_fill(p, rr_path(rect, radius, radius, radius, radius), color);
    let mid = rect.center().y;
    p.rect_filled(
        Rect::from_min_max(Pos2::new(rect.min.x, mid), rect.max),
        0.0,
        color,
    );
}

/// The Studio's panel: #050507 fill, 2 px border, 14 px radius,
/// header strip in `primary` with the label in text-on-block.
fn panel(
    p: &Painter,
    rect: Rect,
    pal: &ThemePalette,
    primary: Color32,
    label: &str,
    label_size: f32,
    s: f32,
) -> Rect {
    let r = 14.0 * s;
    path_fill(p, rr_path(rect, r, r, r, r), PANEL_BG);
    p.rect_stroke(rect, r, egui::Stroke::new((2.0 * s).max(1.0), primary), egui::StrokeKind::Middle);
    let header_h = (label_size * 1.6 + 4.0 * s).max(18.0 * s);
    let header = Rect::from_min_size(rect.min, Vec2::new(rect.width(), header_h));
    header_strip(p, header, r, primary);
    text_bold(
        p,
        Pos2::new(rect.min.x + 12.0 * s, header.center().y),
        Align2::LEFT_CENTER,
        &truncate(label, rect.width() - 20.0 * s, label_size),
        label_size,
        pal.text_on_block,
    );
    Rect::from_min_max(
        Pos2::new(rect.min.x, header.max.y),
        Pos2::new(rect.max.x, rect.max.y),
    )
}

/// Threshold status colour (Studio `statusValueColor`): alert → alert
/// token, caution → highlight token, nominal → the fallback.
fn status_color(pal: &ThemePalette, fallback: Color32, st: BindingStatus) -> Color32 {
    match st {
        BindingStatus::Alert => pal.alert,
        BindingStatus::Warn => pal.highlight,
        BindingStatus::Nominal => fallback,
    }
}

fn item_status_color(pal: &ThemePalette, fallback: Color32, st: ItemStatus) -> Color32 {
    match st {
        ItemStatus::Alert => pal.alert,
        ItemStatus::Caution => pal.highlight,
        ItemStatus::Nominal => fallback,
    }
}

// ---------------------------------------------------------------------------
// Live values
// ---------------------------------------------------------------------------

/// A resolved live value for one widget/row, following the schema's
/// §5.1 rules. `unavailable` means: render `—`.
struct Live {
    text: Option<String>,
    numeric: Option<f64>,
    raw_numeric: Option<f64>,
    status: BindingStatus,
    unavailable: bool,
}

fn live_value(
    binding: Option<&Binding>,
    snapshot: Option<&Value>,
    fresh: bool,
) -> Live {
    let none = Live {
        text: None,
        numeric: None,
        raw_numeric: None,
        status: BindingStatus::Nominal,
        unavailable: false,
    };
    let Some(b) = binding else {
        return none;
    };
    match b.source {
        BindingSource::Demo => none, // static value is the demo value
        BindingSource::HomeAssistant => Live {
            unavailable: true,
            ..none
        },
        BindingSource::Opensolarpi => {
            if !fresh {
                return Live {
                    unavailable: true,
                    ..none
                };
            }
            match snapshot.and_then(|s| layout::resolve_binding(s, b)) {
                Some(r) => Live {
                    text: Some(r.text),
                    numeric: r.display_numeric,
                    raw_numeric: r.raw_numeric,
                    status: r.status,
                    unavailable: false,
                },
                None => Live {
                    unavailable: true,
                    ..none
                },
            }
        }
    }
}

/// A static value formatted the binding's way but WITHOUT its unit —
/// for widgets that draw the unit in its own span.
fn static_number(value: f64, binding: Option<&Binding>) -> String {
    let (decimals, scale) = match binding {
        Some(b) => (b.decimals.unwrap_or(2) as usize, b.scale.unwrap_or(1.0)),
        // No binding: the Studio shows the raw value (`String(value)`)
        // — "0", not "0.00".
        None => return format_js_number(value),
    };
    format!("{:.*}", decimals, value * scale)
}

/// Format like JS `String(n)`: integers without decimals, otherwise the
/// shortest round-trip form ("0", "28.4").
fn format_js_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{}", value as i64)
    } else {
        format!("{}", value)
    }
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

/// Draw one layout document into the available rect, in its own design
/// space scaled to fit (like the warp view's 1024×600 mapping).
/// Returns navigation actions and honest render notes.
pub fn draw_layout(ui: &mut egui::Ui, doc: &LayoutDoc, data: &RenderData) -> DrawOutcome {
    let avail = ui.available_rect_before_wrap();
    let geom = GridGeom::for_doc(doc);
    let pal = layout::theme_palette(&doc.config);
    let s = (avail.width() / geom.design_w)
        .min(avail.height() / geom.design_h)
        .clamp(0.4, 4.0);
    let w = geom.design_w * s;
    let h = geom.design_h * s;
    let origin = Pos2::new(
        avail.min.x + (avail.width() - w) / 2.0,
        avail.min.y + (avail.height() - h) / 2.0,
    );
    let p = ui.painter().clone();
    p.rect_filled(avail, 0.0, pal.background);
    // Claim the whole rect so the panel gets pointer input for clicks.
    ui.allocate_rect(avail, egui::Sense::click());

    let map = |r: Rect| {
        Rect::from_min_size(
            Pos2::new(origin.x + r.min.x * s, origin.y + r.min.y * s),
            Vec2::new(r.width() * s, r.height() * s),
        )
    };
    let mut outcome = DrawOutcome {
        nav: LayoutNav::None,
        notes: Vec::new(),
    };
    let ctx = Ctx {
        pal,
        s,
        data,
        geom,
        map: &map,
    };
    // Paint order = array order (z-order); flow-lines render last as
    // an overlay spanning their endpoints.
    for w in doc.visible_widgets() {
        if w.widget_type == WidgetType::FlowLine {
            continue;
        }
        draw_widget(ui, &p, &ctx, doc, w, &mut outcome);
    }
    for w in doc.visible_widgets() {
        if w.widget_type == WidgetType::FlowLine {
            draw_flow_line(&p, &ctx, doc, w);
        }
    }
    outcome
}

struct Ctx<'a> {
    pal: ThemePalette,
    s: f32,
    data: &'a RenderData<'a>,
    geom: GridGeom,
    map: &'a dyn Fn(Rect) -> Rect,
}

impl<'a> Ctx<'a> {
    fn rect(&self, w: &Widget) -> Rect {
        (self.map)(self.geom.widget_rect(w))
    }
    fn token(&self, t: ColorToken) -> Color32 {
        self.pal.token(t)
    }
    fn live(&self, b: Option<&Binding>) -> Live {
        live_value(b, self.data.snapshot, self.data.fresh)
    }
}

fn draw_widget(
    ui: &mut egui::Ui,
    p: &Painter,
    ctx: &Ctx,
    doc: &LayoutDoc,
    w: &Widget,
    outcome: &mut DrawOutcome,
) {
    let rect = ctx.rect(w);
    if rect.width() <= 1.0 || rect.height() <= 1.0 {
        return;
    }
    // Opacity escape hatch (0.05–1).
    let _ = w.opacity;
    match w.widget_type {
        WidgetType::Elbow => draw_elbow(p, ctx, w, rect),
        WidgetType::Bar => draw_bar(p, ctx, w, rect),
        WidgetType::TextBar => draw_text_bar(p, ctx, w, rect),
        WidgetType::BarPanel => draw_bar_panel(p, ctx, w, rect),
        WidgetType::Cap => draw_cap(p, ctx, w, rect),
        WidgetType::Button => draw_button(p, ctx, w, rect),
        WidgetType::FlatsideButton => draw_flatside_button(p, ctx, w, rect),
        WidgetType::ButtonGroup => draw_button_group(ui, p, ctx, w, rect, outcome),
        WidgetType::Slider => draw_slider(p, ctx, w, rect),
        WidgetType::Toggle => draw_toggle(p, ctx, w, rect),
        WidgetType::Readout => draw_readout(p, ctx, w, rect, false),
        WidgetType::HeroReadout => draw_readout(p, ctx, w, rect, true),
        WidgetType::BarGraph => draw_bar_graph(p, ctx, w, rect),
        WidgetType::Gauge => draw_gauge(p, ctx, w, rect),
        WidgetType::StatusList => draw_status_list(ui, p, ctx, w, rect, outcome),
        WidgetType::StatusStrip => draw_status_strip(p, ctx, w, rect),
        WidgetType::LineChart => draw_line_chart(p, ctx, w, rect),
        WidgetType::PowerFlow => draw_power_flow(p, ctx, w, rect),
        WidgetType::PowerNode => draw_power_node_widget(p, ctx, w, rect),
        WidgetType::AlertSymbol => draw_alert_symbol(p, ctx, w, rect),
        WidgetType::Group => draw_group(p, ctx, w, rect, doc),
        WidgetType::Heading | WidgetType::Blockquote => draw_text_block(p, ctx, w, rect),
        WidgetType::Clock => draw_clock(p, ctx, w, rect),
        WidgetType::BulletList => draw_bullet_list(p, ctx, w, rect),
        // Not used by any shipped layout; visible placeholder so the
        // widget is never silently missing (see module docs).
        other => {
            outcome.notes.push(format!(
                "widget '{}' ({}): type {:?} has no native renderer yet — placeholder shown",
                w.id, w.label, other
            ));
            draw_placeholder(p, ctx, w, rect);
        }
    }
}

fn draw_placeholder(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let primary = ctx.token(w.color);
    path_fill(p, rr_path(rect, 10.0 * ctx.s, 10.0 * ctx.s, 10.0 * ctx.s, 10.0 * ctx.s), PANEL_BG);
    p.rect_stroke(rect, 10.0 * ctx.s, egui::Stroke::new(2.0 * ctx.s, primary), egui::StrokeKind::Middle);
    text_bold(
        p,
        Pos2::new(rect.min.x + 12.0 * ctx.s, rect.center().y),
        Align2::LEFT_CENTER,
        &format!("{} — {:?}", w.label, w.widget_type),
        14.0 * ctx.s,
        ctx.pal.text_on_dark,
    );
}

// ---------------------------------------------------------------------------
// Structure: elbow, bar, text-bar, bar-panel, cap
// ---------------------------------------------------------------------------

/// True two-arc elbow path (Studio `buildElbowPaths`): outer arc +
/// inner arc, bar along the top/bottom, pillar along the left/right.
/// Built in top-left local coords, then mirrored for the other
/// corners. `bar_h` / `pillar_w` are design px; `outer`/`inner` are
/// curve radii (unset = half the pillar / half the outer).
fn elbow_points(
    rect: Rect,
    corner: layout::ElbowCorner,
    bar_h: f32,
    pillar_w: f32,
    outer: f32,
    inner: f32,
) -> Vec<Pos2> {
    use std::f32::consts::PI;
    let mut pts: Vec<Pos2> = Vec::new();
    let x = rect.min.x;
    let y = rect.min.y;
    let w = rect.width();
    let h = rect.height();
    // Top-left construction (clockwise from the bar's top-right).
    pts.push(Pos2::new(x + w, y));
    pts.push(Pos2::new(x + outer, y));
    let arc = |pts: &mut Vec<Pos2>, cx: f32, cy: f32, r: f32, a0: f32, a1: f32| {
        if r <= 0.0 {
            return;
        }
        let span = (a1 - a0).abs();
        let n = ((r * span / 3.0).ceil() as usize).clamp(4, 64);
        for i in 0..=n {
            let a = a0 + (a1 - a0) * (i as f32 / n as f32);
            pts.push(Pos2::new(cx + r * a.cos(), cy + r * a.sin()));
        }
    };
    // Outer arc: centre (x+outer, y+outer), -90° → -180°.
    arc(&mut pts, x + outer, y + outer, outer, -PI / 2.0, -PI);
    pts.push(Pos2::new(x, y + h));
    pts.push(Pos2::new(x + pillar_w, y + h));
    pts.push(Pos2::new(x + pillar_w, y + bar_h + inner));
    // Inner arc: centre (x+pillar+inner, y+bar+inner), 180° → 270°.
    arc(
        &mut pts,
        x + pillar_w + inner,
        y + bar_h + inner,
        inner,
        PI,
        3.0 * PI / 2.0,
    );
    pts.push(Pos2::new(x + w, y + bar_h));
    // Mirror into the requested corner.
    let (mx, my) = match corner {
        layout::ElbowCorner::TopLeft => (false, false),
        layout::ElbowCorner::TopRight => (true, false),
        layout::ElbowCorner::BottomLeft => (false, true),
        layout::ElbowCorner::BottomRight => (true, true),
        // Contained / open / diagonal-cap variants are not used by any
        // shipped layout; the plain corner is the honest fallback.
        _ => (false, false),
    };
    pts.into_iter()
        .map(|pt| {
            Pos2::new(
                if mx { rect.max.x - (pt.x - rect.min.x) } else { pt.x },
                if my { rect.max.y - (pt.y - rect.min.y) } else { pt.y },
            )
        })
        .collect()
}

fn draw_elbow(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let bar_h = (w.elbow_bar_size.map(|v| v as f32).unwrap_or(28.0))
        .clamp(16.0, 64.0)
        * s;
    let pillar_w = (w.elbow_pillar_size.map(|v| v as f32).unwrap_or(124.0))
        .clamp(64.0, 220.0)
        * s;
    let outer = w
        .elbow_outer_curve
        .map(|v| v as f32 * s)
        .unwrap_or(pillar_w / 2.0);
    let inner = w
        .elbow_inner_curve
        .map(|v| v as f32 * s)
        .unwrap_or(outer / 2.0);
    let corner = w.corner.unwrap_or(layout::ElbowCorner::TopLeft);
    let primary = ctx.token(w.color);
    path_fill(
        p,
        elbow_points(rect, corner, bar_h, pillar_w, outer, inner),
        primary,
    );
    if w.elbow_style == Some(layout::ElbowStyle::Segmented) {
        // No shipped layout uses segmented elbows; the simple path
        // above is drawn and the gap is not faked.
    }
    // Label lives in the pillar, bottom-aligned (Studio ElbowWidget);
    // code above it. Left pillar → right-aligned, right → left.
    // The label shrinks to fit the pillar rather than truncating
    // ("OPENSOLARPI" must not become "OPENSOLAR…").
    let t = typo(w);
    let pillar_w_f = pillar_w;
    let label_size = fit_size(
        &w.label,
        t.label * s,
        (pillar_w_f - 16.0 * s).max(20.0 * s),
        8.0 * s,
    );
    let sub_size = t.sublabel * s;
    let is_top = matches!(
        corner,
        layout::ElbowCorner::TopLeft
            | layout::ElbowCorner::TopRight
            | layout::ElbowCorner::HeaderContained
            | layout::ElbowCorner::HeaderOpen
    );
    let is_left = matches!(
        corner,
        layout::ElbowCorner::TopLeft
            | layout::ElbowCorner::BottomLeft
            | layout::ElbowCorner::HeaderContained
            | layout::ElbowCorner::FooterContained
            | layout::ElbowCorner::HeaderOpen
            | layout::ElbowCorner::FooterOpen
    );
    let pillar = if is_left {
        Rect::from_min_max(
            Pos2::new(rect.min.x, if is_top { rect.min.y + bar_h } else { rect.min.y }),
            Pos2::new(
                rect.min.x + pillar_w,
                if is_top { rect.max.y } else { rect.max.y - bar_h },
            ),
        )
    } else {
        Rect::from_min_max(
            Pos2::new(rect.max.x - pillar_w, if is_top { rect.min.y + bar_h } else { rect.min.y }),
            Pos2::new(
                rect.max.x,
                if is_top { rect.max.y } else { rect.max.y - bar_h },
            ),
        )
    };
    let (ax, align) = if is_left {
        (pillar.max.x - 10.0 * s, Align2::RIGHT_BOTTOM)
    } else {
        (pillar.min.x + 10.0 * s, Align2::LEFT_BOTTOM)
    };
    let baseline = Pos2::new(ax, pillar.max.y - 6.0 * s);
    if let Some(code) = &w.code {
        text_mono(
            p,
            Pos2::new(ax, baseline.y - label_size - 2.0 * s),
            align,
            code,
            sub_size,
            alpha(ctx.pal.text_on_block, 0.75),
        );
    }
    text_bold(
        p,
        baseline,
        align,
        &truncate(&w.label, pillar.width() - 16.0 * s, label_size),
        label_size,
        ctx.pal.text_on_block,
    );
    // (label_size was shrunk to fit above, so truncate is only a
    // safety net for pathological labels.)
}

/// A bar: primary fill, label on black, secondary end cap (Studio
/// `bar` case). `align` picks which side the label sits on;
/// `capStyle` rounds the cap end.
fn draw_bar(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    let primary = ctx.token(w.color);
    let secondary = ctx.token(w.secondary_color.unwrap_or(ColorToken::Accent));
    let cap_w = (40.0 * s).min(rect.width() * 0.25);
    let align_left = w.align == Some(layout::Align::Left);
    let cap_r = match w.cap_style.unwrap_or(layout::CapStyle::Right) {
        layout::CapStyle::Pill => rect.height() / 2.0,
        layout::CapStyle::Right => rect.height() / 2.0,
        layout::CapStyle::Left => rect.height() / 2.0,
        layout::CapStyle::Square => 0.0,
    };
    // Label size: shrink to fit the black gap rather than clipping.
    // (Fit to avail - 8: the text is drawn 8 px into the label zone,
    // so fitting to the full avail leaves the tail one char short.)
    let label = &w.label;
    let mut label_size = t.label * s;
    let avail_w = rect.width() - cap_w - 48.0 * s;
    label_size = fit_size(label, label_size, (avail_w - 8.0 * s).max(40.0 * s), 10.0 * s);
    let label_w = (label.chars().count() as f32 * label_size * CHAR_W + 16.0 * s).min(avail_w);
    let (fill_rect, cap_rect, label_x) = if align_left {
        // Label left, fill right of it, cap at the far right.
        let cap = Rect::from_min_size(
            Pos2::new(rect.max.x - cap_w, rect.min.y),
            Vec2::new(cap_w, rect.height()),
        );
        let fill = Rect::from_min_max(
            Pos2::new(rect.min.x + label_w, rect.min.y),
            Pos2::new(rect.max.x - cap_w, rect.max.y),
        );
        (fill, cap, rect.min.x + 8.0 * s)
    } else {
        // Fill left, label right of it, cap at the far right.
        let cap = Rect::from_min_size(
            Pos2::new(rect.max.x - cap_w, rect.min.y),
            Vec2::new(cap_w, rect.height()),
        );
        let fill = Rect::from_min_max(
            rect.min,
            Pos2::new(rect.max.x - cap_w - label_w, rect.max.y),
        );
        (fill, cap, rect.max.x - cap_w - label_w + 8.0 * s)
    };
    // Fill: rounded on the left when capStyle is left/pill.
    let left_r = match w.cap_style.unwrap_or(layout::CapStyle::Right) {
        layout::CapStyle::Left | layout::CapStyle::Pill => rect.height() / 2.0,
        _ => 0.0,
    };
    if fill_rect.width() > 0.0 {
        path_fill(
            p,
            rr_path(fill_rect, left_r, 0.0, 0.0, left_r),
            primary,
        );
        if let Some(code) = &w.code {
            if !align_left {
                text_mono(
                    p,
                    Pos2::new(fill_rect.min.x + 12.0 * s, fill_rect.center().y),
                    Align2::LEFT_CENTER,
                    code,
                    t.sublabel * s,
                    alpha(ctx.pal.text_on_block, 0.8),
                );
            }
        }
    }
    text_bold(
        p,
        Pos2::new(label_x, rect.center().y),
        Align2::LEFT_CENTER,
        &truncate(label, (label_w - 8.0 * s).max(20.0 * s), label_size),
        label_size,
        primary,
    );
    // End cap: rounded on the right when capStyle is right/pill.
    let right_r = match w.cap_style.unwrap_or(layout::CapStyle::Right) {
        layout::CapStyle::Right | layout::CapStyle::Pill => cap_r,
        _ => 0.0,
    };
    path_fill(
        p,
        rr_path(cap_rect, 0.0, right_r, right_r, 0.0),
        secondary,
    );
}

/// A text-bar: a fixed 34 px bar centred vertically — secondary
/// round caps, primary fill, label on black (Studio `text-bar`).
fn draw_text_bar(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    let primary = ctx.token(w.color);
    let secondary = ctx.token(w.secondary_color.unwrap_or(ColorToken::Accent));
    let bar_h = 34.0 * s;
    let bar = Rect::from_min_size(
        Pos2::new(rect.min.x, rect.center().y - bar_h / 2.0),
        Vec2::new(rect.width(), bar_h),
    );
    let cap_w = 36.0 * s;
    let label_size = if let Some(pct) = w.font_size_percent {
        // Zone-fill: capitals fill pct% of the 34 px zone.
        (bar_h * ((pct as f32).clamp(1.0, 100.0) / 100.0) / 0.86).max(8.0 * s)
    } else {
        t.label * s
    };
    let label_w = (w.label.chars().count() as f32 * label_size * CHAR_W + 16.0 * s)
        .min(rect.width() - 2.0 * cap_w - 16.0 * s);
    let align = w.align.unwrap_or(layout::Align::Left);
    let cap_l = Rect::from_min_size(bar.min, Vec2::new(cap_w, bar_h));
    let cap_r = Rect::from_min_size(
        Pos2::new(bar.max.x - cap_w, bar.min.y),
        Vec2::new(cap_w, bar_h),
    );
    path_fill(p, rr_path(cap_l, bar_h / 2.0, 0.0, 0.0, bar_h / 2.0), secondary);
    path_fill(p, rr_path(cap_r, 0.0, bar_h / 2.0, bar_h / 2.0, 0.0), secondary);
    let label_x = match align {
        layout::Align::Right => bar.max.x - cap_w - label_w,
        layout::Align::Center => bar.center().x - label_w / 2.0,
        layout::Align::Left => bar.min.x + cap_w,
    };
    // Primary fill runs the full bar between the caps; the label zone
    // is cut out of it in the background colour.
    p.rect_filled(
        Rect::from_min_max(
            Pos2::new(bar.min.x + cap_w, bar.min.y),
            Pos2::new(bar.max.x - cap_w, bar.max.y),
        ),
        0.0,
        primary,
    );
    let label_zone = Rect::from_min_size(
        Pos2::new(label_x, bar.min.y),
        Vec2::new(label_w, bar_h),
    );
    p.rect_filled(label_zone, 0.0, ctx.pal.background);
    text_bold(
        p,
        Pos2::new(label_x + 8.0 * s, bar.center().y),
        Align2::LEFT_CENTER,
        &truncate(&w.label, label_w.max(20.0 * s), label_size),
        label_size,
        primary,
    );
}

/// The 5-segment bar-panel runner (Studio `bar-panel`): 34% / 6% /
/// 15% / flex / 6% with a notched cutout in segment 4.
fn draw_bar_panel(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    let seg1 = ctx.token(w.color);
    let seg2 = ctx.token(ColorToken::Highlight);
    let seg3 = ctx.token(w.secondary_color.unwrap_or(ColorToken::Secondary));
    let seg4 = ctx.token(ColorToken::Info);
    let seg5 = ctx.token(ColorToken::Alert);
    let bar_h = 24.0 * s;
    let bar = Rect::from_min_size(
        Pos2::new(rect.min.x, rect.center().y - bar_h / 2.0),
        Vec2::new(rect.width(), bar_h),
    );
    let gap = 5.0 * s;
    let x0 = bar.min.x;
    let total = bar.width();
    let widths = [0.34 * total, 0.06 * total, 0.15 * total];
    let seg5_w = 0.06 * total;
    let seg4_w = total - widths.iter().sum::<f32>() - seg5_w - 4.0 * gap;
    let mut x = x0;
    for (i, wd) in widths.iter().enumerate() {
        let r = Rect::from_min_size(Pos2::new(x, bar.min.y), Vec2::new(*wd, bar_h));
        let c = [seg1, seg2, seg3][i];
        p.rect_filled(r, 0.0, c);
        x += wd + gap;
    }
    let seg4_rect = Rect::from_min_size(Pos2::new(x, bar.min.y), Vec2::new(seg4_w, bar_h));
    p.rect_filled(seg4_rect, 0.0, seg4);
    // Notched cutout: background-coloured 36% × 46% bite.
    let notch_bottom = w.notch_position != Some(layout::NotchPosition::Top);
    let cut = Rect::from_min_size(
        Pos2::new(
            seg4_rect.min.x,
            if notch_bottom { seg4_rect.max.y - bar_h * 0.46 } else { seg4_rect.min.y },
        ),
        Vec2::new(seg4_rect.width() * 0.36, bar_h * 0.46),
    );
    p.rect_filled(cut, 0.0, ctx.pal.background);
    let seg5_rect = Rect::from_min_size(
        Pos2::new(seg4_rect.max.x + gap, bar.min.y),
        Vec2::new(seg5_w, bar_h),
    );
    p.rect_filled(seg5_rect, 0.0, seg5);
    if !w.label.is_empty() {
        let label_size = t.label * s;
        let lw = w.label.chars().count() as f32 * label_size * CHAR_W + 16.0 * s;
        let bg = Rect::from_center_size(bar.center(), Vec2::new(lw, label_size + 4.0 * s));
        p.rect_filled(bg, 0.0, ctx.pal.background);
        text_bold(
            p,
            bar.center(),
            Align2::CENTER_CENTER,
            &w.label,
            label_size,
            ctx.token(w.color),
        );
    }
}

fn cap_radius(style: layout::CapStyle, h: f32) -> (f32, f32, f32, f32) {
    match style {
        layout::CapStyle::Pill => (h / 2.0, h / 2.0, h / 2.0, h / 2.0),
        layout::CapStyle::Left => (h / 2.0, 0.0, 0.0, h / 2.0),
        layout::CapStyle::Right => (0.0, h / 2.0, h / 2.0, 0.0),
        layout::CapStyle::Square => (0.0, 0.0, 0.0, 0.0),
    }
}

/// A cap: filled block with the label bottom-right (Studio `cap`).
fn draw_cap(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    let style = w.cap_style.unwrap_or(layout::CapStyle::Pill);
    let (nw, ne, se, sw) = cap_radius(style, rect.height());
    path_fill(p, rr_path(rect, nw, ne, se, sw), ctx.token(w.color));
    text_bold(
        p,
        Pos2::new(rect.max.x - 12.0 * s, rect.max.y - 6.0 * s),
        Align2::RIGHT_BOTTOM,
        &truncate(&w.label, rect.width() - 20.0 * s, t.label * s),
        t.label * s,
        ctx.pal.text_on_block,
    );
}

// ---------------------------------------------------------------------------
// Controls: button, flatside-button, button-group, slider, toggle
// ---------------------------------------------------------------------------

/// A pill button: active → secondary fill, else primary; code
/// bottom-left, label bottom-right (Studio `button`). Rendered static
/// in this milestone — layout buttons carry no action binding, so they
/// do not write anything (see module docs).
fn draw_button(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    let style = w.cap_style.unwrap_or(layout::CapStyle::Pill);
    let (nw, ne, se, sw) = cap_radius(style, rect.height());
    let bg = if w.active.unwrap_or(false) {
        ctx.token(w.secondary_color.unwrap_or(ColorToken::Accent))
    } else {
        ctx.token(w.color)
    };
    path_fill(p, rr_path(rect, nw, ne, se, sw), bg);
    if let Some(code) = &w.code {
        text_mono(
            p,
            Pos2::new(rect.min.x + 14.0 * s, rect.max.y - 8.0 * s),
            Align2::LEFT_BOTTOM,
            code,
            t.sublabel * s,
            alpha(ctx.pal.text_on_block, 0.75),
        );
    }
    text_bold(
        p,
        Pos2::new(rect.max.x - 14.0 * s, rect.max.y - 8.0 * s),
        Align2::RIGHT_BOTTOM,
        &truncate(&w.label, rect.width() - 24.0 * s, t.label * s),
        t.label * s,
        ctx.pal.text_on_block,
    );
}

/// Flatside button: secondary strip + black slit at the left, rounded
/// right end (Studio `flatside-button`).
fn draw_flatside_button(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    let active = if w.active.unwrap_or(false) {
        ctx.token(w.secondary_color.unwrap_or(ColorToken::Accent))
    } else {
        ctx.token(w.color)
    };
    let (nw, ne, se, sw) = cap_radius(layout::CapStyle::Right, rect.height());
    path_fill(p, rr_path(rect, nw, ne, se, sw), active);
    let strip_w = 20.0 * s;
    let slit_w = 10.0 * s;
    p.rect_filled(
        Rect::from_min_size(rect.min, Vec2::new(strip_w, rect.height())),
        0.0,
        ctx.token(w.secondary_color.unwrap_or(ColorToken::Accent)),
    );
    p.rect_filled(
        Rect::from_min_size(
            Pos2::new(rect.min.x + strip_w, rect.min.y),
            Vec2::new(slit_w, rect.height()),
        ),
        0.0,
        ctx.pal.background,
    );
    if let Some(code) = &w.code {
        text_mono(
            p,
            Pos2::new(rect.min.x + strip_w + slit_w + 12.0 * s, rect.max.y - 8.0 * s),
            Align2::LEFT_BOTTOM,
            code,
            t.sublabel * s,
            alpha(ctx.pal.text_on_block, 0.75),
        );
    }
    text_bold(
        p,
        Pos2::new(rect.max.x - 14.0 * s, rect.max.y - 8.0 * s),
        Align2::RIGHT_BOTTOM,
        &truncate(&w.label, rect.width() - 24.0 * s, t.label * s),
        t.label * s,
        ctx.pal.text_on_block,
    );
}

/// A button group: vertical (default) stack; the active item renders
/// white (Studio `button-group`). Clicking an item whose label names
/// an app view navigates there; other items are static.
fn draw_button_group(
    ui: &mut egui::Ui,
    p: &Painter,
    ctx: &Ctx,
    w: &Widget,
    rect: Rect,
    outcome: &mut DrawOutcome,
) {
    let s = ctx.s;
    let t = typo(w);
    let items = w.items.as_deref().unwrap_or(&[]);
    if items.is_empty() {
        return;
    }
    let vertical = w.orientation != Some(layout::Orientation::Horizontal);
    let gap = 6.0 * s;
    let n = items.len() as f32;
    let (iw, ih) = if vertical {
        (rect.width(), (rect.height() - gap * (n - 1.0)) / n)
    } else {
        ((rect.width() - gap * (n - 1.0)) / n, rect.height())
    };
    let style = w.cap_style.unwrap_or(layout::CapStyle::Square);
    let (nw, ne, se, sw) = cap_radius(style, ih.min(iw));
    for (i, item) in items.iter().enumerate() {
        let r = if vertical {
            Rect::from_min_size(
                Pos2::new(rect.min.x, rect.min.y + i as f32 * (ih + gap)),
                Vec2::new(iw, ih),
            )
        } else {
            Rect::from_min_size(
                Pos2::new(rect.min.x + i as f32 * (iw + gap), rect.min.y),
                Vec2::new(iw, ih),
            )
        };
        let bg = if item.active.unwrap_or(false) {
            Color32::WHITE
        } else {
            ctx.token(item.color)
        };
        let id = ui.id().with((w.id.as_str(), item.id.as_str()));
        let resp = ui.interact(r, id, egui::Sense::click());
        if resp.clicked() {
            crate::sound::play(lcars::SoundEvent::CardTap);
            if let Some(v) = view_for_label(&item.label) {
                outcome.nav = LayoutNav::View(v);
            }
        }
        let draw_r = if resp.is_pointer_button_down_on() {
            r.shrink(1.0 * s)
        } else {
            r
        };
        path_fill(p, rr_path(draw_r, nw, ne, se, sw), bg);
        if resp.hovered() {
            p.rect_stroke(
                r,
                (nw + ne + se + sw) / 4.0,
                egui::Stroke::new(1.0 * s, alpha(Color32::WHITE, 0.35)),
                egui::StrokeKind::Middle,
            );
        }
        text_mono(
            p,
            Pos2::new(r.min.x + 12.0 * s, r.max.y - 6.0 * s),
            Align2::LEFT_BOTTOM,
            &item.code,
            t.sublabel * s,
            alpha(ctx.pal.text_on_block, 0.75),
        );
        text_bold(
            p,
            Pos2::new(r.max.x - 12.0 * s, r.max.y - 6.0 * s),
            Align2::RIGHT_BOTTOM,
            &truncate(&item.label, r.width() - 24.0 * s, t.label * s),
            t.label * s,
            ctx.pal.text_on_block,
        );
    }
}

/// A slider: 20 segments, filled in primary (top fifth in secondary),
/// value at the right (Studio `slider`). Static display — the layout
/// carries no config path for it.
fn draw_slider(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    let primary = ctx.token(w.color);
    let secondary = ctx.token(w.secondary_color.unwrap_or(ColorToken::Accent));
    path_fill(
        p,
        rr_path(rect, rect.height() / 2.0, rect.height() / 2.0, rect.height() / 2.0, rect.height() / 2.0),
        PANEL_BG2,
    );
    p.rect_stroke(rect, rect.height() / 2.0, egui::Stroke::new((2.0 * s).max(1.0), primary), egui::StrokeKind::Middle);
    let live = ctx.live(w.binding.as_ref());
    let min = w.min.unwrap_or(0.0);
    let max = w.max.unwrap_or(100.0);
    let value = if live.unavailable {
        min
    } else {
        live.numeric.unwrap_or(w.value.unwrap_or(50.0))
    };
    let (value_text, unit) = if live.unavailable {
        ("—".to_string(), String::new())
    } else if let Some(t) = &live.text {
        (t.clone(), String::new())
    } else {
        (
            static_number(w.value.unwrap_or(50.0), w.binding.as_ref()),
            w.binding
                .as_ref()
                .and_then(|b| b.unit.clone())
                .or_else(|| w.unit.clone())
                .unwrap_or_default(),
        )
    };
    let pct = ((value - min) / (max - min).max(1e-9)).clamp(0.0, 1.0);
    let label_size = t.label * s;
    let value_size = t.value * s;
    text_bold(
        p,
        Pos2::new(rect.min.x + 12.0 * s, rect.center().y),
        Align2::LEFT_CENTER,
        &truncate(&w.label, rect.width() * 0.3, label_size),
        label_size,
        primary,
    );
    let value_w = (value_text.len() + unit.len()) as f32 * value_size * CHAR_W + 42.0 * s;
    let track = Rect::from_min_max(
        Pos2::new(rect.min.x + rect.width() * 0.32, rect.center().y - 10.0 * s),
        Pos2::new(rect.max.x - value_w, rect.center().y + 10.0 * s),
    );
    let segments = 20;
    let filled = (pct * segments as f64).round() as usize;
    let seg_gap = 4.0 * s;
    let seg_w = (track.width() - seg_gap * (segments as f32 - 1.0)) / segments as f32;
    for i in 0..segments {
        let r = Rect::from_min_size(
            Pos2::new(track.min.x + i as f32 * (seg_w + seg_gap), track.min.y),
            Vec2::new(seg_w, track.height()),
        );
        let c = if i < filled {
            if i > segments * 4 / 5 { secondary } else { primary }
        } else {
            TRACK_BG
        };
        p.rect_filled(r, 2.0 * s, c);
    }
    text_mono(
        p,
        Pos2::new(rect.max.x - 12.0 * s, rect.center().y),
        Align2::RIGHT_CENTER,
        &if unit.is_empty() {
            value_text.clone()
        } else {
            format!("{value_text} {unit}")
        },
        value_size,
        status_color(&ctx.pal, secondary, live.status),
    );
}

/// A toggle: pill panel, label left, ON/OFF pill right (Studio
/// `toggle`). Static display — the layout carries no config path.
fn draw_toggle(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    let active = w.active.unwrap_or(false);
    let active_color = if active {
        ctx.token(w.secondary_color.unwrap_or(ColorToken::Accent))
    } else {
        ctx.token(w.color)
    };
    path_fill(
        p,
        rr_path(rect, rect.height() / 2.0, rect.height() / 2.0, rect.height() / 2.0, rect.height() / 2.0),
        PANEL_BG2,
    );
    p.rect_stroke(rect, rect.height() / 2.0, egui::Stroke::new((2.0 * s).max(1.0), active_color), egui::StrokeKind::Middle);
    text_bold(
        p,
        Pos2::new(rect.min.x + 16.0 * s, rect.center().y),
        Align2::LEFT_CENTER,
        &truncate(&w.label, rect.width() * 0.55, t.label * s),
        t.label * s,
        active_color,
    );
    let pill_label = if active {
        w.on_label.clone().unwrap_or_else(|| "ONLINE".to_string())
    } else {
        w.off_label.clone().unwrap_or_else(|| "STANDBY".to_string())
    };
    let pill_w = pill_label.chars().count() as f32 * t.sublabel * s * CHAR_W + 24.0 * s;
    let pill = Rect::from_min_size(
        Pos2::new(rect.max.x - pill_w - 6.0 * s, rect.center().y - 11.0 * s),
        Vec2::new(pill_w, 22.0 * s),
    );
    path_fill(
        p,
        rr_path(pill, pill.height() / 2.0, pill.height() / 2.0, pill.height() / 2.0, pill.height() / 2.0),
        active_color,
    );
    text_bold(
        p,
        pill.center(),
        Align2::CENTER_CENTER,
        &pill_label,
        t.sublabel * s,
        ctx.pal.text_on_block,
    );
}

// ---------------------------------------------------------------------------
// Telemetry: readout / hero-readout, bar-graph, gauge, status-list,
// status-strip, line-chart
// ---------------------------------------------------------------------------

/// Readout (and hero-readout when `hero`): panel + header, centred
/// value in the secondary colour (threshold-recoloured), unit beside
/// it at 55% (50% for hero), sublabel below. Hero values shrink to
/// fit rather than clipping (Studio HeroReadoutWidget).
fn draw_readout(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect, hero: bool) {
    let s = ctx.s;
    let t = typo(w);
    let primary = ctx.token(w.color);
    let secondary = ctx.token(w.secondary_color.unwrap_or(ColorToken::Primary));
    let live = ctx.live(w.binding.as_ref());
    let body = panel(p, rect, &ctx.pal, primary, &w.label, t.label * s, s);
    // The live text already carries its unit; the static number does
    // not, so the unit span is only drawn for the static case.
    let (value_text, unit) = if live.unavailable {
        ("—".to_string(), String::new())
    } else if let Some(t) = &live.text {
        (t.clone(), String::new())
    } else {
        (
            static_number(w.value.unwrap_or(0.0), w.binding.as_ref()),
            w.binding
                .as_ref()
                .and_then(|b| b.unit.clone())
                .or_else(|| w.unit.clone())
                .unwrap_or_default(),
        )
    };
    let value_color = status_color(&ctx.pal, secondary, live.status);
    let mut value_size = t.value * s;
    if hero {
        let approx = (value_text.chars().count() as f32 + unit.chars().count() as f32 * CHAR_W) * value_size * CHAR_W;
        if approx > body.width() - 24.0 * s {
            value_size = (value_size * (body.width() - 24.0 * s) / approx).max(16.0 * s);
        }
    }
    // Value + sublabel are centred as a group (Studio: justify-center).
    // The old code centred the value alone and hung the sublabel
    // `value_size * 0.75` below it, so in a 2-row panel the sublabel
    // spilled past the panel's bottom edge ("CHARGED TODAY" clipped).
    let sub_h = if w.sublabel.is_some() {
        t.sublabel * s + 2.0 * s
    } else {
        0.0
    };
    if value_size + sub_h > body.height() {
        value_size = (body.height() - sub_h).max(10.0 * s);
    }
    let group_h = value_size + sub_h;
    let group_top = body.center().y - group_h / 2.0;
    let cy = group_top + value_size / 2.0;
    // Value + unit on one centred line: measure the value width, then
    // place value and unit side by side.
    let value_w = value_text.chars().count() as f32 * value_size * CHAR_W;
    let unit_size = value_size * if hero { 0.5 } else { 0.55 };
    let unit_w = if unit.is_empty() {
        0.0
    } else {
        unit.chars().count() as f32 * unit_size * CHAR_W + 4.0 * s
    };
    let total_w = value_w + unit_w;
    let x0 = body.center().x - total_w / 2.0;
    text_bold(
        p,
        Pos2::new(x0, cy),
        Align2::LEFT_CENTER,
        &value_text,
        value_size,
        value_color,
    );
    if !unit.is_empty() {
        text_bold(
            p,
            Pos2::new(x0 + value_w + 4.0 * s, cy),
            Align2::LEFT_CENTER,
            &unit,
            unit_size,
            alpha(value_color, 0.8),
        );
    }
    if let Some(sub) = &w.sublabel {
        text_mono(
            p,
            Pos2::new(body.center().x, group_top + value_size + 2.0 * s),
            Align2::CENTER_TOP,
            &truncate(sub, body.width() - 16.0 * s, t.sublabel * s),
            t.sublabel * s,
            SUBLABEL_GRAY,
        );
    }
}

/// Bar-graph: panel + header ("N CH"), one bar per datum — value on
/// top, track, fill, label below in the bar colour (Studio).
fn draw_bar_graph(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    let primary = ctx.token(w.color);
    let body = panel(p, rect, &ctx.pal, primary, &w.label, t.label * s, s);
    let bars = w.bars.as_deref().unwrap_or(&[]);
    // "N CH" at the header's right end.
    text_mono(
        p,
        Pos2::new(rect.max.x - 12.0 * s, rect.min.y + (t.label * s * 1.6 + 4.0 * s).max(18.0 * s) / 2.0),
        Align2::RIGHT_CENTER,
        &format!("{} CH", bars.len()),
        t.sublabel * s,
        ctx.pal.text_on_block,
    );
    if bars.is_empty() {
        return;
    }
    let pad_x = 12.0 * s;
    let gap = 8.0 * s;
    let n = bars.len() as f32;
    let bw = (body.width() - 2.0 * pad_x - gap * (n - 1.0)) / n;
    let label_h = t.value * s + 4.0 * s;
    let value_h = t.sublabel * s + 4.0 * s;
    for (i, bar) in bars.iter().enumerate() {
        let x = body.min.x + pad_x + i as f32 * (bw + gap);
        let clamped = bar.value.clamp(5.0, 100.0);
        text_mono(
            p,
            Pos2::new(x + bw / 2.0, body.min.y + 4.0 * s),
            Align2::CENTER_TOP,
            &format!("{}", clamped as i64),
            t.sublabel * s,
            SUBLABEL_GRAY,
        );
        let track = Rect::from_min_max(
            Pos2::new(x, body.min.y + value_h),
            Pos2::new(x + bw, body.max.y - label_h),
        );
        p.rect_filled(track, 4.0 * s, TRACK_BG);
        let fill_h = track.height() * (clamped as f32 / 100.0);
        if fill_h > 1.0 {
            let fill = Rect::from_min_size(
                Pos2::new(track.min.x + 2.0 * s, track.max.y - fill_h),
                Vec2::new(track.width() - 4.0 * s, fill_h),
            );
            p.rect_filled(fill, 2.0 * s, ctx.token(bar.color));
        }
        text_bold(
            p,
            Pos2::new(x + bw / 2.0, body.max.y - 2.0 * s),
            Align2::CENTER_BOTTOM,
            &truncate(&bar.label, bw + 4.0 * s, t.value * s),
            t.value * s,
            ctx.token(bar.color),
        );
    }
}

/// Arc gauge (Studio `gauge`): 72% arc, rotated 140°, track #1A1D24,
/// value arc in the status colour, value + unit centred, min–max
/// below. Unavailable → `—` on the dial.
fn draw_gauge(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    let primary = ctx.token(w.color);
    let secondary = ctx.token(w.secondary_color.unwrap_or(ColorToken::Accent));
    let live = ctx.live(w.binding.as_ref());
    let body = panel(p, rect, &ctx.pal, primary, &w.label, t.label * s, s);
    let min = w.min.unwrap_or(0.0);
    let max = w.max.unwrap_or(100.0);
    let value = if live.unavailable {
        min
    } else {
        live.numeric.unwrap_or(w.value.unwrap_or(50.0))
    };
    // The live text already carries its unit; the static number gets
    // the widget/binding unit appended in its own span.
    let (value_text, unit) = if live.unavailable {
        ("—".to_string(), String::new())
    } else if let Some(t) = &live.text {
        (t.clone(), String::new())
    } else {
        (
            static_number(w.value.unwrap_or(50.0), w.binding.as_ref()),
            w.binding
                .as_ref()
                .and_then(|b| b.unit.clone())
                .or_else(|| w.unit.clone())
                .unwrap_or_else(|| "%".to_string()),
        )
    };
    let pct = ((value - min) / (max - min).max(1e-9)).clamp(0.0, 1.0) as f32;
    let gauge_color = status_color(&ctx.pal, secondary, live.status);
    let arc_color = if live.status == BindingStatus::Alert {
        ctx.pal.alert
    } else if pct > 0.85 {
        primary
    } else {
        gauge_color
    };
    // Arc geometry in the Studio's 110×100 viewBox, scaled to the body.
    let cx = body.center().x;
    let cy = body.min.y + body.height() * 0.52;
    let radius = (body.height() * 0.30).min(body.width() * 0.30);
    let stroke_w = (10.0 * s).max(2.0);
    let span_deg = 360.0 * 0.72;
    let start_deg = 140.0;
    let arc_pts = |a0: f32, a1: f32| -> Vec<Pos2> {
        let n = 48;
        (0..=n)
            .map(|i| {
                let a = (a0 + (a1 - a0) * i as f32 / n as f32).to_radians();
                Pos2::new(cx + radius * a.cos(), cy + radius * a.sin())
            })
            .collect()
    };
    let track = arc_pts(start_deg, start_deg + span_deg);
    p.add(egui::Shape::line(
        track,
        egui::Stroke::new(stroke_w, GAUGE_TRACK),
    ));
    if pct > 0.0 && !live.unavailable {
        let val = arc_pts(start_deg, start_deg + span_deg * pct);
        p.add(egui::Shape::line(val, egui::Stroke::new(stroke_w, arc_color)));
    }
    let value_size = t.value * s;
    let shown = if unit.is_empty() {
        value_text.clone()
    } else {
        format!("{value_text} {unit}")
    };
    text_bold(
        p,
        Pos2::new(cx, cy - value_size * 0.15),
        Align2::CENTER_CENTER,
        &shown,
        value_size,
        primary,
    );
    text_mono(
        p,
        Pos2::new(cx, cy + radius * 0.62),
        Align2::CENTER_CENTER,
        &format!("{min}–{max}"),
        t.sublabel * s,
        DIM_GRAY,
    );
}

/// Status list: panel + header, rows of dot + label + value (Studio).
/// Bound rows follow their binding (`—` when stale); thresholds
/// recolour the row. The settings section list (label
/// "SETTINGS SECTIONS") is clickable — rows open their subpage.
fn draw_status_list(
    ui: &mut egui::Ui,
    p: &Painter,
    ctx: &Ctx,
    w: &Widget,
    rect: Rect,
    outcome: &mut DrawOutcome,
) {
    let s = ctx.s;
    let t = typo(w);
    let primary = ctx.token(w.color);
    let body = panel(p, rect, &ctx.pal, primary, &w.label, t.label * s, s);
    let items = w.status_items.as_deref().unwrap_or(&[]);
    if items.is_empty() {
        return;
    }
    let is_sections = w.label == "SETTINGS SECTIONS";
    // Rows share the full body height (Studio: flex:1 rows) — the old
    // `- 12` padding squeezed 4 rows into ~14 px pitch so the glyphs
    // touched. Fonts cap at the row height so short panels stay legible.
    let row_h = body.height() / items.len() as f32;
    let label_size = t.label * s * (row_h * 0.85 / (t.label * s)).min(1.0);
    let value_size = t.value * s * (row_h * 0.85 / (t.value * s)).min(1.0);
    for (i, item) in items.iter().enumerate() {
        let y = body.min.y + 6.0 * s + i as f32 * row_h + row_h / 2.0;
        let live = ctx.live(item.binding.as_ref());
        let value = if live.unavailable {
            "—".to_string()
        } else {
            live.text.clone().unwrap_or_else(|| item.value.clone())
        };
        let eff_status = if live.status != BindingStatus::Nominal {
            match live.status {
                BindingStatus::Alert => ItemStatus::Alert,
                BindingStatus::Warn => ItemStatus::Caution,
                BindingStatus::Nominal => item.status,
            }
        } else {
            item.status
        };
        let row_color = item_status_color(&ctx.pal, ctx.token(item.color), eff_status);
        if is_sections {
            let row_rect = Rect::from_min_max(
                Pos2::new(body.min.x + 4.0 * s, y - row_h / 2.0),
                Pos2::new(body.max.x - 4.0 * s, y + row_h / 2.0),
            );
            let id = ui.id().with((w.id.as_str(), item.id.as_str()));
            let resp = ui.interact(row_rect, id, egui::Sense::click());
            if resp.clicked() {
                crate::sound::play(lcars::SoundEvent::CardTap);
                if let Some((_, stem)) = layout::SETTING_SECTIONS
                    .iter()
                    .find(|(label, _)| *label == item.label)
                {
                    outcome.nav = LayoutNav::SettingsSubpage(stem.to_string());
                }
            }
            if resp.hovered() {
                p.rect_filled(row_rect, 4.0 * s, alpha(ctx.pal.primary, 0.12));
            }
        }
        let dot = Rect::from_center_size(
            Pos2::new(body.min.x + 16.0 * s, y),
            Vec2::new(16.0 * s, 8.0 * s),
        );
        p.rect_filled(dot, 4.0 * s, row_color);
        // Row layout (Studio `status-list`): the value never truncates
        // (shrink-0) and the label takes what remains (flex-1 +
        // truncate). The value is capped only when it alone would
        // leave no room for any label at all.
        let value_natural_w = value.chars().count() as f32 * value_size * CHAR_W;
        let max_value_w =
            (body.width() - 32.0 * s - 12.0 * s - 40.0 * s - 8.0 * s).max(40.0 * s);
        let value_text = if value_natural_w > max_value_w {
            truncate(&value, max_value_w, value_size)
        } else {
            value.clone()
        };
        let value_w = value_text.chars().count() as f32 * value_size * CHAR_W;
        let label_max = (body.width() - 32.0 * s - 12.0 * s - value_w - 8.0 * s).max(20.0 * s);
        text(
            p,
            Pos2::new(body.min.x + 32.0 * s, y),
            Align2::LEFT_CENTER,
            &truncate(&item.label, label_max, label_size),
            label_size,
            ROW_LABEL,
        );
        text_mono(
            p,
            Pos2::new(body.max.x - 12.0 * s, y),
            Align2::RIGHT_CENTER,
            &value_text,
            value_size,
            row_color,
        );
    }
}

/// Status strip: slim panel, items with dot + label + value, optional
/// live clock (Studio `status-strip`). The border takes the alert
/// token when any item is in alert status.
fn draw_status_strip(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    let primary = ctx.token(w.color);
    let items = w.strip_items.as_deref().unwrap_or(&[]);
    let mut worst = ItemStatus::Nominal;
    let mut resolved: Vec<(Color32, String, ItemStatus)> = Vec::new();
    for item in items.iter().take(4) {
        let live = ctx.live(item.binding.as_ref());
        let value = if live.unavailable {
            "—".to_string()
        } else {
            live.text.clone().unwrap_or_else(|| item.value.clone())
        };
        let eff = if live.status != BindingStatus::Nominal {
            match live.status {
                BindingStatus::Alert => ItemStatus::Alert,
                BindingStatus::Warn => ItemStatus::Caution,
                BindingStatus::Nominal => item.status,
            }
        } else {
            item.status
        };
        if eff == ItemStatus::Alert {
            worst = ItemStatus::Alert;
        } else if eff == ItemStatus::Caution && worst != ItemStatus::Alert {
            worst = ItemStatus::Caution;
        }
        resolved.push((
            item_status_color(&ctx.pal, ctx.token(item.color), eff),
            value,
            eff,
        ));
    }
    let border = if worst == ItemStatus::Alert {
        ctx.pal.alert
    } else {
        primary
    };
    path_fill(
        p,
        rr_path(rect, 10.0 * s, 10.0 * s, 10.0 * s, 10.0 * s),
        PANEL_BG,
    );
    p.rect_stroke(rect, 10.0 * s, egui::Stroke::new((2.0 * s).max(1.0), border), egui::StrokeKind::Middle);
    let n_cells = resolved.len() + if w.show_clock.unwrap_or(false) { 1 } else { 0 };
    if n_cells == 0 {
        text_mono(
            p,
            rect.center(),
            Align2::CENTER_CENTER,
            "No strip items",
            t.sublabel * s,
            SUBLABEL_GRAY,
        );
        return;
    }
    let cell_w = rect.width() / n_cells as f32;
    for (i, (color, value, _)) in resolved.iter().enumerate() {
        let item = &items[i];
        let x = rect.min.x + i as f32 * cell_w;
        let cy = rect.center().y;
        p.circle_filled(Pos2::new(x + 12.0 * s, cy), 5.0 * s, *color);
        text_bold(
            p,
            Pos2::new(x + 24.0 * s, cy),
            Align2::LEFT_CENTER,
            &item.label,
            t.sublabel * s,
            ctx.pal.text_on_dark,
        );
        let label_w = item.label.chars().count() as f32 * t.sublabel * s * CHAR_W;
        text_bold(
            p,
            Pos2::new(x + 24.0 * s + label_w + 8.0 * s, cy),
            Align2::LEFT_CENTER,
            &truncate(value, cell_w - label_w - 44.0 * s, t.value * s),
            t.value * s,
            *color,
        );
        if i + 1 < n_cells {
            let dx = rect.min.x + (i as f32 + 1.0) * cell_w;
            p.line_segment(
                [Pos2::new(dx, rect.min.y + 4.0 * s), Pos2::new(dx, rect.max.y - 4.0 * s)],
                egui::Stroke::new((2.0 * s).max(1.0), border),
            );
        }
    }
    if w.show_clock.unwrap_or(false) {
        let x = rect.min.x + resolved.len() as f32 * cell_w;
        text_mono(
            p,
            Pos2::new(x + cell_w / 2.0, rect.center().y),
            Align2::CENTER_CENTER,
            &ctx.data.clock,
            t.value * s,
            primary,
        );
    }
}

/// Line / area chart (Studio `line-chart`): thin coloured lines,
/// area fill at low opacity, min/max labels, legend values. A bound
/// series plots the app's rolling live history (seeded from its demo
/// values); a stale snapshot dims the series and shows `—` in the
/// legend, never a frozen number.
fn draw_line_chart(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    let primary = ctx.token(w.color);
    let body = panel(p, rect, &ctx.pal, primary, &w.label, t.label * s, s);
    let series = w.chart_series.as_deref().unwrap_or(&[]);
    if series.is_empty() {
        return;
    }
    let show_area = w.chart_show_area.unwrap_or(true);
    let show_min_max = w.chart_show_min_max.unwrap_or(true);
    // Plot area: legend row on top, axis labels at the edges.
    let legend_h = 24.0 * s;
    let plot = Rect::from_min_max(
        Pos2::new(body.min.x + 34.0 * s, body.min.y + legend_h),
        Pos2::new(body.max.x - 8.0 * s, body.max.y - 16.0 * s),
    );
    // Legend: series label + last value.
    let mut lx = body.min.x + 8.0 * s;
    for sr in series.iter().take(4) {
        let live = ctx.live(sr.binding.as_ref());
        let key = format!("{}:{}", w.id, sr.id);
        let values: Vec<f64> = ctx
            .data
            .chart_rolling
            .get(&key)
            .cloned()
            .or_else(|| sr.values.clone())
            .unwrap_or_default();
        let last = values.last().copied();
        let value_text = if live.unavailable && sr.binding.is_some() {
            "—".to_string()
        } else if let Some(txt) = live.text {
            txt
        } else if let Some(v) = last {
            match &sr.binding {
                Some(b) => layout::format_demo_value(v, Some(b), b.unit.as_deref()),
                None => format!("{v:.1}"),
            }
        } else {
            "—".to_string()
        };
        let color = status_color(&ctx.pal, ctx.token(sr.color), live.status);
        let label = format!("{} {}", sr.label, value_text);
        text_bold(
            p,
            Pos2::new(lx, body.min.y + legend_h / 2.0),
            Align2::LEFT_CENTER,
            &label,
            t.sublabel * s,
            color,
        );
        lx += label.chars().count() as f32 * t.sublabel * s * CHAR_W + 16.0 * s;
    }
    // Y range across all plotted series.
    let mut lo = f64::MAX;
    let mut hi = f64::MIN;
    let mut plotted: Vec<(Color32, Vec<f64>, bool)> = Vec::new();
    for sr in series.iter().take(4) {
        let live = ctx.live(sr.binding.as_ref());
        let key = format!("{}:{}", w.id, sr.id);
        let values: Vec<f64> = ctx
            .data
            .chart_rolling
            .get(&key)
            .cloned()
            .or_else(|| sr.values.clone())
            .unwrap_or_default();
        for v in &values {
            if v.is_finite() {
                lo = lo.min(*v);
                hi = hi.max(*v);
            }
        }
        let dimmed = live.unavailable && sr.binding.is_some();
        plotted.push((ctx.token(sr.color), values, dimmed));
    }
    if lo == f64::MAX {
        text_mono(
            p,
            plot.center(),
            Align2::CENTER_CENTER,
            "No chart data",
            t.sublabel * s,
            SUBLABEL_GRAY,
        );
        return;
    }
    if (hi - lo).abs() < 1e-9 {
        hi = lo + 1.0;
    }
    let map = |i: usize, n: usize, v: f64| -> Pos2 {
        let x = plot.min.x
            + if n > 1 {
                (i as f32 / (n - 1) as f32) * plot.width()
            } else {
                0.0
            };
        let y = plot.max.y - ((v - lo) / (hi - lo)) as f32 * plot.height();
        Pos2::new(x, y)
    };
    if show_min_max {
        text_mono(
            p,
            Pos2::new(body.min.x + 4.0 * s, plot.min.y),
            Align2::LEFT_TOP,
            &format!("{hi:.1}"),
            t.sublabel * s,
            SUBLABEL_GRAY,
        );
        text_mono(
            p,
            Pos2::new(body.min.x + 4.0 * s, plot.max.y),
            Align2::LEFT_BOTTOM,
            &format!("{lo:.1}"),
            t.sublabel * s,
            SUBLABEL_GRAY,
        );
    }
    // X labels from the time range.
    let range_label = match w.chart_time_range {
        Some(layout::ChartTimeRange::H1) => "-1h",
        Some(layout::ChartTimeRange::H6) => "-6h",
        Some(layout::ChartTimeRange::D7) => "-7d",
        _ => "-24h",
    };
    text_mono(
        p,
        Pos2::new(plot.min.x, body.max.y - 2.0 * s),
        Align2::LEFT_BOTTOM,
        range_label,
        t.sublabel * s,
        SUBLABEL_GRAY,
    );
    text_mono(
        p,
        Pos2::new(plot.max.x, body.max.y - 2.0 * s),
        Align2::RIGHT_BOTTOM,
        "NOW",
        t.sublabel * s,
        SUBLABEL_GRAY,
    );
    for (color, values, dimmed) in plotted {
        if values.len() < 2 {
            continue;
        }
        let pts: Vec<Pos2> = values
            .iter()
            .enumerate()
            .map(|(i, v)| map(i, values.len(), *v))
            .collect();
        if show_area {
            let mut area = pts.clone();
            area.push(Pos2::new(plot.max.x, plot.max.y));
            area.push(Pos2::new(plot.min.x, plot.max.y));
            path_fill(p, area, alpha(color, if dimmed { 0.05 } else { 0.15 }));
        }
        let line_color = if dimmed { alpha(color, 0.35) } else { color };
        p.add(egui::Shape::line(
            pts,
            egui::Stroke::new((1.5 * s).max(1.0), line_color),
        ));
    }
}

// ---------------------------------------------------------------------------
// Power flow (Studio powerFlow.ts + PowerFlowWidget)
// ---------------------------------------------------------------------------

/// One fixed colour token per node kind, everywhere (powerFlow.ts).
fn kind_color(kind: PowerFlowNodeKind) -> ColorToken {
    match kind {
        PowerFlowNodeKind::Solar => ColorToken::Primary,
        PowerFlowNodeKind::Battery => ColorToken::Ice,
        PowerFlowNodeKind::Inverter => ColorToken::Info,
        PowerFlowNodeKind::Generator => ColorToken::Highlight,
        PowerFlowNodeKind::Load => ColorToken::Secondary,
        PowerFlowNodeKind::Grid => ColorToken::Muted,
    }
}

/// Second colour for the animated dashes (powerFlow.ts).
fn kind_alt_color(kind: PowerFlowNodeKind) -> ColorToken {
    match kind {
        PowerFlowNodeKind::Solar => ColorToken::Highlight,
        PowerFlowNodeKind::Battery => ColorToken::Info,
        PowerFlowNodeKind::Inverter => ColorToken::Ice,
        PowerFlowNodeKind::Generator => ColorToken::Primary,
        PowerFlowNodeKind::Load => ColorToken::Accent,
        PowerFlowNodeKind::Grid => ColorToken::Ice,
    }
}

const POWER_FLOW_IDLE_WATTS: f64 = 50.0;
const POWER_FLOW_REFERENCE_WATTS: f64 = 12000.0;

/// Edge pipe thickness: 3 px at rest, 9 px at reference power,
/// sub-linear (square root), plus the widget's flow-width extra.
fn flow_edge_width(watts: f64, extra: f64) -> f32 {
    (3.0 + extra.max(0.0) + 6.0 * (watts.max(0.0) / POWER_FLOW_REFERENCE_WATTS).sqrt().min(1.0)) as f32
}

/// Dash-animation cycle in seconds (0.6 s at reference power, up to
/// 1.5 s slow); idle flows do not animate.
fn flow_edge_duration(watts: f64) -> Option<f32> {
    if watts < POWER_FLOW_IDLE_WATTS {
        return None;
    }
    let t = (watts / POWER_FLOW_REFERENCE_WATTS).sqrt().min(1.0);
    Some((1.5 - 0.9 * t) as f32)
}

/// Dash pattern for a flow line of `width` px (powerFlow.ts): below
/// 6 px it stays 6/6; at 6 px and above the dash tracks the width
/// and the gap is twice the dash, so the animation stays visible.
fn flow_dash_pattern(width: f32) -> (f32, f32, f32) {
    let w = width.round().max(0.0);
    if w < 6.0 {
        (6.0, 6.0, 12.0)
    } else {
        (w, 2.0 * w, 3.0 * w)
    }
}

fn flow_arrow_size(width: f32) -> f32 {
    (14.0 + 3.0 * (width - 9.0).max(0.0)).round()
}

/// Format a power value for a node: below 1 kW whole watts, at/above
/// 1 kW two decimals (powerFlow.ts `formatPower`).
fn format_power(watts: f64) -> String {
    let w = watts.max(0.0);
    if w < 1000.0 {
        format!("{} W", w.round() as i64)
    } else {
        format!("{:.2} kW", w / 1000.0)
    }
}

/// Format a secondary value (e.g. today's kWh) with its unit.
fn format_secondary(value: Option<f64>, unit: Option<&str>) -> String {
    let Some(v) = value else {
        return String::new();
    };
    let num = if v.fract() == 0.0 {
        format!("{}", v as i64)
    } else {
        format!("{v:.1}")
    };
    match unit {
        Some(u) if !u.is_empty() => format!("{num} {u}"),
        _ => num,
    }
}

fn state_word(state: PowerFlowNodeState) -> &'static str {
    match state {
        PowerFlowNodeState::Active => "ACTIVE",
        PowerFlowNodeState::Idle => "IDLE",
        PowerFlowNodeState::Standby => "STANDBY",
        PowerFlowNodeState::Fault => "FAULT",
    }
}

/// Fit a "sublabel · STATE" line: the state word is never truncated.
fn fit_state_line(sublabel: Option<&str>, state: PowerFlowNodeState, max_w: f32, size: f32) -> String {
    let word = state_word(state);
    let Some(sub) = sublabel else {
        return word.to_string();
    };
    let full = format!("{sub} · {word}");
    if full.chars().count() as f32 * size * CHAR_W <= max_w {
        return full;
    }
    let budget = ((max_w - (word.chars().count() + 3) as f32 * size * CHAR_W) / (size * CHAR_W)) as usize;
    let budget = budget.saturating_sub(1);
    format!("{}… · {word}", sub.chars().take(budget).collect::<String>())
}

/// The RX-12K nameplate spec lines (powerFlow.ts — the only model
/// with specs; unknown models get none, never invented ones).
fn inverter_spec_lines(model: Option<&str>, sublabel: Option<&str>) -> Vec<String> {
    let key = model
        .or(sublabel)
        .unwrap_or("")
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>();
    if key.contains("rx12k") {
        vec![
            "OUT 11.4 kW · PV MAX 17.1 kW".to_string(),
            "BATT 228 A · 4 MPPT".to_string(),
        ]
    } else {
        Vec::new()
    }
}

/// Extra node height beyond the base box: inverter pictogram + spec
/// lines, solar string bars (powerFlow.ts).
fn node_extra_height(
    kind: PowerFlowNodeKind,
    model: Option<&str>,
    sublabel: Option<&str>,
    sublabel_size: f32,
    string_bars: usize,
) -> f32 {
    let mut extra = 0.0;
    if kind == PowerFlowNodeKind::Inverter {
        extra += 30.0 + 6.0;
        if !inverter_spec_lines(model, sublabel).is_empty() {
            extra += sublabel_size * 1.5 * 2.0 + 4.0;
        }
    }
    if kind == PowerFlowNodeKind::Solar && string_bars > 0 {
        extra += string_bars as f32 * 13.0 + 6.0;
    }
    extra
}

fn node_box_height(
    kind: PowerFlowNodeKind,
    model: Option<&str>,
    sublabel: Option<&str>,
    value_size: f32,
    sublabel_size: f32,
    string_bars: usize,
) -> f32 {
    let base = (24.0 + value_size * 1.15 + sublabel_size * 2.8 + 16.0).round();
    base + node_extra_height(kind, model, sublabel, sublabel_size, string_bars)
}

struct PlacedNode {
    node: PowerFlowNode,
    value_w: f64,
    secondary: String,
    state: PowerFlowNodeState,
    unavailable: bool,
    /// Explicit spec lines (power-node widgets); empty = derive from
    /// the model, exactly like the Studio.
    spec_lines: Vec<String>,
    rect: Rect,
}

/// Resolve the per-string solar graphs from the live snapshot
/// (`inverters[0].mppts[*].power_w`; count = MPPT count, else 4).
/// Stale/unavailable → Nones, so the bars show `—`.
fn solar_strings(ctx: &Ctx, w: &Widget) -> Vec<Option<f64>> {
    let enabled = w.string_graphs.unwrap_or(true);
    let hidden: Vec<u32> = w.hidden_strings.clone().unwrap_or_default();
    let count = ctx
        .data
        .snapshot
        .and_then(|s| layout::resolve_path(s, "inverters[0].mppts"))
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .filter(|n| *n > 0)
        .unwrap_or(4);
    (0..count)
        .map(|i| {
            if !enabled || hidden.contains(&(i as u32)) || !ctx.data.fresh {
                return None;
            }
            ctx.data
                .snapshot
                .and_then(|s| layout::resolve_path(s, &format!("inverters[0].mppts[{i}].power_w")))
                .and_then(|v| v.as_f64())
        })
        .collect()
}

fn draw_power_flow(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    let value_size = t.value * s;
    let sublabel_size = t.sublabel * s;
    let label_size = t.label * s;
    let nodes = w.nodes.as_deref().unwrap_or(&[]);
    let edges = w.edges.as_deref().unwrap_or(&[]);
    let strings = solar_strings(ctx, w);
    // Box height counts every visible string row (Studio:
    // `solarStringBars` = visible, non-hidden strings). Stale rows
    // render `—` inside the box; counting only live values would
    // shrink the solar box when the snapshot goes stale.
    let visible_strings = if w.string_graphs.unwrap_or(true) {
        strings
            .len()
            .saturating_sub(w.hidden_strings.as_deref().unwrap_or(&[]).len())
    } else {
        0
    };

    // Effective nodes: live bindings replace values; a percent-bound
    // battery node resolves into its SoC secondary; a threshold
    // breach renders the node as a fault; unavailable → `—` and 0 W
    // into the flow math so edges dim instead of freezing.
    let mut placed: Vec<PlacedNode> = Vec::new();
    let box_w = ((rect.width() * 0.27).round().clamp(140.0 * s, 230.0 * s)).min(rect.width() - 4.0 * s);
    for node in nodes {
        let live = node
            .binding
            .as_ref()
            .map(|b| ctx.live(Some(&b.as_binding())));
        let (mut value_w, mut secondary, mut state, mut unavailable) =
            (node.value, format_secondary(node.secondary_value, node.secondary_unit.as_deref()), node.state, false);
        if let Some(lv) = &live {
            if lv.unavailable {
                value_w = 0.0;
                unavailable = true;
            } else {
                let is_percent = node.binding.as_ref().map(|b| {
                    let bb = b.as_binding();
                    bb.format == Some(BindingFormat::Percent)
                }).unwrap_or(false);
                if lv.status == BindingStatus::Alert {
                    state = PowerFlowNodeState::Fault;
                }
                if node.kind == PowerFlowNodeKind::Battery && is_percent {
                    if let Some(d) = lv.numeric {
                        secondary = format_secondary(Some(d), Some("%"));
                    }
                } else if let Some(raw) = lv.raw_numeric {
                    value_w = raw;
                }
            }
        }
        let string_bars = if node.kind == PowerFlowNodeKind::Solar {
            visible_strings
        } else {
            0
        };
        let box_h = node_box_height(
            node.kind,
            node.model.as_deref(),
            node.sublabel.as_deref(),
            value_size,
            sublabel_size,
            string_bars,
        );
        let cx = (node.x as f32 * rect.width())
            .clamp(box_w / 2.0 + 2.0 * s, rect.width() - box_w / 2.0 - 2.0 * s)
            + rect.min.x;
        let cy = (node.y as f32 * rect.height())
            .clamp(box_h / 2.0 + 2.0 * s, rect.height() - box_h / 2.0 - 2.0 * s)
            + rect.min.y;
        placed.push(PlacedNode {
            node: node.clone(),
            value_w,
            secondary,
            state,
            unavailable,
            spec_lines: Vec::new(),
            rect: Rect::from_center_size(Pos2::new(cx, cy), Vec2::new(box_w, box_h)),
        });
    }

    // Edges under the nodes: orthogonal L-shaped routes between the
    // facing sides, animated dashes in the kind colour + alt colour.
    for edge in edges {
        let Some(a) = placed.iter().find(|n| n.node.id == edge.from) else {
            continue;
        };
        let Some(b) = placed.iter().find(|n| n.node.id == edge.to) else {
            continue;
        };
        draw_power_edge(p, ctx, w, edge, a, b);
    }
    for pn in &placed {
        draw_power_node(p, ctx, w, pn, &strings, value_size, sublabel_size, label_size);
    }
    // Edge labels on top.
    for edge in edges {
        let Some(a) = placed.iter().find(|n| n.node.id == edge.from) else {
            continue;
        };
        let Some(b) = placed.iter().find(|n| n.node.id == edge.to) else {
            continue;
        };
        if let Some(label) = &edge.label {
            let mid = route_midpoint(a, b);
            let bg = Rect::from_center_size(
                Pos2::new(mid.x, mid.y - 8.0 * s),
                Vec2::new(label.chars().count() as f32 * sublabel_size * CHAR_W + 10.0 * s, sublabel_size + 4.0 * s),
            );
            p.rect_filled(bg, 2.0 * s, alpha(ctx.pal.background, 0.85));
            text_mono(p, bg.center(), Align2::CENTER_CENTER, label, sublabel_size, ctx.pal.text_on_dark);
        }
    }
}

fn route_midpoint(a: &PlacedNode, b: &PlacedNode) -> Pos2 {
    Pos2::new(
        (a.rect.center().x + b.rect.center().x) / 2.0,
        (a.rect.center().y + b.rect.center().y) / 2.0,
    )
}

/// Orthogonal route between two node boxes: the dominant axis picks
/// the facing sides (Studio `layoutPowerFlow`); straight when the
/// anchors line up, else an L/Z route through the midpoint.
fn route_points(a: &PlacedNode, b: &PlacedNode) -> (Vec<Pos2>, Pos2, Pos2) {
    let dx = b.rect.center().x - a.rect.center().x;
    let dy = b.rect.center().y - a.rect.center().y;
    let horizontal_first = dx.abs() >= dy.abs();
    let (start, end) = if horizontal_first {
        if dx >= 0.0 {
            (
                Pos2::new(a.rect.max.x, a.rect.center().y),
                Pos2::new(b.rect.min.x, b.rect.center().y),
            )
        } else {
            (
                Pos2::new(a.rect.min.x, a.rect.center().y),
                Pos2::new(b.rect.max.x, b.rect.center().y),
            )
        }
    } else if dy >= 0.0 {
        (
            Pos2::new(a.rect.center().x, a.rect.max.y),
            Pos2::new(b.rect.center().x, b.rect.min.y),
        )
    } else {
        (
            Pos2::new(a.rect.center().x, a.rect.min.y),
            Pos2::new(b.rect.center().x, b.rect.max.y),
        )
    };
    let mut pts = vec![start];
    if horizontal_first {
        if (start.y - end.y).abs() > 1.0 {
            let mid_x = (start.x + end.x) / 2.0;
            pts.push(Pos2::new(mid_x, start.y));
            pts.push(Pos2::new(mid_x, end.y));
        }
    } else if (start.x - end.x).abs() > 1.0 {
        let mid_y = (start.y + end.y) / 2.0;
        pts.push(Pos2::new(start.x, mid_y));
        pts.push(Pos2::new(end.x, mid_y));
    }
    pts.push(end);
    (pts, start, end)
}

/// Draw a dashed polyline: sample the path in small steps and emit
/// dash runs as short line segments, marching by `offset` (the
/// animation phase, in px along the path).
fn draw_dashed_polyline(
    p: &Painter,
    pts: &[Pos2],
    width: f32,
    color: Color32,
    dash: f32,
    gap: f32,
    offset: f32,
) {
    if pts.len() < 2 || width <= 0.0 {
        return;
    }
    let period = dash + gap;
    let step = 2.0f32.max(width / 2.0);
    let flush = |p: &Painter, run: &mut Vec<Pos2>| {
        if run.len() >= 2 {
            p.add(egui::Shape::line(
                std::mem::take(run),
                egui::Stroke::new(width, color),
            ));
        } else {
            run.clear();
        }
    };
    let mut phase = offset.rem_euclid(period);
    let mut run: Vec<Pos2> = Vec::new();
    let mut prev = pts[0];
    run.push(prev);
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let len = (b - a).length();
        if len <= 0.0 {
            continue;
        }
        let dir = (b - a) / len;
        let mut t = 0.0f32;
        while t < len {
            let adv = step.min(len - t);
            let next = a + dir * (t + adv);
            if phase < dash {
                if run.is_empty() {
                    run.push(prev);
                }
                run.push(next);
            } else if !run.is_empty() {
                flush(p, &mut run);
            }
            phase += adv;
            if phase >= period {
                phase -= period;
            }
            prev = next;
            t += adv;
        }
    }
    flush(p, &mut run);
}

fn draw_power_edge(
    p: &Painter,
    ctx: &Ctx,
    w: &Widget,
    edge: &layout::PowerFlowEdge,
    a: &PlacedNode,
    b: &PlacedNode,
) {
    let s = ctx.s;
    let watts = a.value_w.max(0.0);
    let idle = watts < POWER_FLOW_IDLE_WATTS;
    let width = flow_edge_width(watts, w.flow_width_extra.unwrap_or(0.0) as f64) * s;
    let kind = a.node.kind;
    let color = ctx.token(kind_color(kind));
    let alt = ctx.token(kind_alt_color(kind));
    let (pts, _start, end) = route_points(a, b);
    let animated = w.animated.unwrap_or(true)
        && edge.animated.unwrap_or(true)
        && !idle
        && flow_edge_duration(watts).is_some();
    let alternate = w.flow_alternate_colors.unwrap_or(true);
    let opacity = if idle { 0.35 } else { 1.0 };
    // Solid base line in the kind colour.
    if pts.len() >= 2 {
        p.add(egui::Shape::line(
            pts.clone(),
            egui::Stroke::new(width, alpha(color, opacity)),
        ));
    }
    if animated {
        let duration = flow_edge_duration(watts).unwrap();
        let (dash, gap, period) = flow_dash_pattern(width);
        let offset = (ctx.data.time / duration * period).rem_euclid(period);
        if alternate {
            draw_dashed_polyline(p, &pts, width, alpha(alt, opacity), dash, gap, offset);
        } else {
            draw_dashed_polyline(p, &pts, width, alpha(color, opacity), dash, gap, offset);
        }
    }
    // Arrowhead at the end (default on).
    if w.flow_show_arrow.unwrap_or(true) && pts.len() >= 2 {
        let size = flow_arrow_size(width);
        let n = pts.len();
        let dir = (pts[n - 1] - pts[n - 2]).normalized();
        let tip = end;
        let base = tip - dir * size;
        let perp = Vec2::new(-dir.y, dir.x) * (size * 0.5);
        path_fill(
            p,
            vec![tip, base + perp, base - perp],
            alpha(color, opacity),
        );
    }
}

fn draw_power_node(
    p: &Painter,
    ctx: &Ctx,
    w: &Widget,
    pn: &PlacedNode,
    strings: &[Option<f64>],
    value_size: f32,
    sublabel_size: f32,
    label_size: f32,
) {
    let s = ctx.s;
    let node = &pn.node;
    let rect = pn.rect;
    let kind_c = ctx.token(kind_color(node.kind));
    let fault = pn.state == PowerFlowNodeState::Fault;
    let border = if fault { ctx.pal.alert } else { kind_c };
    let header_h = 24.0 * s;
    let dim = if node.state == PowerFlowNodeState::Idle { 0.7 } else { 1.0 };
    let fill = alpha(PANEL_BG, dim);
    let border_c = alpha(border, dim);
    path_fill(p, rr_path(rect, 10.0 * s, 10.0 * s, 10.0 * s, 10.0 * s), fill);
    p.rect_stroke(rect, 10.0 * s, egui::Stroke::new((2.0 * s).max(1.0), border_c), egui::StrokeKind::Middle);
    // Header strip in the kind colour, label in text-on-block.
    let header = Rect::from_min_size(rect.min, Vec2::new(rect.width(), header_h));
    header_strip(p, header, 10.0 * s, alpha(border, dim));
    text_bold(
        p,
        Pos2::new(rect.min.x + 8.0 * s, header.center().y),
        Align2::LEFT_CENTER,
        &truncate(&node.label, rect.width() - 16.0 * s, label_size),
        label_size,
        alpha(ctx.pal.text_on_block, dim),
    );
    let mut y = rect.min.y + header_h;
    // Inverter pictogram (wall-mount box + display + LEDs).
    if node.kind == PowerFlowNodeKind::Inverter {
        let icon_w = 44.0 * s;
        let icon_h = 26.0 * s;
        let icon = Rect::from_min_size(
            Pos2::new(rect.center().x - icon_w / 2.0, y + 3.0 * s),
            Vec2::new(icon_w, icon_h),
        );
        p.rect_stroke(icon, 3.0 * s, egui::Stroke::new((1.5 * s).max(1.0), alpha(kind_c, dim)), egui::StrokeKind::Middle);
        p.rect_filled(
            Rect::from_center_size(
                Pos2::new(icon.center().x, icon.min.y + 7.5 * s),
                Vec2::new(16.0 * s, 7.0 * s),
            ),
            1.0 * s,
            alpha(kind_c, dim * 0.3),
        );
        y += 30.0 * s + 6.0 * s;
    }
    // Big value. The Studio's `valueY` is an SVG *baseline*
    // (`contentY + value*0.95`); egui anchors CENTER_TOP, so the
    // value's top sits at the cursor and its line occupies
    // `value_size * 1.15` — the old code added the 0.95 offset on top
    // of a TOP anchor, pushing the value into the secondary line.
    let value_text = if pn.unavailable {
        "—".to_string()
    } else {
        format_power(pn.value_w)
    };
    text_bold(
        p,
        Pos2::new(rect.center().x, y),
        Align2::CENTER_TOP,
        &value_text,
        value_size,
        alpha(if fault { ctx.pal.alert } else { kind_c }, dim),
    );
    let mut after = y + value_size * 1.15;
    if !pn.secondary.is_empty() {
        text_mono(
            p,
            Pos2::new(rect.center().x, after),
            Align2::CENTER_TOP,
            &pn.secondary,
            sublabel_size,
            alpha(ctx.pal.text_on_dark, dim),
        );
        after += sublabel_size * 1.5;
    }
    for line in if pn.spec_lines.is_empty() {
        inverter_spec_lines(node.model.as_deref(), node.sublabel.as_deref())
    } else {
        pn.spec_lines.clone()
    } {
        text_mono(
            p,
            Pos2::new(rect.center().x, after),
            Align2::CENTER_TOP,
            &line,
            sublabel_size,
            alpha(ctx.pal.text_on_dark, dim),
        );
        after += sublabel_size * 1.5;
    }
    // Solar string bars.
    if node.kind == PowerFlowNodeKind::Solar {
        let visible: Vec<(usize, Option<f64>)> = strings
            .iter()
            .enumerate()
            .filter(|(i, _)| {
                !(w.hidden_strings.as_deref().unwrap_or(&[]).contains(&(*i as u32)))
                    && w.string_graphs.unwrap_or(true)
            })
            .map(|(i, v)| (i, *v))
            .collect();
        let string_max = visible
            .iter()
            .filter_map(|(_, v)| *v)
            .fold(0.0f64, f64::max);
        let mut row_y = after + 4.0 * s;
        for (i, v) in &visible {
            let track_x = rect.min.x + 34.0 * s;
            let track_w = (rect.width() - 34.0 * s - 62.0 * s).max(0.0);
            text_mono(
                p,
                Pos2::new(rect.min.x + 8.0 * s, row_y + 10.0 * s),
                Align2::LEFT_CENTER,
                &format!("S{}", i + 1),
                10.0 * s,
                alpha(ctx.pal.text_on_dark, dim),
            );
            let track = Rect::from_min_size(
                Pos2::new(track_x, row_y + 3.0 * s),
                Vec2::new(track_w, 5.0 * s),
            );
            p.rect_filled(track, 2.5 * s, alpha(Color32::WHITE, 0.08 * dim));
            if let Some(v) = v {
                if string_max > 0.0 {
                    let fill_w = track_w * (*v as f32 / string_max as f32);
                    p.rect_filled(
                        Rect::from_min_size(track.min, Vec2::new(fill_w, 5.0 * s)),
                        2.5 * s,
                        alpha(kind_c, dim),
                    );
                }
            }
            text_mono(
                p,
                Pos2::new(rect.max.x - 8.0 * s, row_y + 10.0 * s),
                Align2::RIGHT_CENTER,
                &match v {
                    Some(v) => format_power(*v),
                    None => "—".to_string(),
                },
                10.0 * s,
                alpha(ctx.pal.text_on_dark, dim),
            );
            row_y += 13.0 * s;
        }
    }
    // State line pinned to the bottom.
    text(
        p,
        Pos2::new(rect.center().x, rect.max.y - 8.0 * s),
        Align2::CENTER_BOTTOM,
        &fit_state_line(node.sublabel.as_deref(), pn.state, rect.width() - 16.0 * s, (sublabel_size - 2.0 * s).max(9.0 * s)),
        (sublabel_size - 2.0 * s).max(9.0 * s),
        alpha(
            if fault { ctx.pal.alert } else { ctx.pal.text_on_dark },
            dim,
        ),
    );
}

/// A standalone power node: the same box as a diagram node, centred
/// in its own cell (power-node widget; none in the shipped layouts).
fn draw_power_node_widget(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    let kind = w.power_node_kind.unwrap_or(PowerFlowNodeKind::Load);
    let state = w.power_node_state.unwrap_or(PowerFlowNodeState::Active);
    let live = ctx.live(w.binding.as_ref());
    let value_w = if live.unavailable {
        0.0
    } else {
        live.raw_numeric.unwrap_or(w.value.unwrap_or(0.0))
    };
    let secondary = format_secondary(
        w.power_node_secondary_value.or_else(|| {
            if live.unavailable { None } else { None }
        }),
        w.power_node_secondary_unit.as_deref(),
    );
    let spec = w
        .power_node_spec_lines
        .clone()
        .unwrap_or_else(|| inverter_spec_lines(w.power_node_model.as_deref(), w.sublabel.as_deref()));
    let node = PowerFlowNode {
        id: w.id.clone(),
        label: w.label.clone(),
        sublabel: w.sublabel.clone(),
        kind,
        value: w.value.unwrap_or(0.0),
        unit: w.unit.clone(),
        secondary_value: w.power_node_secondary_value,
        secondary_unit: w.power_node_secondary_unit.clone(),
        state,
        binding: w.binding.clone().map(layout::NodeBinding::Structured),
        model: w.power_node_model.clone(),
        x: 0.5,
        y: 0.5,
    };
    let pn = PlacedNode {
        node,
        value_w,
        secondary,
        state: if live.status == BindingStatus::Alert {
            PowerFlowNodeState::Fault
        } else {
            state
        },
        unavailable: live.unavailable,
        spec_lines: spec,
        rect,
    };
    let strings: Vec<Option<f64>> = if w.power_node_show_strings.unwrap_or(kind == PowerFlowNodeKind::Solar) {
        solar_strings(ctx, w)
    } else {
        Vec::new()
    };
    draw_power_node(p, ctx, w, &pn, &strings, t.value * s, t.sublabel * s, t.label * s);
}

// ---------------------------------------------------------------------------
// Alert symbol (Studio alertSymbol.ts + alertBand.ts)
// ---------------------------------------------------------------------------

/// Condition preset colours: lead (flash) + trail (resting).
fn alert_preset(condition: AlertCondition) -> (Color32, Color32, &'static str) {
    match condition {
        AlertCondition::Red => (
            Color32::from_rgb(0xff, 0xb3, 0x99),
            Color32::from_rgb(0xcc, 0x00, 0x00),
            "CONDITION: RED",
        ),
        AlertCondition::Yellow => (
            Color32::from_rgb(0xf5, 0xf5, 0xdc),
            Color32::from_rgb(0xff, 0xcc, 0x00),
            "CONDITION: YELLOW",
        ),
        AlertCondition::Blue => (
            Color32::from_rgb(0x93, 0xe1, 0xff),
            Color32::from_rgb(0x00, 0x00, 0xff),
            "CONDITION: BLUE",
        ),
        AlertCondition::Green => (
            Color32::from_rgb(0xb8, 0xe0, 0xc1),
            Color32::from_rgb(0x33, 0xcc, 0x99),
            "CONDITION: GREEN",
        ),
        AlertCondition::Gray => (
            Color32::from_rgb(0xdf, 0xe1, 0xe8),
            Color32::from_rgb(0x6d, 0x74, 0x8c),
            "CONDITION: GRAY",
        ),
        AlertCondition::Black => (
            Color32::from_rgb(0x73, 0x73, 0x73),
            Color32::from_rgb(0x00, 0x00, 0x00),
            "CONDITION: BLACK",
        ),
    }
}

fn alert_condition_for_mode(mode: AlertMode) -> AlertCondition {
    match mode {
        AlertMode::Red => AlertCondition::Red,
        AlertMode::Yellow => AlertCondition::Yellow,
        AlertMode::Blue => AlertCondition::Blue,
        AlertMode::Green => AlertCondition::Green,
        AlertMode::Gray => AlertCondition::Gray,
        AlertMode::Black => AlertCondition::Black,
    }
}

fn draw_alert_symbol(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    // Live condition wins over the layout's static one: a fault never
    // shows a green band. With no live data yet, the layout condition
    // stands (it is the demo state).
    let live_condition = if ctx.data.snapshot.is_some() {
        Some(alert_condition_for_mode(ctx.data.alert_mode))
    } else {
        None
    };
    let condition = live_condition.unwrap_or_else(|| w.alert_condition.unwrap_or(AlertCondition::Red));
    let (lead, trail, preset_sub) = alert_preset(condition);
    let alert_text = w.alert_text.clone().unwrap_or_else(|| "ALERT".to_string());
    let sub_text = w.sub_text.clone().unwrap_or_else(|| preset_sub.to_string());
    let animated = w.animated.unwrap_or(true);
    let cycle_ms = 2000.0 / w.alert_speed.unwrap_or(1.0) as f32;
    let caption_h = if w.label.is_empty() {
        0.0
    } else {
        (t.sublabel * s * 1.6 + 4.0 * s).round()
    };
    if !w.label.is_empty() {
        text_bold(
            p,
            Pos2::new(rect.center().x, rect.max.y - caption_h / 2.0),
            Align2::CENTER_CENTER,
            &truncate(&w.label, rect.width() - 8.0 * s, t.sublabel * s),
            t.sublabel * s,
            ctx.token(w.color),
        );
    }
    let area = Rect::from_min_max(rect.min, Pos2::new(rect.max.x, rect.max.y - caption_h));
    if w.alert_display.unwrap_or(AlertDisplay::Symbol) == AlertDisplay::Band {
        draw_alert_band(p, ctx, w, area, lead, trail, &alert_text, &sub_text, animated, cycle_ms);
    } else {
        draw_alert_emblem(p, ctx, area, lead, trail, &alert_text, &sub_text, animated, cycle_ms, t);
    }
}

/// Band display (Studio alertBand.ts): dashes 8 px wide on a 20 px
/// pitch running outward from a centred emblem; the flash travels
/// outward on the 2000 ms cycle, swelling the dash as it passes
/// (`sweep`), or only the colour travels (`crawl`). The emblem is a
/// simplified rounded panel with the alert texts — the Studio's
/// starfleet-emblem SVG is not reproduced here.
fn draw_alert_band(
    p: &Painter,
    ctx: &Ctx,
    w: &Widget,
    area: Rect,
    lead: Color32,
    trail: Color32,
    alert_text: &str,
    sub_text: &str,
    animated: bool,
    cycle_ms: f32,
) {
    let s = ctx.s;
    let t = typo(w);
    let row_h = area.height();
    let single_row_h = 44.0 * s; // one grid row, like a 1-row pill button
    let dash_h = single_row_h.min(row_h);
    let dash_y = area.min.y + (row_h - dash_h) / 2.0;
    let is_crawl = w.alert_band_style == Some(AlertBandStyle::Crawl);
    let grow = if is_crawl {
        1.0
    } else {
        // Capped so the swollen dash still fits the band (in a 1-row
        // band the dash already fills it, so the effective grow is 1).
        let g = w.alert_band_grow.unwrap_or(2.0) as f32;
        (row_h / dash_h).min(g).max(1.0)
    };
    // Emblem: centred, ~3× the dash height wide.
    let emblem_w = (dash_h * 3.0).min(area.width() * 0.4);
    let emblem_h = dash_h * 1.6;
    let emblem_x = area.center().x - emblem_w / 2.0;
    let emblem_y = area.center().y - emblem_h / 2.0;
    let dash_w = 8.0 * s;
    let pitch = 20.0 * s;
    let pad = 8.0 * s;
    // Dashes per side.
    let mut dashes: Vec<(f32, usize)> = Vec::new(); // (x, index from emblem)
    let mut i = 0;
    loop {
        let x = emblem_x - pad - dash_w - i as f32 * pitch;
        if x < area.min.x {
            break;
        }
        dashes.push((x, i));
        i += 1;
    }
    let per_side = i;
    for j in 0..per_side {
        let x = emblem_x + emblem_w + pad + j as f32 * pitch;
        if x + dash_w > area.max.x {
            break;
        }
        dashes.push((x, j));
    }
    let cycle_s = cycle_ms / 1000.0;
    for (x, idx) in dashes {
        // The flash crosses the whole side in one cycle: the dash
        // nearest the emblem flashes first.
        let delay = if per_side > 0 {
            idx as f32 / per_side as f32 * cycle_s
        } else {
            0.0
        };
        let phase = if animated {
            ((ctx.data.time - delay).rem_euclid(cycle_s)) / cycle_s
        } else {
            1.0
        };
        // Flash is a short pulse at the start of the dash's phase.
        let flash = if phase < 0.25 { 1.0 - phase / 0.25 } else { 0.0 };
        let h = dash_h * (1.0 + (grow - 1.0) * flash);
        let y = dash_y + (dash_h - h) / 2.0;
        let c = if flash > 0.0 {
            Color32::from_rgb(
                (trail.r() as f32 + (lead.r() as f32 - trail.r() as f32) * flash) as u8,
                (trail.g() as f32 + (lead.g() as f32 - trail.g() as f32) * flash) as u8,
                (trail.b() as f32 + (lead.b() as f32 - trail.b() as f32) * flash) as u8,
            )
        } else {
            trail
        };
        p.rect_filled(
            Rect::from_min_size(Pos2::new(x, y), Vec2::new(dash_w, h)),
            2.0 * s,
            c,
        );
    }
    // Emblem panel with the alert texts.
    let emblem = Rect::from_min_size(Pos2::new(emblem_x, emblem_y), Vec2::new(emblem_w, emblem_h));
    path_fill(
        p,
        rr_path(emblem, 8.0 * s, 8.0 * s, 8.0 * s, 8.0 * s),
        alpha(trail, 0.25),
    );
    p.rect_stroke(emblem, 8.0 * s, egui::Stroke::new((2.0 * s).max(1.0), trail), egui::StrokeKind::Middle);
    let alert_size = (t.label * s).min(emblem_w / (alert_text.chars().count() as f32 * CHAR_W + 0.5));
    text_bold(
        p,
        Pos2::new(emblem.center().x, emblem.center().y - 2.0 * s),
        Align2::CENTER_BOTTOM,
        alert_text,
        alert_size.max(8.0 * s),
        lead,
    );
    text(
        p,
        Pos2::new(emblem.center().x, emblem.center().y + 2.0 * s),
        Align2::CENTER_TOP,
        sub_text,
        (t.sublabel * s * 0.8).max(7.0 * s),
        ctx.pal.text_on_dark,
    );
}

/// Symbol display: a shield-ish rounded panel with the alert texts
/// and a travelling sweep highlight (simplified from the Studio's
/// emblem SVG — same colours, same cycle).
fn draw_alert_emblem(
    p: &Painter,
    ctx: &Ctx,
    area: Rect,
    lead: Color32,
    trail: Color32,
    alert_text: &str,
    sub_text: &str,
    animated: bool,
    cycle_ms: f32,
    t: Typo,
) {
    let s = ctx.s;
    let w = area.width().min(area.height() * 1.6);
    let emblem = Rect::from_center_size(area.center(), Vec2::new(w, area.height().min(w * 0.75)));
    path_fill(
        p,
        rr_path(emblem, 14.0 * s, 14.0 * s, 14.0 * s, 14.0 * s),
        alpha(trail, 0.2),
    );
    p.rect_stroke(emblem, 14.0 * s, egui::Stroke::new((3.0 * s).max(1.0), trail), egui::StrokeKind::Middle);
    if animated {
        // Sweep highlight travelling across the emblem on the cycle.
        let phase = (ctx.data.time / (cycle_ms / 1000.0)).rem_euclid(1.0);
        let x = emblem.min.x + phase * emblem.width();
        p.rect_filled(
            Rect::from_min_size(Pos2::new(x - 6.0 * s, emblem.min.y), Vec2::new(12.0 * s, emblem.height())),
            0.0,
            alpha(lead, 0.35),
        );
    }
    let alert_size = (t.label * s * 1.4).min(emblem.width() / (alert_text.chars().count() as f32 * CHAR_W + 0.5));
    text_bold(
        p,
        Pos2::new(emblem.center().x, emblem.center().y - 2.0 * s),
        Align2::CENTER_BOTTOM,
        alert_text,
        alert_size.max(10.0 * s),
        lead,
    );
    text(
        p,
        Pos2::new(emblem.center().x, emblem.center().y + 2.0 * s),
        Align2::CENTER_TOP,
        sub_text,
        t.sublabel * s,
        ctx.pal.text_on_dark,
    );
}

// ---------------------------------------------------------------------------
// Group, text blocks, clock, bullet list, flow-line overlay
// ---------------------------------------------------------------------------

/// Group frame: only when the group opts in (`showFrameInPreview`,
/// default off — the frame is an editing aid). The frame is derived
/// from the children's bounding box.
fn draw_group(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect, doc: &LayoutDoc) {
    if !w.show_frame_in_preview.unwrap_or(false) {
        return;
    }
    let s = ctx.s;
    let primary = ctx.token(w.color);
    let mut frame = rect;
    if let Some(children) = &w.group_children {
        let mut min: Option<Pos2> = None;
        let mut max: Option<Pos2> = None;
        for child in children {
            if let Some(cw) = doc.widget(child) {
                let r = ctx.geom.widget_rect(cw);
                let r = (ctx.map)(r);
                min = Some(match min {
                    Some(m) => Pos2::new(m.x.min(r.min.x), m.y.min(r.min.y)),
                    None => r.min,
                });
                max = Some(match max {
                    Some(m) => Pos2::new(m.x.max(r.max.x), m.y.max(r.max.y)),
                    None => r.max,
                });
            }
        }
        if let (Some(a), Some(b)) = (min, max) {
            frame = Rect::from_min_max(a - Vec2::new(6.0 * s, 6.0 * s), b + Vec2::new(6.0 * s, 6.0 * s));
        }
    }
    p.rect_stroke(
        frame,
        10.0 * s,
        egui::Stroke::new((2.0 * s).max(1.0), primary),
        egui::StrokeKind::Middle,
    );
    let label = format!(
        "{} · {}",
        if w.label.is_empty() { "GROUP" } else { &w.label },
        w.group_children.as_ref().map(|c| c.len()).unwrap_or(0)
    );
    let label_size = (14.0 * s).max(11.0 * s);
    let lw = label.chars().count() as f32 * label_size * CHAR_W + 16.0 * s;
    let tab = Rect::from_min_size(
        Pos2::new(frame.min.x + 12.0 * s, frame.min.y - 11.0 * s),
        Vec2::new(lw, 22.0 * s),
    );
    p.rect_filled(tab, 4.0 * s, ctx.pal.background);
    p.rect_stroke(tab, 4.0 * s, egui::Stroke::new(1.0 * s, primary), egui::StrokeKind::Middle);
    text_bold(p, tab.center(), Align2::CENTER_CENTER, &label, label_size, primary);
}

/// Heading / blockquote: label + body text.
fn draw_text_block(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    let primary = ctx.token(w.color);
    if !w.label.is_empty() {
        text_bold(
            p,
            Pos2::new(rect.min.x, rect.min.y + 4.0 * s),
            Align2::LEFT_TOP,
            &w.label,
            t.label * s,
            primary,
        );
    }
    if let Some(body) = &w.body_text {
        text(
            p,
            Pos2::new(rect.min.x, rect.min.y + t.label * s + 10.0 * s),
            Align2::LEFT_TOP,
            body,
            t.value * s,
            ctx.pal.text_on_dark,
        );
    }
}

/// A live clock (HH:MM:SS).
fn draw_clock(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    if !w.label.is_empty() {
        text_bold(
            p,
            Pos2::new(rect.min.x, rect.min.y),
            Align2::LEFT_TOP,
            &w.label,
            t.label * s,
            ctx.token(w.color),
        );
    }
    text_mono(
        p,
        rect.center(),
        Align2::CENTER_CENTER,
        &ctx.data.clock,
        t.value * s,
        ctx.pal.text_on_dark,
    );
}

/// Bulleted list: oval pill bullets + text (Studio `bullet-list`).
fn draw_bullet_list(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    let mut y = rect.min.y + 4.0 * s;
    if !w.label.is_empty() {
        text_bold(
            p,
            Pos2::new(rect.min.x, y),
            Align2::LEFT_TOP,
            &w.label,
            t.label * s,
            ctx.token(w.color),
        );
        y += t.label * s + 8.0 * s;
    }
    let items = w.bullet_items.as_deref().unwrap_or(&[]);
    let row_h = if items.is_empty() {
        0.0
    } else {
        ((rect.max.y - y) / items.len() as f32).max(14.0 * s)
    };
    for item in items {
        let cy = y + row_h / 2.0;
        let bullet = Rect::from_center_size(
            Pos2::new(rect.min.x + 17.0 * s, cy),
            Vec2::new(34.0 * s, 18.0 * s),
        );
        p.rect_filled(bullet, 9.0 * s, ctx.token(item.color));
        text(
            p,
            Pos2::new(rect.min.x + 44.0 * s, cy),
            Align2::LEFT_CENTER,
            &item.text,
            t.label * s,
            ctx.pal.text_on_dark,
        );
        y += row_h;
    }
}

/// A standalone flow line: an overlay spanning its two endpoint
/// widgets (Studio mini-plan Phase 2). Drawn after the widgets, in
/// the source widget's colour, animated like a power-flow edge.
fn draw_flow_line(p: &Painter, ctx: &Ctx, doc: &LayoutDoc, w: &Widget) {
    let s = ctx.s;
    let Some(from_id) = &w.flow_line_from else { return };
    let Some(to_id) = &w.flow_line_to else { return };
    let Some(fw) = doc.widget(from_id) else { return };
    let Some(tw) = doc.widget(to_id) else { return };
    let from_rect = ctx.rect(fw);
    let to_rect = ctx.rect(tw);
    let face_point = |r: Rect, face: Option<Face>| -> Pos2 {
        match face {
            Some(Face::Top) => Pos2::new(r.center().x, r.min.y),
            Some(Face::Bottom) => Pos2::new(r.center().x, r.max.y),
            Some(Face::Left) => Pos2::new(r.min.x, r.center().y),
            Some(Face::Right) => Pos2::new(r.max.x, r.center().y),
            None => r.center(),
        }
    };
    let start = face_point(from_rect, w.flow_line_from_face);
    let end = face_point(to_rect, w.flow_line_to_face);
    let width = (3.0 + w.flow_line_width_extra.unwrap_or(0.0) as f32) * s;
    let color = w
        .flow_line_color
        .map(|t| ctx.token(t))
        .unwrap_or_else(|| ctx.token(fw.color));
    let alt = w
        .flow_line_alt_color
        .map(|t| ctx.token(t))
        .unwrap_or_else(|| ctx.token(ColorToken::Highlight));
    let pts = vec![start, end];
    p.add(egui::Shape::line(pts.clone(), egui::Stroke::new(width, color)));
    let duration = w.flow_line_duration.unwrap_or(1.0) as f32 / w.flow_line_speed.unwrap_or(1.0) as f32;
    let (dash, gap, period) = flow_dash_pattern(width);
    let offset = (ctx.data.time / duration.max(0.2) * period).rem_euclid(period);
    if w.flow_line_alternate_colors.unwrap_or(true) {
        draw_dashed_polyline(p, &pts, width, alt, dash, gap, offset);
    } else {
        draw_dashed_polyline(p, &pts, width, color, dash, gap, offset);
    }
    if w.flow_line_show_arrow.unwrap_or(true) {
        let size = flow_arrow_size(width);
        let dir = (end - start).normalized();
        let base = end - dir * size;
        let perp = Vec2::new(-dir.y, dir.x) * (size * 0.5);
        path_fill(p, vec![end, base + perp, base - perp], color);
    }
}
