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
    self, Binding, BindingSource, BindingStatus, ColorToken, GridGeom, LayoutDoc, ThemePalette,
    Widget, WidgetKind,
};
use crate::layout_controls::{self, ControlAction};
use crate::lcars::{self, AlertMode};
use egui::{Align2, Color32, Painter, Pos2, Rect, Vec2};
use serde_json::Value;
use std::collections::HashMap;

// Studio panel colours (not theme tokens — fixed in the renderer).
mod alerts;
mod content;
mod lists;
mod power_flow;
mod shapes;
#[cfg(test)]
mod tests;
mod text;
mod theme;
mod widgets;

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
    compiled: &HashMap<String, layout::CompiledPath>,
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
            match snapshot
                .and_then(|s| layout::resolve_binding_compiled(s, b, compiled.get(&b.path)))
            {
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
    let pal = theme::device_theme_palette(&doc.config);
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
        compiled: &doc.compiled_paths,
    };
    // Paint order = array order (z-order); flow-lines render last as
    // an overlay spanning their endpoints.
    for w in doc.visible_widgets() {
        if w.widget_type == WidgetKind::FlowLine {
            continue;
        }
        draw_widget(ui, &p, &ctx, doc, w, &mut outcome);
    }
    for w in doc.visible_widgets() {
        if w.widget_type == WidgetKind::FlowLine {
            content::draw_flow_line(&p, &ctx, doc, w);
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
            text::text_bold(
                &p,
                r.center(),
                Align2::CENTER_CENTER,
                &text::truncate(notice, w - 20.0 * s, font),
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
    /// The doc's precompiled binding paths (Phase 2.2).
    compiled: &'a HashMap<String, layout::CompiledPath>,
}

impl<'a> Ctx<'a> {
    fn rect(&self, w: &Widget) -> Rect {
        (self.map)(self.geom.widget_rect(w))
    }
    fn token(&self, t: ColorToken) -> Color32 {
        self.pal.token(t)
    }
    fn live(&self, b: Option<&Binding>) -> Live {
        live_value(b, self.data.snapshot, self.data.fresh, self.compiled)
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
        let label = format!("THEME: {} — TAP TO CHANGE", cur.label().to_uppercase());
        widgets::draw_button_label(p, ctx, w, rect, &label);
        return;
    }
    match w.widget_type {
        WidgetKind::Elbow => shapes::draw_elbow(p, ctx, w, rect),
        WidgetKind::Bar => widgets::draw_bar(p, ctx, w, rect),
        WidgetKind::TextBar => widgets::draw_text_bar(p, ctx, w, rect),
        WidgetKind::BarPanel => widgets::draw_bar_panel(p, ctx, w, rect),
        WidgetKind::Cap => widgets::draw_cap(p, ctx, w, rect),
        WidgetKind::Button => widgets::draw_wired_button(ui, p, ctx, w, rect, outcome, false),
        WidgetKind::FlatsideButton => {
            widgets::draw_wired_button(ui, p, ctx, w, rect, outcome, true)
        }
        WidgetKind::ButtonGroup => widgets::draw_button_group(ui, p, ctx, w, rect, outcome),
        WidgetKind::Slider => widgets::draw_wired_slider(ui, p, ctx, w, rect, outcome),
        WidgetKind::Toggle => widgets::draw_wired_toggle(ui, p, ctx, w, rect, outcome),
        WidgetKind::Readout => widgets::draw_readout(p, ctx, w, rect, false),
        WidgetKind::HeroReadout => widgets::draw_readout(p, ctx, w, rect, true),
        WidgetKind::BarGraph => widgets::draw_bar_graph(p, ctx, w, rect),
        WidgetKind::Gauge => widgets::draw_gauge(p, ctx, w, rect),
        WidgetKind::StatusList => lists::draw_status_list(ui, p, ctx, w, rect, outcome),
        WidgetKind::StatusStrip => lists::draw_status_strip(p, ctx, w, rect),
        WidgetKind::LineChart => lists::draw_line_chart(p, ctx, w, rect),
        WidgetKind::PowerFlow => power_flow::draw_power_flow(p, ctx, w, rect),
        WidgetKind::PowerNode => power_flow::draw_power_node_widget(p, ctx, w, rect),
        WidgetKind::AlertSymbol => alerts::draw_alert_symbol(p, ctx, w, rect),
        WidgetKind::Group => content::draw_group(p, ctx, w, rect, doc),
        WidgetKind::Heading | WidgetKind::Blockquote => content::draw_text_block(p, ctx, w, rect),
        WidgetKind::Clock => content::draw_clock(p, ctx, w, rect),
        WidgetKind::BulletList => content::draw_bullet_list(p, ctx, w, rect),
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
    shapes::path_fill(
        p,
        shapes::rr_path(rect, 10.0 * ctx.s, 10.0 * ctx.s, 10.0 * ctx.s, 10.0 * ctx.s),
        theme::PANEL_BG,
    );
    p.rect_stroke(
        rect,
        10.0 * ctx.s,
        egui::Stroke::new(2.0 * ctx.s, primary),
        egui::StrokeKind::Middle,
    );
    text::text_bold(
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
