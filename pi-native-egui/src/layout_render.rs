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
//! - Buttons / toggles / sliders in the layouts carry a `configPath`
//!   or `action` binding (Phase 4 #25, see `layout_controls`):
//!   toggles flip the config boolean, sliders stage a number, SAVE
//!   flushes the staged edits to the daemon (fetch-modify-save per
//!   config document), and GEN START/STOP/EXERCISE fire the AGS
//!   command — always two-tap safety-gated by the app, never a bare
//!   tap. A control with no binding still renders at its authored
//!   value and is reported in `DrawOutcome::notes`, never silently
//!   presented as working. The nav button-groups DO navigate (that is
//!   navigation, not a write), and the settings section lists open
//!   their subpage.
//! - The alert symbol follows the app's live alert mode (fault → red,
//!   grid down → yellow, else the layout's condition), so a fault
//!   never shows a green band.
//! - Typography has no hard minimum: widget sizes render as authored,
//!   shrinking to fit only where the Studio does (hero values,
//!   bar labels).

use crate::layout::{
    self, AlertBandStyle, AlertCondition, AlertDisplay, Binding, BindingFormat, BindingSource,
    BindingStatus, ColorToken, Face, GridGeom, ItemStatus, LayoutDoc, PowerFlowNode,
    PowerFlowNodeKind, PowerFlowNodeState, ThemePalette, Widget, WidgetType,
};
use crate::layout_controls::{self, ControlAction};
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
    /// Control actions the app must apply (staged edits, SAVE flush,
    /// safety-gated AGS / OTA commands — see `layout_controls`).
    pub controls: Vec<ControlAction>,
    /// Honest gaps: unsupported widget types, fallbacks taken, etc.
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayoutNav {
    None,
    View(crate::View),
    SettingsSubpage(String),
    SettingsMenu,
    /// Switch the device theme now and persist it (Settings →
    /// Appearance theme list / theme button).
    SetTheme(String),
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
    /// Alert history from GET /api/v1/alerts/events (newest first),
    /// if the app has fetched it; None means no daemon data, not an
    /// empty history.
    pub alerts: Option<&'a Value>,
    /// Config documents for control wiring (Phase 4 #25): GET
    /// /api/v1/config, /api/v1/offgrid/config,
    /// /api/v1/plugins/config. None means not loaded yet — wired
    /// controls then show their authored values, not live ones.
    pub app_config: Option<&'a Value>,
    pub offgrid_config: Option<&'a Value>,
    pub plugins_config: Option<&'a Value>,
    /// Staged (not yet saved) control edits, keyed by `configPath`.
    pub pending: &'a HashMap<String, Value>,
    /// AGS command currently armed for its confirming second tap
    /// (`Some("start")` etc.), if any — the button relabels itself.
    pub armed_ags: Option<&'a str>,
    /// Transient app notice to overlay at the bottom of the screen
    /// (e.g. "Saved."), if any.
    pub notice: Option<&'a str>,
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
    for (stem, _) in layout::SCREENS
        .iter()
        .chain(layout::SETTING_SUBPAGES.iter())
    {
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
        WidgetType::Slider | WidgetType::Toggle | WidgetType::Accordion => (14.0, 14.0, 12.0),
        WidgetType::Readout => (30.0, 12.0, 10.0),
        WidgetType::BarGraph => (11.0, 12.0, 9.0),
        WidgetType::Gauge => (22.0, 12.0, 8.0),
        WidgetType::Cascade => (11.0, 11.0, 10.0),
        WidgetType::StatusList => (11.0, 12.0, 11.0),
        WidgetType::PowerFlow | WidgetType::PowerNode | WidgetType::FlowLine => (30.0, 16.0, 14.0),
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
    FontId::new(
        size.max(6.0),
        FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into()),
    )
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

/// True rendered width of `s` in bold Antonio at `size` px, measured
/// from the loaded font (egui layout) — not the CHAR_W estimate, which
/// overstates digits and lowercase and shifts centred groups left.
fn measure_bold(p: &Painter, s: &str, size: f32) -> f32 {
    p.layout(
        s.to_string(),
        antonio_bold(size),
        Color32::WHITE,
        f32::INFINITY,
    )
    .size()
    .x
}

/// Width of a readout value + unit line at `value_size`, measured
/// from the loaded bold Antonio font (the unit renders at a fraction
/// of the value size, with a 4 px gap).
fn measure_line(
    p: &Painter,
    value: &str,
    unit: &str,
    value_size: f32,
    unit_frac: f32,
    s: f32,
) -> f32 {
    let vw = measure_bold(p, value, value_size);
    if unit.is_empty() {
        vw
    } else {
        vw + 4.0 * s + measure_bold(p, unit, value_size * unit_frac)
    }
}

/// Shrink `size` so a line measured at `total_w` fits `max_w` (width
/// scales linearly with font size); never below `min`.
fn fit_to_width(size: f32, total_w: f32, max_w: f32, min: f32) -> f32 {
    if total_w <= max_w || total_w <= 0.0 {
        size
    } else {
        (size * max_w / total_w).max(min)
    }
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
    arc(
        &mut pts,
        rect.min.x + nw,
        rect.min.y + nw,
        nw,
        PI,
        3.0 * PI / 2.0,
    );
    arc(
        &mut pts,
        rect.max.x - ne,
        rect.min.y + ne,
        ne,
        -PI / 2.0,
        0.0,
    );
    arc(
        &mut pts,
        rect.max.x - se,
        rect.max.y - se,
        se,
        0.0,
        PI / 2.0,
    );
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
    p.rect_stroke(
        rect,
        r,
        egui::Stroke::new((2.0 * s).max(1.0), primary),
        egui::StrokeKind::Middle,
    );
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

fn live_value(binding: Option<&Binding>, snapshot: Option<&Value>, fresh: bool) -> Live {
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
    let pal = device_theme_palette(&doc.config);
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
        controls: Vec::new(),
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
    // Transient notice overlay (save results, arming prompts).
    if let Some(notice) = data.notice {
        if !notice.is_empty() {
            let font = 13.0 * s;
            let w = notice.chars().count() as f32 * font * 0.55 + 28.0 * s;
            let h = 30.0 * s;
            let r = Rect::from_min_size(
                Pos2::new(avail.center().x - w / 2.0, avail.max.y - h - 10.0 * s),
                Vec2::new(w, h),
            );
            p.rect_filled(r, 8.0 * s, Color32::from_rgb(0x1A, 0x1A, 0x1A));
            p.rect_stroke(
                r,
                8.0 * s,
                egui::Stroke::new(1.0 * s, ctx.pal.primary),
                egui::StrokeKind::Middle,
            );
            text_bold(
                &p,
                r.center(),
                Align2::CENTER_CENTER,
                &truncate(notice, w - 20.0 * s, font),
                font,
                ctx.pal.text_on_dark,
            );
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
    /// The value a wired control should display: staged edit, then
    /// live config, then `None` (authored value). See
    /// `layout_controls::resolve_config_value`.
    fn config_value(&self, w: &Widget) -> Option<Value> {
        let path = w.config_path.as_ref()?;
        layout_controls::resolve_config_value(
            self.data.app_config,
            self.data.offgrid_config,
            self.data.plugins_config,
            self.data.pending,
            path,
        )
    }
    fn control_bool(&self, w: &Widget) -> Option<bool> {
        self.config_value(w).and_then(|v| v.as_bool())
    }
    fn control_num(&self, w: &Widget) -> Option<f64> {
        self.config_value(w).and_then(|v| v.as_f64())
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
    // Theme button (Settings → Appearance): the one layout button
    // that works without a config path — tapping cycles to the next
    // theme, and its label always names the live theme instead of
    // the baked "PICARD". Other buttons work through `action`
    // (Phase 4 #25); a button with no action stays inert and is
    // noted in the outcome.
    if w.id.as_str() == "ap-theme-button" {
        let cur = crate::lcars::theme();
        let all = crate::lcars::Theme::all();
        let next = all[(all.iter().position(|t| *t == cur).unwrap_or(0) + 1) % all.len()];
        let id = ui.id().with(w.id.as_str());
        let resp = ui.interact(rect, id, egui::Sense::click());
        if resp.clicked() {
            crate::sound::play(lcars::SoundEvent::CardTap);
            outcome.nav = LayoutNav::SetTheme(next.id().to_string());
        }
        let mut cycled = w.clone();
        cycled.label = format!("THEME: {} — TAP TO CHANGE", cur.label().to_uppercase());
        draw_button(p, ctx, &cycled, rect);
        return;
    }
    match w.widget_type {
        WidgetType::Elbow => draw_elbow(p, ctx, w, rect),
        WidgetType::Bar => draw_bar(p, ctx, w, rect),
        WidgetType::TextBar => draw_text_bar(p, ctx, w, rect),
        WidgetType::BarPanel => draw_bar_panel(p, ctx, w, rect),
        WidgetType::Cap => draw_cap(p, ctx, w, rect),
        WidgetType::Button => draw_wired_button(ui, p, ctx, w, rect, outcome, false),
        WidgetType::FlatsideButton => draw_wired_button(ui, p, ctx, w, rect, outcome, true),
        WidgetType::ButtonGroup => draw_button_group(ui, p, ctx, w, rect, outcome),
        WidgetType::Slider => draw_wired_slider(ui, p, ctx, w, rect, outcome),
        WidgetType::Toggle => draw_wired_toggle(ui, p, ctx, w, rect, outcome),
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
    path_fill(
        p,
        rr_path(rect, 10.0 * ctx.s, 10.0 * ctx.s, 10.0 * ctx.s, 10.0 * ctx.s),
        PANEL_BG,
    );
    p.rect_stroke(
        rect,
        10.0 * ctx.s,
        egui::Stroke::new(2.0 * ctx.s, primary),
        egui::StrokeKind::Middle,
    );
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

/// Points along a circular arc (inclusive of both ends), in screen
/// coords (y down). `n` scales with arc length so tight curves stay
/// smooth without flooding the path.
fn arc_points(cx: f32, cy: f32, r: f32, a0: f32, a1: f32) -> Vec<Pos2> {
    if r <= 0.0 {
        return Vec::new();
    }
    let span = (a1 - a0).abs();
    let n = ((r * span / 3.0).ceil() as usize).clamp(4, 64);
    (0..=n)
        .map(|i| {
            let a = a0 + (a1 - a0) * (i as f32 / n as f32);
            Pos2::new(cx + r * a.cos(), cy + r * a.sin())
        })
        .collect()
}

/// Signed area with epaint's `cw_signed_area` sign convention
/// (tessellator.rs): the tessellator reverses a filled path whose
/// area is negative, which also moves its vertex 0.
fn signed_area(pts: &[Pos2]) -> f32 {
    let mut area = 0.0f32;
    let mut prev = match pts.last() {
        Some(p) => *p,
        None => return 0.0,
    };
    for p in pts {
        area += prev.x * p.y - p.x * prev.y;
        prev = *p;
    }
    area
}

/// Give a piece the winding the tessellator wants (positive signed
/// area) without moving vertex 0: the tessellator fans a filled path
/// from vertex 0 and reverses the list when its winding is wrong, and
/// the fan hub matters — for the lens it must be the corner (below),
/// and for the tabbed bar it must be the outer corner, from which the
/// fan stays inside the piece. Reversing only the tail flips the
/// winding while keeping vertex 0.
fn with_preferred_winding(mut pts: Vec<Pos2>) -> Vec<Pos2> {
    if signed_area(&pts) < 0.0 {
        pts[1..].reverse();
    }
    pts
}

/// Overlap (points) between abutting same-colour elbow pieces. Each
/// fill is shrunk by half a feather-width from its boundary, so two
/// pieces that merely abut leave a ~75%-coverage seam line along
/// their shared edge; a 2 pt overlap makes the shared edge interior
/// to one piece, whose solid fill then covers the seam.
const ELBOW_SEAM_BLEED: f32 = 2.0;

/// True two-arc elbow as fan-safe pieces (Studio `buildElbowPaths`):
/// egui's `PathShape` fill is a triangle fan from vertex 0, which is
/// only correct for convex shapes — the single-polygon elbow is
/// concave at the inner corner, so the fan filled across the notch
/// and the inner curve rendered as a straight diagonal from the bar's
/// bottom edge to the pillar's bottom edge. The elbow is therefore
/// drawn as three pieces, each safe for a fan fill: the bar (a
/// rectangle with the rounded outer corner), the pillar below the
/// bar, and the fillet lens (fanned from its corner vertex, so the
/// inner arc renders curved). Their union is exactly the elbow
/// shape. Built in top-left local coords, then mirrored for the
/// other corners. `bar_h` / `pillar_w` are design px; `outer` /
/// `inner` are curve radii (unset = half the pillar / half the outer).
fn elbow_pieces(
    rect: Rect,
    corner: layout::ElbowCorner,
    bar_h: f32,
    pillar_w: f32,
    outer: f32,
    inner: f32,
) -> Vec<Vec<Pos2>> {
    use std::f32::consts::PI;
    let x = rect.min.x;
    let y = rect.min.y;
    let w = rect.width();
    let h = rect.height();
    // Bar: full-width strip with the rounded outer corner.
    // (arc_points already starts at (x+outer, y): do NOT push that
    // point first. A duplicate consecutive point corrupts the
    // tessellator's feathering normals.)
    let mut bar = vec![Pos2::new(x + w, y)];
    // Outer arc: centre (x+outer, y+outer), -90° → -180° — but
    // clipped at the bar's bottom edge. When the bar is shorter than
    // the outer radius the full arc dips below the bar and doubles
    // back up its left edge: a 180° spike whose miter join explodes
    // in the tessellator (normal / length_sq with near-cancelling
    // normals), throwing a feathered vertex ~30 px out and painting
    // a stray triangle across the notch — the inner "diagonal".
    // The bar piece therefore stops the arc where it crosses the
    // bar's bottom edge; the pillar piece below continues it.
    let arc_end = if bar_h < outer {
        // Angle where the arc crosses y = bar_h, on the left side.
        (-(outer - bar_h)).atan2(-(outer * outer - (outer - bar_h) * (outer - bar_h)).sqrt())
    } else {
        -PI
    };
    bar.extend(arc_points(x + outer, y + outer, outer, -PI / 2.0, arc_end));
    if bar_h >= outer {
        // Arc ends at (x, y+outer) heading down; continuing down to
        // the bar's bottom edge is a straight continuation, no spike.
        bar.push(Pos2::new(x, y + bar_h));
    }
    // Seam bleed: a tab down over the pillar's width only, so the
    // bar's bottom edge is interior to the bar where it meets the
    // pillar and the shared edge is covered by solid fill. The tab
    // stops at the pillar's edge: extending it across the notch
    // would paint a sliver into the notch where the inner arc starts.
    let tab_left = bar.last().map(|p| p.x).unwrap_or(x);
    bar.push(Pos2::new(tab_left, y + bar_h + ELBOW_SEAM_BLEED));
    bar.push(Pos2::new(x + pillar_w, y + bar_h + ELBOW_SEAM_BLEED));
    bar.push(Pos2::new(x + pillar_w, y + bar_h));
    bar.push(Pos2::new(x + w, y + bar_h));
    // Pillar: below the bar — but when the outer arc was clipped at
    // the bar's edge, the pillar's top-left corner must follow the
    // arc the rest of the way to (x, y+outer). A plain rect leaves
    // the clipped arc meeting the bar's edge ~69° off tangent: a
    // visible kink on the elbow's outside, on both left elbows (top
    // elbow at the bottom of its arc, bottom elbow at the bottom of
    // its pillar), plus a 3 px horizontal jog on the outline. The
    // Studio's true two-arc elbow — and the web renderer's
    // single-path elbow — run the full 90° arc tangentially into
    // the pillar's edge, so the pillar does the same here.
    let pillar = if bar_h < outer {
        let clip = Pos2::new(
            x + outer + outer * arc_end.cos(),
            y + outer + outer * arc_end.sin(),
        );
        let mut pts = vec![clip];
        // arc_points includes both ends; skip the first (= clip).
        pts.extend(
            arc_points(x + outer, y + outer, outer, arc_end, -PI)
                .into_iter()
                .skip(1),
        );
        pts.push(Pos2::new(x, y + h));
        pts.push(Pos2::new(x + pillar_w + ELBOW_SEAM_BLEED, y + h));
        pts.push(Pos2::new(x + pillar_w + ELBOW_SEAM_BLEED, y + bar_h));
        pts
    } else {
        vec![
            Pos2::new(x, y + bar_h),
            Pos2::new(x + pillar_w + ELBOW_SEAM_BLEED, y + bar_h),
            Pos2::new(x + pillar_w + ELBOW_SEAM_BLEED, y + h),
            Pos2::new(x, y + h),
        ]
    };
    // Fillet lens: the corner square minus the inner quarter-disk,
    // fanned from the corner vertex so the arc renders curved.
    let mut lens = vec![Pos2::new(x + pillar_w, y + bar_h)];
    if inner > 0.0 {
        // Seam bleed: a tab up into the bar over the lens's width,
        // so the shared edge with the bar is interior to the lens.
        // The tab stays inside the bar's strip (y < bar_h), never
        // reaching into the notch.
        lens.push(Pos2::new(x + pillar_w, y + bar_h - ELBOW_SEAM_BLEED));
        lens.push(Pos2::new(
            x + pillar_w + inner,
            y + bar_h - ELBOW_SEAM_BLEED,
        ));
        // Inner arc: centre (x+pillar+inner, y+bar+inner), 270° → 180°.
        // The arc already ends at (x+pillar, y+bar+inner): do NOT
        // push it again — same duplicate-point corruption (the mesh
        // even came out with NaN vertices).
        lens.extend(arc_points(
            x + pillar_w + inner,
            y + bar_h + inner,
            inner,
            3.0 * PI / 2.0,
            PI,
        ));
    }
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
    let mirror = |pts: Vec<Pos2>| {
        pts.into_iter()
            .map(|pt| {
                Pos2::new(
                    if mx {
                        rect.max.x - (pt.x - rect.min.x)
                    } else {
                        pt.x
                    },
                    if my {
                        rect.max.y - (pt.y - rect.min.y)
                    } else {
                        pt.y
                    },
                )
            })
            .collect()
    };
    let bar = with_preferred_winding(mirror(bar));
    let pillar = with_preferred_winding(mirror(pillar));
    // The fillet lens must fan from its corner vertex. A mirrored lens
    // has the wrong winding, so without the fix above the tessellator
    // reverses the list and moves vertex 0 to the arc end. That
    // endpoint is a cusp: the arc is tangent to the square's edges
    // there, so the two edges are ~180° apart and the miter normal
    // explodes (~53 long). The fan hub is then displaced by half a
    // feather-width times that miter, and the fan cuts a straight-edged
    // crescent across the inner arc — the "diagonal" that only shows
    // at pixels_per_point 2, where the displaced hub lands far enough
    // from the corner.
    let lens = with_preferred_winding(mirror(lens));
    vec![bar, pillar, lens]
}

fn draw_elbow(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let bar_h = (w.elbow_bar_size.map(|v| v as f32).unwrap_or(28.0)).clamp(16.0, 64.0) * s;
    let pillar_w = (w.elbow_pillar_size.map(|v| v as f32).unwrap_or(124.0)).clamp(64.0, 220.0) * s;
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
    for piece in elbow_pieces(rect, corner, bar_h, pillar_w, outer, inner) {
        path_fill(p, piece, primary);
    }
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
            Pos2::new(
                rect.min.x,
                if is_top {
                    rect.min.y + bar_h
                } else {
                    rect.min.y
                },
            ),
            Pos2::new(
                rect.min.x + pillar_w,
                if is_top {
                    rect.max.y
                } else {
                    rect.max.y - bar_h
                },
            ),
        )
    } else {
        Rect::from_min_max(
            Pos2::new(
                rect.max.x - pillar_w,
                if is_top {
                    rect.min.y + bar_h
                } else {
                    rect.min.y
                },
            ),
            Pos2::new(
                rect.max.x,
                if is_top {
                    rect.max.y
                } else {
                    rect.max.y - bar_h
                },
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
    // A bound bar appends its live reading as plain text after the
    // label (Settings footer: "… 51.2 kWh · CPU 52.0 °C") — the
    // standalone CPU TEMP readout widget is gone, so the temp lives
    // in the bottom row next to the inverter info instead.
    let label_owned;
    let label = match &w.binding {
        Some(b) => {
            let live = ctx.live(Some(b));
            let reading = if live.unavailable {
                "—".to_string()
            } else {
                live.text.clone().unwrap_or_else(|| "—".to_string())
            };
            label_owned = format!("{} · CPU {}", w.label, reading);
            &label_owned
        }
        None => &w.label,
    };
    let mut label_size = t.label * s;
    let avail_w = rect.width() - cap_w - 48.0 * s;
    label_size = fit_size(
        label,
        label_size,
        (avail_w - 8.0 * s).max(40.0 * s),
        10.0 * s,
    );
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
        path_fill(p, rr_path(fill_rect, left_r, 0.0, 0.0, left_r), primary);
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
    path_fill(p, rr_path(cap_rect, 0.0, right_r, right_r, 0.0), secondary);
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
    path_fill(
        p,
        rr_path(cap_l, bar_h / 2.0, 0.0, 0.0, bar_h / 2.0),
        secondary,
    );
    path_fill(
        p,
        rr_path(cap_r, 0.0, bar_h / 2.0, bar_h / 2.0, 0.0),
        secondary,
    );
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
    let label_zone = Rect::from_min_size(Pos2::new(label_x, bar.min.y), Vec2::new(label_w, bar_h));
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
            if notch_bottom {
                seg4_rect.max.y - bar_h * 0.46
            } else {
                seg4_rect.min.y
            },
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
/// bottom-left, label bottom-right (Studio `button`). Paint only —
/// interaction lives in `draw_wired_button` (Phase 4 #25).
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
            Pos2::new(
                rect.min.x + strip_w + slit_w + 12.0 * s,
                rect.max.y - 8.0 * s,
            ),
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
/// value at the right (Studio `slider`). Paint only — interaction
/// lives in `draw_wired_slider` (Phase 4 #25). A slider with a live
/// binding shows the bound value; a wired slider shows the staged /
/// config value via `w.value` (see `draw_wired_slider`).
fn draw_slider(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    let primary = ctx.token(w.color);
    let secondary = ctx.token(w.secondary_color.unwrap_or(ColorToken::Accent));
    path_fill(
        p,
        rr_path(
            rect,
            rect.height() / 2.0,
            rect.height() / 2.0,
            rect.height() / 2.0,
            rect.height() / 2.0,
        ),
        PANEL_BG2,
    );
    p.rect_stroke(
        rect,
        rect.height() / 2.0,
        egui::Stroke::new((2.0 * s).max(1.0), primary),
        egui::StrokeKind::Middle,
    );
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
    let track = slider_track(rect, &value_text, &unit, value_size, s);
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
            if i > segments * 4 / 5 {
                secondary
            } else {
                primary
            }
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
/// `toggle`). Paint only — interaction lives in `draw_wired_toggle`
/// (Phase 4 #25).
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
        rr_path(
            rect,
            rect.height() / 2.0,
            rect.height() / 2.0,
            rect.height() / 2.0,
            rect.height() / 2.0,
        ),
        PANEL_BG2,
    );
    p.rect_stroke(
        rect,
        rect.height() / 2.0,
        egui::Stroke::new((2.0 * s).max(1.0), active_color),
        egui::StrokeKind::Middle,
    );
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
        rr_path(
            pill,
            pill.height() / 2.0,
            pill.height() / 2.0,
            pill.height() / 2.0,
            pill.height() / 2.0,
        ),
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

/// The segment track rect a slider paints into, given its value
/// text. Shared by `draw_slider` and the drag math in
/// `draw_wired_slider` so a drag maps pointer-x to a value over
/// exactly the painted track.
fn slider_track(rect: Rect, value_text: &str, unit: &str, value_size: f32, s: f32) -> Rect {
    let value_w = (value_text.len() + unit.len()) as f32 * value_size * CHAR_W + 42.0 * s;
    Rect::from_min_max(
        Pos2::new(rect.min.x + rect.width() * 0.32, rect.center().y - 10.0 * s),
        Pos2::new(rect.max.x - value_w, rect.center().y + 10.0 * s),
    )
}

/// A button with an `action`: tap fires the action (the app applies
/// its safety gate — GEN commands and OTA rollback ask twice, never
/// a bare tap). An armed GEN button relabels itself `CONFIRM …?`.
/// A button with no action stays static and is noted.
fn draw_wired_button(
    ui: &mut egui::Ui,
    p: &Painter,
    ctx: &Ctx,
    w: &Widget,
    rect: Rect,
    outcome: &mut DrawOutcome,
    flatside: bool,
) {
    let Some(action) = w.action.as_deref() else {
        outcome.notes.push(format!(
            "widget '{}' ({}): button has no action — static",
            w.id, w.label
        ));
        if flatside {
            draw_flatside_button(p, ctx, w, rect);
        } else {
            draw_button(p, ctx, w, rect);
        }
        return;
    };
    let resp = ui.interact(rect, ui.id().with(w.id.as_str()), egui::Sense::click());
    if resp.clicked() {
        crate::sound::play(lcars::SoundEvent::CardTap);
        match action {
            "save" => outcome.controls.push(ControlAction::Save),
            "ota:rollback" => outcome.controls.push(ControlAction::OtaRollback),
            a if a.starts_with("ags:") => outcome.controls.push(ControlAction::Ags {
                command: a["ags:".len()..].to_string(),
            }),
            _ => {}
        }
    }
    let mut painted = w.clone();
    if let Some(armed) = ctx.data.armed_ags {
        if action.strip_prefix("ags:") == Some(armed) {
            painted.label = format!("CONFIRM {}?", w.label);
        }
    }
    if flatside {
        draw_flatside_button(p, ctx, &painted, rect);
    } else {
        draw_button(p, ctx, &painted, rect);
    }
}

/// A toggle with a `configPath`: tap flips the staged value (the
/// page SAVE button writes it to the daemon). It paints the staged
/// value when one exists, else the live config value, else the
/// authored value. A toggle with no path stays static and is noted.
fn draw_wired_toggle(
    ui: &mut egui::Ui,
    p: &Painter,
    ctx: &Ctx,
    w: &Widget,
    rect: Rect,
    outcome: &mut DrawOutcome,
) {
    let Some(path) = w.config_path.as_deref() else {
        outcome.notes.push(format!(
            "widget '{}' ({}): toggle has no configPath — static",
            w.id, w.label
        ));
        draw_toggle(p, ctx, w, rect);
        return;
    };
    let current = ctx.control_bool(w).unwrap_or(w.active.unwrap_or(false));
    let resp = ui.interact(rect, ui.id().with(w.id.as_str()), egui::Sense::click());
    if resp.clicked() {
        crate::sound::play(lcars::SoundEvent::CardTap);
        outcome.controls.push(ControlAction::Stage {
            path: path.to_string(),
            value: Value::Bool(!current),
        });
    }
    let mut painted = w.clone();
    painted.active = Some(current);
    draw_toggle(p, ctx, &painted, rect);
}

/// A slider with a `configPath`: drag stages a number (the page
/// SAVE button writes it). The drag maps pointer-x over exactly
/// the painted track. Integer-typed config fields step in whole
/// units; others step in tenths. A slider with no path stays
/// static and is noted.
fn draw_wired_slider(
    ui: &mut egui::Ui,
    p: &Painter,
    ctx: &Ctx,
    w: &Widget,
    rect: Rect,
    outcome: &mut DrawOutcome,
) {
    let Some(path) = w.config_path.as_deref() else {
        outcome.notes.push(format!(
            "widget '{}' ({}): slider has no configPath — static",
            w.id, w.label
        ));
        draw_slider(p, ctx, w, rect);
        return;
    };
    let min = w.min.unwrap_or(0.0);
    let max = w.max.unwrap_or(100.0);
    let current = ctx
        .control_num(w)
        .unwrap_or(w.value.unwrap_or(50.0))
        .clamp(min, max);
    // Paint with the resolved value (draw_slider falls back to
    // w.value when the widget has no live binding).
    let mut painted = w.clone();
    painted.value = Some(current);
    draw_slider(p, ctx, &painted, rect);
    let value_size = typo(&painted).value * ctx.s;
    let unit = painted
        .binding
        .as_ref()
        .and_then(|b| b.unit.clone())
        .or_else(|| painted.unit.clone())
        .unwrap_or_default();
    let value_text = static_number(current, painted.binding.as_ref());
    let track = slider_track(rect, &value_text, &unit, value_size, ctx.s);
    let resp = ui.interact(rect, ui.id().with(w.id.as_str()), egui::Sense::drag());
    if resp.dragged() {
        if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
            let frac = ((pos.x - track.min.x) / track.width().max(1.0)).clamp(0.0, 1.0);
            let mut v = min + frac as f64 * (max - min);
            if ctx
                .config_value(w)
                .is_some_and(|c| c.is_i64() || c.is_u64())
            {
                v = v.round();
            } else {
                v = (v * 10.0).round() / 10.0;
            }
            if (v - current).abs() > f64::EPSILON {
                outcome.controls.push(ControlAction::Stage {
                    path: path.to_string(),
                    value: Value::from(v),
                });
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Telemetry: readout / hero-readout, bar-graph, gauge, status-list,
// status-strip, line-chart
// ---------------------------------------------------------------------------

/// Readout (and hero-readout when `hero`): panel + header, centred
/// value in the secondary colour (threshold-recoloured), unit beside
/// it at 55% (50% for hero), sublabel below. The value + unit line is
/// measured from the loaded font and shrunk to fit rather than
/// clipping (Studio HeroReadoutWidget); the measure keeps it truly
/// centred — a char-width estimate shifts it left.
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
    let sub_h = if w.sublabel.is_some() {
        t.sublabel * s + 2.0 * s
    } else {
        0.0
    };
    if value_size + sub_h > body.height() {
        value_size = (body.height() - sub_h).max(10.0 * s);
    }
    // Width fit, measured from the real font: the old code estimated
    // the value width at 0.62 em/char, which overstates digits and
    // lowercase ("28.4 kWh" ≈ 179 px estimated vs ~144 real), so the
    // group started left of the panel edge and read as shifted left.
    // Measure, shrink to fit, re-measure once (linear in font size).
    // Applies to every readout, not just hero — a 36 px "28.4 kWh"
    // in a 2-column panel overflows the same way a hero value does.
    let unit_frac = if hero { 0.5 } else { 0.55 };
    let max_w = body.width() - 16.0 * s;
    let mut total_w = measure_line(p, &value_text, &unit, value_size, unit_frac, s);
    if total_w > max_w {
        value_size = fit_to_width(value_size, total_w, max_w, 10.0 * s);
        total_w = measure_line(p, &value_text, &unit, value_size, unit_frac, s);
    }
    // Value + sublabel are centred as a group (Studio: justify-center).
    // The old code centred the value alone and hung the sublabel
    // `value_size * 0.75` below it, so in a 2-row panel the sublabel
    // spilled past the panel's bottom edge ("CHARGED TODAY" clipped).
    let group_h = value_size + sub_h;
    let group_top = body.center().y - group_h / 2.0;
    let cy = group_top + value_size / 2.0;
    // Value + unit on one centred line: measure the value width, then
    // place value and unit side by side.
    let value_w = measure_bold(p, &value_text, value_size);
    let unit_size = value_size * unit_frac;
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
        Pos2::new(
            rect.max.x - 12.0 * s,
            rect.min.y + (t.label * s * 1.6 + 4.0 * s).max(18.0 * s) / 2.0,
        ),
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
        p.add(egui::Shape::line(
            val,
            egui::Stroke::new(stroke_w, arc_color),
        ));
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
/// Centre of status-list row `i` when `n` rows tile a body of
/// height `body_h` — rows are centred in their slot, never biased,
/// so the last row's text cannot poke past the panel's bottom edge.
fn status_row_center(body_min_y: f32, body_h: f32, n: usize, i: usize) -> f32 {
    body_min_y + (i as f32 + 0.5) * body_h / n.max(1) as f32
}

/// Theme id for a DISPLAY THEMES row label — only the six themes the
/// app ships (`lcars::Theme::all()`). Anything else has no theme to
/// switch to and stays inert.
fn theme_id_for_label(label: &str) -> Option<&'static str> {
    Some(match label {
        "Picard" => "picard",
        "Classic" => "classic",
        "Nemesis Blue" => "nemesis-blue",
        "Lower Decks" => "lower-decks",
        "Lower Decks PADD" => "lower-decks-padd",
        "Voyager" => "voyager",
        _ => return None,
    })
}

/// The layout palette follows the device theme (Settings →
/// Appearance), not the theme baked into the layout file — the
/// picker would otherwise change nothing on screen. A layout with
/// its own custom theme keeps its own palette.
fn device_theme_palette(config: &layout::CanvasConfig) -> layout::ThemePalette {
    if config.theme_id == layout::ThemeId::Custom && config.custom_theme.is_some() {
        return layout::theme_palette(config);
    }
    let id = match crate::lcars::theme() {
        crate::lcars::Theme::Picard => layout::ThemeId::Picard,
        crate::lcars::Theme::Classic => layout::ThemeId::Classic,
        crate::lcars::Theme::NemesisBlue => layout::ThemeId::NemesisBlue,
        crate::lcars::Theme::LowerDecks => layout::ThemeId::LowerDecks,
        crate::lcars::Theme::LowerDecksPadd => layout::ThemeId::LowerDecksPadd,
        crate::lcars::Theme::Voyager => layout::ThemeId::Voyager,
    };
    layout::theme_palette_for_id(id)
}

/// RFC3339 "2026-12-06T08:15:00+00:00" → "12-06 08:15" for log rows.
fn short_time(ts: &str) -> String {
    match (ts.get(5..10), ts.get(11..16)) {
        (Some(d), Some(t)) => format!("{d} {t}"),
        _ => ts.to_string(),
    }
}

/// Alert log: a history of past alerts from GET
/// /api/v1/alerts/events (newest first, up to 50), not just the
/// currently active ones. No entries are ever invented: with no
/// daemon data the panel says the history is unavailable, and with
/// an empty history it says so.
fn draw_alert_log(p: &Painter, ctx: &Ctx, w: &Widget, body: Rect, s: f32, t: &Typo) {
    let label_size = t.label * s;
    let value_size = t.value * s;
    let Some(alerts) = ctx.data.alerts else {
        text(
            p,
            body.center(),
            Align2::CENTER_CENTER,
            "HISTORY UNAVAILABLE",
            label_size,
            ROW_LABEL,
        );
        return;
    };
    let events: Vec<&Value> = alerts
        .as_array()
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    if events.is_empty() {
        text(
            p,
            body.center(),
            Align2::CENTER_CENTER,
            "NO ALERTS RECORDED",
            label_size,
            ROW_LABEL,
        );
        return;
    }
    let row_h = 28.0 * s;
    let shown = ((body.height() / row_h) as usize).min(events.len()).max(1);
    for (i, ev) in events.iter().take(shown).enumerate() {
        let y = body.min.y + row_h * (i as f32 + 0.5);
        let severity = ev
            .get("severity")
            .and_then(|v| v.as_str())
            .unwrap_or("info");
        let title = ev.get("title").and_then(|v| v.as_str()).unwrap_or("ALERT");
        let resolved = ev
            .get("resolved")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let when = short_time(ev.get("timestamp").and_then(|v| v.as_str()).unwrap_or(""));
        let status = match severity {
            "critical" | "error" | "alert" | "fault" => ItemStatus::Alert,
            "warning" | "warn" | "caution" => ItemStatus::Caution,
            _ => ItemStatus::Nominal,
        };
        let row_color = if resolved {
            ctx.token(ColorToken::Muted)
        } else {
            item_status_color(&ctx.pal, ctx.token(w.color), status)
        };
        let dot = Rect::from_center_size(
            Pos2::new(body.min.x + 16.0 * s, y),
            Vec2::new(16.0 * s, 8.0 * s),
        );
        p.rect_filled(dot, 4.0 * s, row_color);
        // Same row rule as status-list: the time never truncates,
        // the title takes what remains.
        let time_w = when.chars().count() as f32 * value_size * CHAR_W;
        let label_max = (body.width() - 32.0 * s - 12.0 * s - time_w - 8.0 * s).max(20.0 * s);
        let label_text = truncate(title, label_max, label_size);
        let label_w = label_text.chars().count() as f32 * label_size * CHAR_W;
        text(
            p,
            Pos2::new(body.min.x + 32.0 * s, y),
            Align2::LEFT_CENTER,
            &label_text,
            label_size,
            ROW_LABEL,
        );
        text_mono(
            p,
            Pos2::new(body.min.x + 32.0 * s + label_w + 8.0 * s, y),
            Align2::LEFT_CENTER,
            &when,
            value_size,
            row_color,
        );
    }
}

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
    if w.alert_log.unwrap_or(false) {
        draw_alert_log(p, ctx, w, body, s, &t);
        return;
    }
    let items = w.status_items.as_deref().unwrap_or(&[]);
    if items.is_empty() {
        return;
    }
    let is_sections = w.label == "SETTINGS SECTIONS";
    let is_themes = w.label == "DISPLAY THEMES";
    // Rows tile the body exactly, centred in their row (Studio:
    // flex-1 rows, justify-center) — the old `+ 6` top bias pushed
    // the last row's text past the panel's bottom edge in short
    // boxes (e.g. DEVICE DETAIL: 3 rows in 2 grid rows).
    let row_h = body.height() / items.len() as f32;
    let label_size = t.label * s * (row_h * 0.85 / (t.label * s)).min(1.0);
    let value_size = t.value * s * (row_h * 0.85 / (t.value * s)).min(1.0);
    for (i, item) in items.iter().enumerate() {
        let y = status_row_center(body.min.y, body.height(), items.len(), i);
        let live = ctx.live(item.binding.as_ref());
        let mut value = if live.unavailable {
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
        // Theme picker (Settings → Appearance): tapping a theme
        // switches the device theme now and persists it (see
        // `LayoutNav::SetTheme`). Only the six themes the app ships
        // are tappable; anything else in the list stays inert.
        // The CURRENT marker follows the live theme, not the baked
        // JSON value, so it moves when the theme changes.
        let mut value_color = row_color;
        if is_themes {
            if let Some(tid) = theme_id_for_label(&item.label) {
                let row_rect = Rect::from_min_max(
                    Pos2::new(body.min.x + 4.0 * s, y - row_h / 2.0),
                    Pos2::new(body.max.x - 4.0 * s, y + row_h / 2.0),
                );
                let id = ui.id().with((w.id.as_str(), item.id.as_str()));
                let resp = ui.interact(row_rect, id, egui::Sense::click());
                if resp.clicked() {
                    crate::sound::play(lcars::SoundEvent::CardTap);
                    outcome.nav = LayoutNav::SetTheme(tid.to_string());
                }
                if resp.hovered() {
                    p.rect_filled(row_rect, 4.0 * s, alpha(ctx.pal.primary, 0.12));
                }
                if item.label == crate::lcars::theme().label() {
                    value = "CURRENT".to_string();
                    value_color = ctx.token(ColorToken::Accent);
                } else if value == "CURRENT" {
                    value = "›".to_string();
                }
            }
        }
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
        // leave no room for any label at all. The value sits right
        // after its label — pinning it to the panel's far right edge
        // left a big empty gap in the middle of wide panels.
        // Exception: in the settings-sections list and the display
        // themes list the trailing "›" is a navigation arrow, not
        // part of the state word — it is pinned to the list's right
        // edge so every row's arrow lines up vertically. The state
        // word ("OPEN", "CURRENT") stays right after its label.
        let (value, pin_arrow) = if (is_sections || is_themes) && value.ends_with('›') {
            (value.trim_end_matches('›').trim_end().to_string(), true)
        } else {
            (value, false)
        };
        // Reserve the arrow's width so a long label can never run
        // underneath it.
        let arrow_reserve = if pin_arrow {
            value_size * CHAR_W + 16.0 * s
        } else {
            0.0
        };
        let value_natural_w = value.chars().count() as f32 * value_size * CHAR_W;
        let max_value_w =
            (body.width() - 32.0 * s - 12.0 * s - 40.0 * s - 8.0 * s - arrow_reserve).max(40.0 * s);
        let value_text = if value_natural_w > max_value_w {
            truncate(&value, max_value_w, value_size)
        } else {
            value.clone()
        };
        let value_w = value_text.chars().count() as f32 * value_size * CHAR_W;
        let label_max =
            (body.width() - 32.0 * s - 12.0 * s - value_w - 8.0 * s - arrow_reserve).max(20.0 * s);
        let label_text = truncate(&item.label, label_max, label_size);
        let label_w = label_text.chars().count() as f32 * label_size * CHAR_W;
        text(
            p,
            Pos2::new(body.min.x + 32.0 * s, y),
            Align2::LEFT_CENTER,
            &label_text,
            label_size,
            ROW_LABEL,
        );
        if !value_text.is_empty() {
            text_mono(
                p,
                Pos2::new(body.min.x + 32.0 * s + label_w + 8.0 * s, y),
                Align2::LEFT_CENTER,
                &value_text,
                value_size,
                value_color,
            );
        }
        if pin_arrow {
            text_mono(
                p,
                Pos2::new(body.max.x - 8.0 * s, y),
                Align2::RIGHT_CENTER,
                "›",
                value_size,
                value_color,
            );
        }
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
    p.rect_stroke(
        rect,
        10.0 * s,
        egui::Stroke::new((2.0 * s).max(1.0), border),
        egui::StrokeKind::Middle,
    );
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
                [
                    Pos2::new(dx, rect.min.y + 4.0 * s),
                    Pos2::new(dx, rect.max.y - 4.0 * s),
                ],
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
    (3.0 + extra.max(0.0)
        + 6.0
            * (watts.max(0.0) / POWER_FLOW_REFERENCE_WATTS)
                .sqrt()
                .min(1.0)) as f32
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
/// Animation phase for a flow edge (px along the path). The offset
/// must DECREASE as time advances: `draw_dashed_polyline` marches
/// its phase forward along the path, so an increasing offset makes
/// the dashes travel backwards — away from the node the power flows
/// to (the solar edges visibly ran away from the inverter). A
/// decreasing offset moves the pattern forward, from `from` to `to`.
fn flow_anim_offset(time: f32, duration: f32, period: f32) -> f32 {
    (-(time / duration) * period).rem_euclid(period)
}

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
fn fit_state_line(
    sublabel: Option<&str>,
    state: PowerFlowNodeState,
    max_w: f32,
    size: f32,
) -> String {
    let word = state_word(state);
    let Some(sub) = sublabel else {
        return word.to_string();
    };
    let full = format!("{sub} · {word}");
    if full.chars().count() as f32 * size * CHAR_W <= max_w {
        return full;
    }
    let budget =
        ((max_w - (word.chars().count() + 3) as f32 * size * CHAR_W) / (size * CHAR_W)) as usize;
    let budget = budget.saturating_sub(1);
    format!("{}… · {word}", sub.chars().take(budget).collect::<String>())
}

/// Wrap spec lines onto as many lines as they need to fit `max_w` at
/// `size` (mono, `CHAR_W` per char): split at " · " first, then by
/// character if a single segment still does not fit. Never truncates —
/// the inverter box grows taller for the extra lines instead (Kiel).
fn wrap_spec_lines(lines: &[String], max_w: f32, size: f32) -> Vec<String> {
    let char_w = size * CHAR_W;
    let fits = |s: &str| s.chars().count() as f32 * char_w <= max_w;
    let mut out: Vec<String> = Vec::new();
    for line in lines {
        if fits(line) {
            out.push(line.clone());
            continue;
        }
        let mut cur = String::new();
        for seg in line.split(" · ") {
            let cand = if cur.is_empty() {
                seg.to_string()
            } else {
                format!("{cur} · {seg}")
            };
            if fits(&cand) {
                cur = cand;
                continue;
            }
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            // A single segment that still does not fit: hard-split it.
            let mut rest = seg.to_string();
            while !rest.is_empty() && !fits(&rest) {
                let n = ((max_w / char_w).floor() as usize).max(1);
                let take: String = rest.chars().take(n).collect();
                out.push(take);
                rest = rest.chars().skip(n).collect();
            }
            cur = rest;
        }
        if !cur.is_empty() {
            out.push(cur);
        }
    }
    out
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
/// Per-pack SoC from the live snapshot (`battery_bank.packs[*].soc_pct`;
/// count = pack count, else none — no packs in the snapshot means no
/// strip, never invented values). Stale/unavailable → Nones, so the
/// sub-gauges show `—` instead of freezing.
fn pack_soc(ctx: &Ctx) -> Vec<Option<f64>> {
    let count = ctx
        .data
        .snapshot
        .and_then(|s| layout::resolve_path(s, "battery_bank.packs"))
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    (0..count)
        .map(|i| {
            if !ctx.data.fresh {
                return None;
            }
            ctx.data
                .snapshot
                .and_then(|s| layout::resolve_path(s, &format!("battery_bank.packs[{i}].soc_pct")))
                .and_then(|v| v.as_f64())
        })
        .collect()
}

/// Height of the per-pack SoC strip inside a battery node (label +
/// bar + % + gaps, at s = 1); the draw code uses `PACK_STRIP_H * s`.
const PACK_STRIP_H: f32 = 51.0;

fn node_extra_height(
    kind: PowerFlowNodeKind,
    spec_lines: usize,
    sublabel_size: f32,
    string_bars: usize,
    pack_gauges: usize,
    s: f32,
) -> f32 {
    // Every term here is a design px and must be scaled by `s`: the
    // caller passes already-scaled font sizes, but the header, the
    // inverter pictogram, the string rows and the pack strip were
    // added unscaled, so at s > 1 the box was reserved too short and
    // the contents spilled (solar string bars out the bottom of the
    // box, the generator's value into its state line, the pack strip
    // clipped) while the draw code laid them out scaled.
    let mut extra = 0.0;
    if kind == PowerFlowNodeKind::Inverter {
        extra += (30.0 + 6.0) * s;
        if spec_lines > 0 {
            extra += sublabel_size * 1.5 * spec_lines as f32 + 4.0 * s;
        }
    }
    if kind == PowerFlowNodeKind::Solar && string_bars > 0 {
        extra += (string_bars as f32 * 13.0 + 6.0) * s;
    }
    if kind == PowerFlowNodeKind::Battery && pack_gauges > 0 {
        extra += PACK_STRIP_H * s;
    }
    extra
}

fn node_box_height(
    kind: PowerFlowNodeKind,
    spec_lines: usize,
    value_size: f32,
    sublabel_size: f32,
    string_bars: usize,
    pack_gauges: usize,
    s: f32,
) -> f32 {
    let base = (24.0 * s + value_size * 1.15 + sublabel_size * 2.8 + 16.0 * s).round();
    base + node_extra_height(kind, spec_lines, sublabel_size, string_bars, pack_gauges, s)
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
    let packs = pack_soc(ctx);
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
    let box_w =
        ((rect.width() * 0.27).round().clamp(140.0 * s, 230.0 * s)).min(rect.width() - 4.0 * s);
    for node in nodes {
        let live = node
            .binding
            .as_ref()
            .map(|b| ctx.live(Some(&b.as_binding())));
        let (mut value_w, mut secondary, mut state, mut unavailable) = (
            node.value,
            format_secondary(node.secondary_value, node.secondary_unit.as_deref()),
            node.state,
            false,
        );
        if let Some(lv) = &live {
            if lv.unavailable {
                value_w = 0.0;
                unavailable = true;
            } else {
                let is_percent = node
                    .binding
                    .as_ref()
                    .map(|b| {
                        let bb = b.as_binding();
                        bb.format == Some(BindingFormat::Percent)
                    })
                    .unwrap_or(false);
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
        // Per-pack sub-gauges live inside the battery node only; the
        // strip is drawn when the snapshot carries a packs array.
        let pack_gauges = if node.kind == PowerFlowNodeKind::Battery {
            packs.len()
        } else {
            0
        };
        // Inverter spec lines wrap to fit the box width and the box
        // grows taller for them; the wrapped lines are stored so the
        // draw step renders exactly the lines the height counted.
        let spec_lines = if node.kind == PowerFlowNodeKind::Inverter {
            wrap_spec_lines(
                &inverter_spec_lines(node.model.as_deref(), node.sublabel.as_deref()),
                box_w - 16.0 * s,
                sublabel_size,
            )
        } else {
            Vec::new()
        };
        let box_h = node_box_height(
            node.kind,
            spec_lines.len(),
            value_size,
            sublabel_size,
            string_bars,
            pack_gauges,
            s,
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
            spec_lines,
            rect: Rect::from_center_size(Pos2::new(cx, cy), Vec2::new(box_w, box_h)),
        });
    }

    // Breathing room between stacked nodes (grid gap, 6 px): the
    // solar box is tall (string bars) and its anchor y=0.22 clamps
    // it down to the top of the diagram, leaving ~3 px to the
    // generator below — the two boxes butt up against each other.
    // Nudge x-overlapping boxes apart to one grid gap, the same
    // spacing every widget on the screens already uses.
    {
        let mut rects: Vec<Rect> = placed.iter().map(|n| n.rect).collect();
        enforce_vertical_gaps(&mut rects, rect, 6.0 * s, 2.0 * s);
        for (n, r) in placed.iter_mut().zip(rects) {
            n.rect = r;
        }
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
        draw_power_node(
            p,
            ctx,
            w,
            pn,
            &strings,
            &packs,
            value_size,
            sublabel_size,
            label_size,
        );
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
                Vec2::new(
                    label.chars().count() as f32 * sublabel_size * CHAR_W + 10.0 * s,
                    sublabel_size + 4.0 * s,
                ),
            );
            p.rect_filled(bg, 2.0 * s, alpha(ctx.pal.background, 0.85));
            text_mono(
                p,
                bg.center(),
                Align2::CENTER_CENTER,
                label,
                sublabel_size,
                ctx.pal.text_on_dark,
            );
        }
    }
}

/// Enforce a minimum vertical gap between boxes that overlap in x
/// (power-flow nodes stacked in one column): nudge the lower box
/// down and, if it cannot move far enough inside `bounds`, the
/// upper box up. Boxes in different columns never collide.
fn enforce_vertical_gaps(rects: &mut [Rect], bounds: Rect, min_gap: f32, inset: f32) {
    let mut order: Vec<usize> = (0..rects.len()).collect();
    order.sort_by(|&a, &b| {
        rects[a]
            .center()
            .y
            .partial_cmp(&rects[b].center().y)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    // Every pair, not just adjacent ones in y order: a box stacked
    // under another in the same column is not necessarily adjacent
    // in that order — a box from another column can sit between
    // them in y (solar/generator on Power Flow, with the inverter
    // between them). An adjacent-only pass silently did nothing
    // there. Repeat until stable; n is tiny (<= 6 nodes).
    for _ in 0..rects.len() {
        let mut moved = false;
        for ii in 0..order.len() {
            for jj in ii + 1..order.len() {
                let (a, b) = (order[ii], order[jj]);
                let (ra, rb) = (rects[a], rects[b]);
                if ra.max.x <= rb.min.x || rb.max.x <= ra.min.x {
                    continue;
                }
                let gap = rb.min.y - ra.max.y;
                if gap >= min_gap {
                    continue;
                }
                let mut need = min_gap - gap;
                let down_room = (bounds.max.y - inset - rb.max.y).max(0.0);
                let down = need.min(down_room);
                if down > 0.0 {
                    rects[b] = rb.translate(Vec2::new(0.0, down));
                    moved = true;
                }
                need -= down;
                if need > 0.0 {
                    let up_room = (ra.min.y - bounds.min.y - inset).max(0.0);
                    let up = need.min(up_room);
                    if up > 0.0 {
                        rects[a] = ra.translate(Vec2::new(0.0, -up));
                        moved = true;
                    }
                }
            }
        }
        if !moved {
            break;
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
        let offset = flow_anim_offset(ctx.data.time, duration, period);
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
    packs: &[Option<f64>],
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
    let dim = if node.state == PowerFlowNodeState::Idle {
        0.7
    } else {
        1.0
    };
    let fill = alpha(PANEL_BG, dim);
    let border_c = alpha(border, dim);
    path_fill(
        p,
        rr_path(rect, 10.0 * s, 10.0 * s, 10.0 * s, 10.0 * s),
        fill,
    );
    p.rect_stroke(
        rect,
        10.0 * s,
        egui::Stroke::new((2.0 * s).max(1.0), border_c),
        egui::StrokeKind::Middle,
    );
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
        p.rect_stroke(
            icon,
            3.0 * s,
            egui::Stroke::new((1.5 * s).max(1.0), alpha(kind_c, dim)),
            egui::StrokeKind::Middle,
        );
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
    // Spec lines wrap to the box width: the diagram path already
    // wrapped them when it sized the box, and wrapping again here is
    // a no-op for those; the standalone power-node path wraps them
    // here so they never run past the box edges.
    let spec_lines = wrap_spec_lines(
        &if pn.spec_lines.is_empty() {
            inverter_spec_lines(node.model.as_deref(), node.sublabel.as_deref())
        } else {
            pn.spec_lines.clone()
        },
        rect.width() - 16.0 * s,
        sublabel_size,
    );
    for line in spec_lines {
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
                !(w.hidden_strings
                    .as_deref()
                    .unwrap_or(&[])
                    .contains(&(*i as u32)))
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
    // Per-pack SoC sub-gauges inside the battery bank: one little
    // vertical gauge per pack — pack number above, fill bar, % below.
    // Same 10 px annotation size as the solar string bars; stale
    // packs render an empty bar with `—`. No packs → no strip.
    if node.kind == PowerFlowNodeKind::Battery && !packs.is_empty() {
        let n = packs.len() as f32;
        let strip_x = rect.min.x + 8.0 * s;
        let strip_w = rect.width() - 16.0 * s;
        let cell_w = strip_w / n;
        let gy = after + 4.0 * s;
        for (i, v) in packs.iter().enumerate() {
            let cx = strip_x + cell_w * (i as f32 + 0.5);
            text_mono(
                p,
                Pos2::new(cx, gy),
                Align2::CENTER_TOP,
                &format!("{:02}", i + 1),
                9.0 * s,
                alpha(ctx.pal.text_on_dark, dim),
            );
            let bar_w = (10.0 * s).min(cell_w - 4.0 * s);
            let bar = Rect::from_min_size(
                Pos2::new(cx - bar_w / 2.0, gy + 13.0 * s),
                Vec2::new(bar_w, 16.0 * s),
            );
            p.rect_filled(bar, 2.0 * s, alpha(Color32::WHITE, 0.08 * dim));
            if let Some(v) = v {
                let fill_h = bar.height() * (*v as f32 / 100.0).clamp(0.0, 1.0);
                p.rect_filled(
                    Rect::from_min_size(
                        Pos2::new(bar.min.x, bar.max.y - fill_h),
                        Vec2::new(bar.width(), fill_h),
                    ),
                    2.0 * s,
                    alpha(kind_c, dim),
                );
            }
            text_bold(
                p,
                Pos2::new(cx, gy + 31.0 * s),
                Align2::CENTER_TOP,
                // Bare number, no "%": at ~21 px per cell the sign
                // leaves no gap and the row reads as one long string.
                // The node already shows "% SoC" as its secondary.
                &match v {
                    Some(v) => format!("{v:.0}"),
                    None => "—".to_string(),
                },
                10.0 * s,
                alpha(kind_c, dim),
            );
        }
    }
    // State line pinned to the bottom.
    text(
        p,
        Pos2::new(rect.center().x, rect.max.y - 8.0 * s),
        Align2::CENTER_BOTTOM,
        &fit_state_line(
            node.sublabel.as_deref(),
            pn.state,
            rect.width() - 16.0 * s,
            (sublabel_size - 2.0 * s).max(9.0 * s),
        ),
        (sublabel_size - 2.0 * s).max(9.0 * s),
        alpha(
            if fault {
                ctx.pal.alert
            } else {
                ctx.pal.text_on_dark
            },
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
        w.power_node_secondary_value
            .or_else(|| if live.unavailable { None } else { None }),
        w.power_node_secondary_unit.as_deref(),
    );
    let spec = w.power_node_spec_lines.clone().unwrap_or_else(|| {
        inverter_spec_lines(w.power_node_model.as_deref(), w.sublabel.as_deref())
    });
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
    let strings: Vec<Option<f64>> = if w
        .power_node_show_strings
        .unwrap_or(kind == PowerFlowNodeKind::Solar)
    {
        solar_strings(ctx, w)
    } else {
        Vec::new()
    };
    draw_power_node(
        p,
        ctx,
        w,
        &pn,
        &strings,
        &[],
        t.value * s,
        t.sublabel * s,
        t.label * s,
    );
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
    let condition =
        live_condition.unwrap_or_else(|| w.alert_condition.unwrap_or(AlertCondition::Red));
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
        draw_alert_band(
            p,
            ctx,
            w,
            area,
            lead,
            trail,
            &alert_text,
            &sub_text,
            animated,
            cycle_ms,
        );
    } else {
        draw_alert_emblem(
            p,
            ctx,
            area,
            lead,
            trail,
            &alert_text,
            &sub_text,
            animated,
            cycle_ms,
            t,
        );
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
        let flash = if phase < 0.25 {
            1.0 - phase / 0.25
        } else {
            0.0
        };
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
    p.rect_stroke(
        emblem,
        8.0 * s,
        egui::Stroke::new((2.0 * s).max(1.0), trail),
        egui::StrokeKind::Middle,
    );
    let alert_size =
        (t.label * s).min(emblem_w / (alert_text.chars().count() as f32 * CHAR_W + 0.5));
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
    p.rect_stroke(
        emblem,
        14.0 * s,
        egui::Stroke::new((3.0 * s).max(1.0), trail),
        egui::StrokeKind::Middle,
    );
    if animated {
        // Sweep highlight travelling across the emblem on the cycle.
        let phase = (ctx.data.time / (cycle_ms / 1000.0)).rem_euclid(1.0);
        let x = emblem.min.x + phase * emblem.width();
        p.rect_filled(
            Rect::from_min_size(
                Pos2::new(x - 6.0 * s, emblem.min.y),
                Vec2::new(12.0 * s, emblem.height()),
            ),
            0.0,
            alpha(lead, 0.35),
        );
    }
    let alert_size = (t.label * s * 1.4)
        .min(emblem.width() / (alert_text.chars().count() as f32 * CHAR_W + 0.5));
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
            frame = Rect::from_min_max(
                a - Vec2::new(6.0 * s, 6.0 * s),
                b + Vec2::new(6.0 * s, 6.0 * s),
            );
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
        if w.label.is_empty() {
            "GROUP"
        } else {
            &w.label
        },
        w.group_children.as_ref().map(|c| c.len()).unwrap_or(0)
    );
    let label_size = (14.0 * s).max(11.0 * s);
    let lw = label.chars().count() as f32 * label_size * CHAR_W + 16.0 * s;
    let tab = Rect::from_min_size(
        Pos2::new(frame.min.x + 12.0 * s, frame.min.y - 11.0 * s),
        Vec2::new(lw, 22.0 * s),
    );
    p.rect_filled(tab, 4.0 * s, ctx.pal.background);
    p.rect_stroke(
        tab,
        4.0 * s,
        egui::Stroke::new(1.0 * s, primary),
        egui::StrokeKind::Middle,
    );
    text_bold(
        p,
        tab.center(),
        Align2::CENTER_CENTER,
        &label,
        label_size,
        primary,
    );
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
    let Some(from_id) = &w.flow_line_from else {
        return;
    };
    let Some(to_id) = &w.flow_line_to else { return };
    let Some(fw) = doc.widget(from_id) else {
        return;
    };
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
    p.add(egui::Shape::line(
        pts.clone(),
        egui::Stroke::new(width, color),
    ));
    let duration =
        w.flow_line_duration.unwrap_or(1.0) as f32 / w.flow_line_speed.unwrap_or(1.0) as f32;
    let (dash, gap, period) = flow_dash_pattern(width);
    let offset = flow_anim_offset(ctx.data.time, duration.max(0.2), period);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Point-in-polygon (ray casting) for the elbow-piece tests.
    fn contains(poly: &[Pos2], pt: Pos2) -> bool {
        let mut inside = false;
        let mut j = poly.len() - 1;
        for i in 0..poly.len() {
            let (a, b) = (poly[i], poly[j]);
            if (a.y > pt.y) != (b.y > pt.y) {
                let x = a.x + (pt.y - a.y) * (b.x - a.x) / (b.y - a.y);
                if pt.x < x {
                    inside = !inside;
                }
            }
            j = i;
        }
        inside
    }

    fn in_any(pieces: &[Vec<Pos2>], pt: Pos2) -> bool {
        pieces.iter().any(|p| contains(p, pt))
    }

    /// Point-in-triangle (inclusive of edges), for the tessellation tests.
    fn in_tri(p: Pos2, a: Pos2, b: Pos2, c: Pos2) -> bool {
        let s = |p1: Pos2, p2: Pos2, p3: Pos2| {
            (p1.x - p3.x) * (p2.y - p3.y) - (p2.x - p3.x) * (p1.y - p3.y)
        };
        let (d1, d2, d3) = (s(p, a, b), s(p, b, c), s(p, c, a));
        let neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
        let pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
        !(neg && pos)
    }

    #[test]
    fn stacked_nodes_keep_a_grid_gap() {
        // Shipped Power Flow geometry (s=1): the solar box is tall
        // (4 string bars) and its y=0.22 anchor clamps it to the top
        // of the diagram, leaving ~3 px to the generator below.
        let bounds = Rect::from_min_size(Pos2::new(172.0, 50.0), Vec2::new(852.0, 344.0));
        let mut rects = vec![
            Rect::from_min_size(Pos2::new(193.0, 52.0), Vec2::new(230.0, 172.0)),
            Rect::from_min_size(Pos2::new(193.0, 227.0), Vec2::new(230.0, 114.0)),
        ];
        assert!((rects[1].min.y - rects[0].max.y - 3.0).abs() < 0.01);
        enforce_vertical_gaps(&mut rects, bounds, 6.0, 2.0);
        assert!((rects[1].min.y - rects[0].max.y - 6.0).abs() < 0.01);
        // Solar unmoved (generator had room below); both still
        // inside the diagram.
        assert!((rects[0].min.y - 52.0).abs() < 0.01);
        assert!(rects[1].max.y <= bounds.max.y - 2.0);
        // The real Power Flow has a third box (the inverter) sitting
        // between them in y order but in another column — an
        // adjacent-only pass silently did nothing there. The gap
        // must still be enforced with it present.
        let mut with_inverter = vec![
            Rect::from_min_size(Pos2::new(193.0, 52.0), Vec2::new(230.0, 172.0)),
            Rect::from_min_size(Pos2::new(193.0, 227.0), Vec2::new(230.0, 114.0)),
            Rect::from_min_size(Pos2::new(482.8, 106.8), Vec2::new(230.0, 196.0)),
        ];
        enforce_vertical_gaps(&mut with_inverter, bounds, 6.0, 2.0);
        assert!((with_inverter[1].min.y - with_inverter[0].max.y - 6.0).abs() < 0.01);
        assert!((with_inverter[2].min.y - 106.8).abs() < 0.01);
        // Boxes in different columns are left alone.
        let mut apart = vec![
            Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(100.0, 100.0)),
            Rect::from_min_size(Pos2::new(200.0, 50.0), Vec2::new(100.0, 100.0)),
        ];
        enforce_vertical_gaps(&mut apart, bounds, 6.0, 2.0);
        assert_eq!(apart[1].min.y, 50.0);
    }

    #[test]
    fn elbow_pieces_cover_the_elbow_but_not_the_notch() {
        // Shipped elbow geometry: bar 28, pillar 88, outer 44, inner 22.
        let rect = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(166.0, 94.0));
        let pieces = elbow_pieces(rect, layout::ElbowCorner::TopLeft, 28.0, 88.0, 44.0, 22.0);
        assert_eq!(pieces.len(), 3);
        // Bar and pillar interiors are covered.
        assert!(in_any(&pieces, Pos2::new(120.0, 14.0)));
        assert!(in_any(&pieces, Pos2::new(44.0, 60.0)));
        // The inner corner is curved, not a diagonal: the notch point
        // the old fan fill covered (120, 45) must be in no piece...
        assert!(!in_any(&pieces, Pos2::new(120.0, 45.0)));
        // ...while a point just outside the inner arc, in the corner
        // square, is part of the fillet lens.
        assert!(in_any(&pieces, Pos2::new(90.0, 30.0)));
        // The rounded outer corner cuts the top-left square: the bar
        // is on the arc-centre side, so (10, 5) is cut away while
        // (30, 10) is inside the bar.
        assert!(!in_any(&pieces, Pos2::new(10.0, 5.0)));
        assert!(in_any(&pieces, Pos2::new(30.0, 10.0)));
        // Mirrored corner: same claims, mirrored in x.
        let mirrored = elbow_pieces(rect, layout::ElbowCorner::TopRight, 28.0, 88.0, 44.0, 22.0);
        assert!(!in_any(&mirrored, Pos2::new(46.0, 45.0)));
        assert!(in_any(&mirrored, Pos2::new(76.0, 30.0)));
        assert!(in_any(&mirrored, Pos2::new(46.0, 14.0)));
        // The outer arc must run the full 90° into the pillar's
        // edge: the sliver between the clipped arc and the full arc
        // (e.g. (1, 30) / (0, 36) — inside the old plain-rect
        // pillar, outside the true two-arc shape) stays empty, or
        // the elbow kinks where the arc meets the bar's edge. Same
        // claim, mirrored, for every corner.
        assert!(!in_any(&pieces, Pos2::new(1.0, 30.0)));
        assert!(!in_any(&pieces, Pos2::new(0.0, 36.0)));
        assert!(in_any(&pieces, Pos2::new(1.0, 40.0)));
        assert!(!in_any(&mirrored, Pos2::new(165.0, 30.0)));
        assert!(!in_any(&mirrored, Pos2::new(166.0, 36.0)));
        let bottom = elbow_pieces(
            rect,
            layout::ElbowCorner::BottomLeft,
            28.0,
            88.0,
            44.0,
            22.0,
        );
        assert!(!in_any(&bottom, Pos2::new(1.0, 64.0)));
        assert!(!in_any(&bottom, Pos2::new(0.0, 58.0)));
        assert!(in_any(&bottom, Pos2::new(1.0, 54.0)));
        // Bottom inner corner: same curvature claims, mirrored in y.
        assert!(!in_any(&bottom, Pos2::new(120.0, 49.0)));
        assert!(in_any(&bottom, Pos2::new(90.0, 64.0)));
        let bottom_right = elbow_pieces(
            rect,
            layout::ElbowCorner::BottomRight,
            28.0,
            88.0,
            44.0,
            22.0,
        );
        assert!(!in_any(&bottom_right, Pos2::new(165.0, 64.0)));
        assert!(!in_any(&bottom_right, Pos2::new(166.0, 58.0)));
        assert!(!in_any(&bottom_right, Pos2::new(46.0, 49.0)));
        assert!(in_any(&bottom_right, Pos2::new(76.0, 64.0)));
    }

    #[test]
    fn status_rows_stay_inside_a_short_box() {
        // The Devices detail panel: 3 rows in a 2-row-high box.
        let body_h = 64.0;
        let n = 3;
        for i in 0..n {
            let c = status_row_center(0.0, body_h, n, i);
            // A 16 px line centred on the row centre stays inside.
            assert!(c - 8.0 >= 0.0);
            assert!(c + 8.0 <= body_h);
        }
        assert!((status_row_center(0.0, 64.0, 3, 2) - 53.3333).abs() < 0.01);
    }

    #[test]
    fn flow_offset_decreases_with_time() {
        // Duration 1 s, period 12 px: t=0 → 0, t=0.25 → 9, t=0.5 → 6.
        assert!((flow_anim_offset(0.0, 1.0, 12.0) - 0.0).abs() < 1e-6);
        assert!((flow_anim_offset(0.25, 1.0, 12.0) - 9.0).abs() < 1e-6);
        assert!((flow_anim_offset(0.5, 1.0, 12.0) - 6.0).abs() < 1e-6);
        assert!((flow_anim_offset(1.0, 1.0, 12.0) - 0.0).abs() < 1e-6);
    }

    #[test]
    fn theme_labels_map_to_ids() {
        for (label, id) in [
            ("Picard", "picard"),
            ("Classic", "classic"),
            ("Nemesis Blue", "nemesis-blue"),
            ("Lower Decks", "lower-decks"),
            ("Lower Decks PADD", "lower-decks-padd"),
            ("Voyager", "voyager"),
        ] {
            assert_eq!(theme_id_for_label(label), Some(id));
        }
        assert_eq!(theme_id_for_label("Red Alert"), None);
        assert_eq!(theme_id_for_label(""), None);
    }

    #[test]
    fn fit_to_width_shrinks_only_when_needed() {
        // "28.4 kWh" at 36 px measured ~179 px, panel allows ~150.
        assert!((fit_to_width(36.0, 178.6, 149.6, 10.0) - 30.16).abs() < 0.05);
        assert_eq!(fit_to_width(36.0, 100.0, 149.6, 10.0), 36.0);
        assert_eq!(fit_to_width(36.0, 0.0, 149.6, 10.0), 36.0);
        assert_eq!(fit_to_width(12.0, 500.0, 100.0, 10.0), 10.0);
    }

    #[test]
    fn battery_node_grows_for_pack_gauges() {
        let plain = node_box_height(PowerFlowNodeKind::Battery, 0, 30.0, 14.0, 0, 0, 1.0);
        let with_packs = node_box_height(PowerFlowNodeKind::Battery, 0, 30.0, 14.0, 0, 10, 1.0);
        assert!((with_packs - plain - PACK_STRIP_H).abs() < 1e-6);
        // Other kinds ignore the pack count.
        let solar = node_box_height(PowerFlowNodeKind::Solar, 0, 30.0, 14.0, 0, 10, 1.0);
        let solar_plain = node_box_height(PowerFlowNodeKind::Solar, 0, 30.0, 14.0, 0, 0, 1.0);
        assert!((solar - solar_plain).abs() < 1e-6);
    }

    #[test]
    fn node_box_height_covers_drawn_content_at_any_scale() {
        // Regression: the height used unscaled design constants while
        // the draw code laid the contents out scaled, so at s > 1 the
        // solar string bars spilled out the bottom of the box, the
        // generator's value ran into its state line, and the pack
        // strip was clipped. The box must cover the drawn stack —
        // header + value + secondary + extras + the state line's room
        // at the bottom — at every scale the app runs at.
        for s in [1.0f32, 1.8, 2.4] {
            let value_size = 30.0 * s;
            let sublabel_size = 14.0 * s;
            let state_room = (sublabel_size - 2.0 * s) + 8.0 * s;
            let base_stack = 24.0 * s + value_size * 1.15 + sublabel_size * 1.5;
            // Solar, 4 strings: the last row ends at
            // base + 4s + 4*13s and the state line needs its room.
            let solar = node_box_height(
                PowerFlowNodeKind::Solar,
                0,
                value_size,
                sublabel_size,
                4,
                0,
                s,
            );
            assert!(
                solar >= base_stack + (4.0 * s + 4.0 * 13.0 * s) + state_room,
                "s={s} solar box {solar} too short for its strings"
            );
            // Generator (plain load node): value and state must not meet.
            let gen = node_box_height(
                PowerFlowNodeKind::Load,
                0,
                value_size,
                sublabel_size,
                0,
                0,
                s,
            );
            assert!(
                gen >= base_stack + state_room,
                "s={s} generator box {gen} too short for value + state"
            );
            // Battery, 10 packs: the strip ends 4s + 42.5s below the
            // secondary (number 9s, bar at +13s, % at +31s).
            let batt = node_box_height(
                PowerFlowNodeKind::Battery,
                0,
                value_size,
                sublabel_size,
                0,
                10,
                s,
            );
            assert!(
                batt >= base_stack + (4.0 * s + 42.5 * s) + state_room,
                "s={s} battery box {batt} too short for its pack strip"
            );
            // Inverter, 4 wrapped spec lines: icon + value +
            // secondary + 4 spec lines + state room.
            let inv = node_box_height(
                PowerFlowNodeKind::Inverter,
                4,
                value_size,
                sublabel_size,
                0,
                0,
                s,
            );
            assert!(
                inv >= base_stack + 36.0 * s + 4.0 * sublabel_size * 1.5 + state_room,
                "s={s} inverter box {inv} too short for 4 spec lines"
            );
        }
    }

    #[test]
    fn inverter_spec_lines_wrap_to_the_box() {
        // The two RX-12K nameplate lines are wider than the box, so
        // they must wrap (never truncate) onto more lines inside a
        // taller box.
        for s in [1.0f32, 1.8] {
            let max_w = 230.0 * s - 16.0 * s;
            let wrapped =
                wrap_spec_lines(&inverter_spec_lines(Some("RX-12K"), None), max_w, 14.0 * s);
            assert!(
                wrapped.len() > 2,
                "s={s} spec lines did not wrap: {wrapped:?}"
            );
            for line in &wrapped {
                assert!(
                    line.chars().count() as f32 * 14.0 * s * CHAR_W <= max_w,
                    "s={s} wrapped line still too wide: {line:?}"
                );
            }
            // Nothing is lost: the wrapped lines rejoin to the originals.
            let original = inverter_spec_lines(Some("RX-12K"), None);
            assert_eq!(wrapped.join(" · "), original.join(" · "));
        }
        // A line that already fits is left alone.
        let short = wrap_spec_lines(&["BATT 228 A".to_string()], 214.0, 14.0);
        assert_eq!(short, vec!["BATT 228 A".to_string()]);
    }

    /// Regression test: the elbow pieces must tessellate cleanly.
    /// Two separate bugs painted a stray triangle across the notch
    /// (the inner "diagonal"): duplicate consecutive vertices, and a
    /// 180° spike where the outer arc doubled back up the bar's left
    // edge, whose miter join exploded into a feathered vertex ~30 px
    // out. Both are caught here: no NaN mesh vertices, no triangle
    /// covering a point that must stay empty, no duplicate vertices.
    #[test]
    fn elbow_tessellation_has_no_stray_triangles() {
        use egui::epaint::{PathShape, TessellationOptions, Tessellator};
        // All four corners, at the 1024x600 design scale and at a
        // maximized-laptop scale (s=1.8), and at pixel ratios 1 and 2:
        // the bottom corners are y-mirrored (reversed winding), and a
        // tessellator fault that only shows up mirrored or scaled is
        // exactly the kind of thing that ships while the s=1 top-left
        // screenshot looks fine.
        let corners = [
            layout::ElbowCorner::TopLeft,
            layout::ElbowCorner::TopRight,
            layout::ElbowCorner::BottomLeft,
            layout::ElbowCorner::BottomRight,
        ];
        for corner in corners {
            for s in [1.0f32, 1.8] {
                let rect = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(166.0 * s, 94.0 * s));
                let pieces = elbow_pieces(rect, corner, 28.0 * s, 88.0 * s, 44.0 * s, 22.0 * s);
                // Notch probes: points inside the inner quarter-disk
                // (must stay empty) for each corner, scaled.
                let mx = matches!(
                    corner,
                    layout::ElbowCorner::TopRight | layout::ElbowCorner::BottomRight
                );
                let my = matches!(
                    corner,
                    layout::ElbowCorner::BottomLeft | layout::ElbowCorner::BottomRight
                );
                let probe_base = [
                    Pos2::new(100.0, 40.0),
                    Pos2::new(110.0, 42.0),
                    Pos2::new(120.0, 35.0),
                    Pos2::new(92.0, 45.0),
                ];
                let probe: Vec<Pos2> = probe_base
                    .iter()
                    .map(|p| {
                        Pos2::new(
                            if mx { 166.0 - p.x } else { p.x } * s,
                            if my { 94.0 - p.y } else { p.y } * s,
                        )
                    })
                    .collect();
                for pixel_ratio in [1.0f32, 2.0] {
                    let mut tess = Tessellator::new(
                        pixel_ratio,
                        TessellationOptions::default(),
                        [1024, 1024],
                        Vec::new(),
                    );
                    for (pi, piece) in pieces.iter().enumerate() {
                        for w in piece.windows(2) {
                            assert!(
                                (w[0] - w[1]).length() > 1e-4,
                                "{corner:?} s={s} px={pixel_ratio} piece {pi} has duplicate consecutive vertices {w:?}"
                            );
                        }
                        let shape = PathShape {
                            points: piece.clone(),
                            closed: true,
                            fill: Color32::WHITE,
                            stroke: Default::default(),
                        };
                        let mut mesh = egui::epaint::Mesh::default();
                        tess.tessellate_shape(egui::Shape::Path(shape), &mut mesh);
                        for v in &mesh.vertices {
                            assert!(
                                v.pos.x.is_finite() && v.pos.y.is_finite(),
                                "{corner:?} s={s} px={pixel_ratio} piece {pi} tessellated to a non-finite vertex {v:?}"
                            );
                        }
                        for t in mesh.indices.chunks_exact(3) {
                            let (a, b, c) = (
                                mesh.vertices[t[0] as usize].pos,
                                mesh.vertices[t[1] as usize].pos,
                                mesh.vertices[t[2] as usize].pos,
                            );
                            for pt in &probe {
                                assert!(
                                    !in_tri(*pt, a, b, c),
                                    "{corner:?} s={s} px={pixel_ratio} piece {pi} triangle ({a:?}, {b:?}, {c:?}) covers notch probe {pt:?}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn elbow_tessellation_has_no_stray_triangles_single() {
        use egui::epaint::{PathShape, TessellationOptions, Tessellator};
        let rect = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(166.0, 94.0));
        let pieces = elbow_pieces(rect, layout::ElbowCorner::TopLeft, 28.0, 88.0, 44.0, 22.0);
        let mut tess = Tessellator::new(
            1.0,
            TessellationOptions::default(),
            [1024, 1024],
            Vec::new(),
        );
        // Points in the notch (the empty square between bar and
        // pillar, inside the inner arc): must stay unpainted.
        let probe = [
            Pos2::new(100.0, 40.0),
            Pos2::new(110.0, 42.0),
            Pos2::new(120.0, 35.0),
            Pos2::new(92.0, 45.0),
        ];
        for (pi, piece) in pieces.iter().enumerate() {
            for w in piece.windows(2) {
                assert!(
                    (w[0] - w[1]).length() > 1e-4,
                    "piece {pi} has duplicate consecutive vertices {w:?}"
                );
            }
            let shape = PathShape {
                points: piece.clone(),
                closed: true,
                fill: Color32::WHITE,
                stroke: Default::default(),
            };
            let mut mesh = egui::epaint::Mesh::default();
            tess.tessellate_shape(egui::Shape::Path(shape), &mut mesh);
            for v in &mesh.vertices {
                assert!(
                    v.pos.x.is_finite() && v.pos.y.is_finite(),
                    "piece {pi} tessellated to a non-finite vertex {v:?}"
                );
            }
            for t in mesh.indices.chunks_exact(3) {
                let (a, b, c) = (
                    mesh.vertices[t[0] as usize].pos,
                    mesh.vertices[t[1] as usize].pos,
                    mesh.vertices[t[2] as usize].pos,
                );
                for pt in probe {
                    assert!(
                        !in_tri(pt, a, b, c),
                        "piece {pi} triangle ({a:?}, {b:?}, {c:?}) covers notch probe {pt:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn elbow_inner_arc_stays_curved_at_all_scales() {
        // Regression: the bottom-left inner corner rendered as a
        // straight diagonal on the laptop (pixels_per_point 2) while
        // the VM (ppp 1) showed a true curve. The mirrored lens was
        // reversed by the tessellator, moving the fan hub to a cusp
        // arc endpoint whose miter normal explodes (~53 long); the
        // hub's displacement then cut a straight-edged crescent
        // across the inner arc, up to ~5 design px beyond it. The
        // crescent probes below sit inside the disk (the empty
        // cut-out, r < 22 from the arc centre), where no solid
        // triangle may ever reach — at either scale or pixel ratio,
        // for any corner. They sit on the diagonal band the displaced
        // fan paints across the inner arc: confirmed covered by the
        // pre-fix mesh and clear of the fixed mesh at ppp 2 (both
        // scales) and at s=1.8 ppp 1, and clear of the pillar (x > 90)
        // and the bar (y > 28).
        use egui::epaint::{PathShape, TessellationOptions, Tessellator};
        let corners = [
            layout::ElbowCorner::TopLeft,
            layout::ElbowCorner::TopRight,
            layout::ElbowCorner::BottomLeft,
            layout::ElbowCorner::BottomRight,
        ];
        // Probes in the top-left frame (arc centre (110,50), r=22):
        // (98,35) r=19.2, (100,33.5) r=19.3, (102,32) r=19.7.
        let probes = [
            Pos2::new(98.0, 35.0),
            Pos2::new(100.0, 33.5),
            Pos2::new(102.0, 32.0),
        ];
        for corner in corners {
            let mx = matches!(
                corner,
                layout::ElbowCorner::TopRight | layout::ElbowCorner::BottomRight
            );
            let my = matches!(
                corner,
                layout::ElbowCorner::BottomLeft | layout::ElbowCorner::BottomRight
            );
            // The lens fans from its corner vertex: piece 2, vertex 0.
            let corner_pt = Pos2::new(
                if mx { 166.0 - 88.0 } else { 88.0 },
                if my { 94.0 - 28.0 } else { 28.0 },
            );
            for s in [1.0f32, 1.8] {
                let rect = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(166.0 * s, 94.0 * s));
                let pieces = elbow_pieces(rect, corner, 28.0 * s, 88.0 * s, 44.0 * s, 22.0 * s);
                // The lens fans from its corner vertex: piece 2,
                // vertex 0. (Approximate: the mirrored corner is
                // computed through a different float path than
                // corner_pt * s, so exact equality fails at s=1.8.)
                let want = corner_pt * s;
                assert!(
                    (pieces[2][0] - want).length() < 0.01,
                    "{corner:?} s={s} lens does not fan from its corner: got {:?}, want {want:?}",
                    pieces[2][0]
                );
                let probe: Vec<Pos2> = probes
                    .iter()
                    .map(|p| {
                        Pos2::new(
                            if mx { 166.0 - p.x } else { p.x },
                            if my { 94.0 - p.y } else { p.y },
                        ) * s
                    })
                    .collect();
                for pixel_ratio in [1.0f32, 2.0] {
                    let mut tess = Tessellator::new(
                        pixel_ratio,
                        TessellationOptions::default(),
                        [1024, 1024],
                        Vec::new(),
                    );
                    for (pi, piece) in pieces.iter().enumerate() {
                        let shape = PathShape {
                            points: piece.clone(),
                            closed: true,
                            fill: Color32::WHITE,
                            stroke: Default::default(),
                        };
                        let mut mesh = egui::epaint::Mesh::default();
                        tess.tessellate_shape(egui::Shape::Path(shape), &mut mesh);
                        for t in mesh.indices.chunks_exact(3) {
                            let vs: [egui::epaint::Vertex; 3] = [
                                mesh.vertices[t[0] as usize],
                                mesh.vertices[t[1] as usize],
                                mesh.vertices[t[2] as usize],
                            ];
                            // Only the solid fill can paint the
                            // crescent; the feather fringe is transparent.
                            if !vs.iter().all(|v| v.color == Color32::WHITE) {
                                continue;
                            }
                            let (a, b, c) = (vs[0].pos, vs[1].pos, vs[2].pos);
                            for pt in &probe {
                                assert!(
                                    !in_tri(*pt, a, b, c),
                                    "{corner:?} s={s} px={pixel_ratio} piece {pi} solid triangle ({a:?}, {b:?}, {c:?}) covers crescent probe {pt:?}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}
