//! LCARdS Studio layout JSON (v2) loader for OpenSolarPi.
//!
//! The contract is the Studio's `layout-schema.md` (Phase 8) and its zod
//! source of truth `src/utils/layoutSchema.ts`: a document is
//! `{ version?: 1|2, target?: "opensolarpi", config, widgets[] }`.
//! Unknown keys are stripped on parse (serde ignores them, like zod),
//! but anything the schema *does* know is validated strictly: a bad
//! version, unknown widget type / colour token / enum value, out-of
//! range number, duplicate widget id, or dangling flow-line / group /
//! edge reference is rejected with named issues — never silently
//! accepted. `parse_layout` returns every issue it found, so a broken
//! file can be fixed in one pass.
//!
//! Live-data bindings (Phase 6) resolve against the daemon's
//! `/api/v1/metrics` snapshot (`SiteSnapshot`): dot-paths with `[n]`
//! indexes, e.g. `totals.pv_power_w`, `inverters[0].mppts[2].power_w`,
//! `battery_bank.soc_pct`, `system.cpu_temp_c`. A binding that cannot
//! resolve — or a snapshot older than 5 s — renders as `—`, never a
//! frozen number (schema §5.1). CPU usage binds as
//! `system.cpu_usage_pct` (Phase 3: /proc/stat delta, `None` on the
//! first sample, so a fresh daemon shows `—` until the second poll).
//!
//! Control wiring (Phase 4 #25, see `layout_controls`): a toggle /
//! slider may carry `configPath` (`offgrid.*` | `app.*` |
//! `plugins.*` → the matching config endpoint, fetch-modify-save)
//! and a button may carry `action` (`ags:start` | `ags:stop` |
//! `ags:exercise` | `save` | `ota:rollback`). Both are validated
//! strictly — an unknown path or action is a parse issue, never a
//! button that looks live and writes nowhere.
//!
//! Theme palettes are the Studio's exact token hexes
//! (`src/data/themes.ts`, extracted from the LCARS-26 SDK CSS), so a
//! layout renders in the Studio's colours, not the egui app's own
//! palette mapping.

use egui::Color32;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// All validation issues found in one document, in document order.
#[derive(Debug, Clone)]
pub struct LayoutError {
    pub issues: Vec<String>,
}

impl LayoutError {
    pub fn single(issue: impl Into<String>) -> Self {
        LayoutError {
            issues: vec![issue.into()],
        }
    }
}

impl std::fmt::Display for LayoutError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "invalid layout: {}", self.issues.join("; "))
    }
}

impl std::error::Error for LayoutError {}

pub type LayoutResult<T> = Result<T, LayoutError>;

// ---------------------------------------------------------------------------
// Enums (serde names match the schema exactly; an unknown value is a
// parse error naming the value, per the "never silently accept" rule)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ThemeId {
    Classic,
    Picard,
    Voyager,
    LowerDecks,
    LowerDecksPadd,
    NemesisBlue,
    RedAlert,
    Custom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ColorToken {
    Primary,
    Secondary,
    Accent,
    Info,
    Highlight,
    Muted,
    Ice,
    Alert,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WidgetType {
    Elbow,
    Bar,
    TextBar,
    BarPanel,
    Cap,
    Button,
    FlatsideButton,
    ButtonGroup,
    Keypad,
    Dpad,
    AlertSymbol,
    Slider,
    Toggle,
    Accordion,
    Readout,
    BarGraph,
    Gauge,
    Cascade,
    StatusList,
    BulletList,
    Schematic,
    ImageFrame,
    Emblem,
    Clock,
    Heading,
    Blockquote,
    PowerFlow,
    PowerNode,
    FlowLine,
    Group,
    HeroReadout,
    StatusStrip,
    LineChart,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ElbowCorner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    HeaderContained,
    FooterContained,
    HeaderOpen,
    FooterOpen,
    DiagonalCapLeft,
    DiagonalCapRight,
    DiagonalCapFooterLeft,
    DiagonalCapFooterRight,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CapStyle {
    Pill,
    Left,
    Right,
    Square,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ElbowStyle {
    Simple,
    Segmented,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Orientation {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NotchPosition {
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SoundPreset {
    Beep1,
    Beep2,
    Beep3,
    Beep4,
    PicardKey,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BindingSource {
    Demo,
    Opensolarpi,
    HomeAssistant,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BindingFormat {
    Number,
    Percent,
    Word,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ItemStatus {
    Nominal,
    Caution,
    Alert,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PowerFlowNodeKind {
    Solar,
    Battery,
    Inverter,
    Generator,
    Load,
    Grid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PowerFlowNodeState {
    Active,
    Idle,
    Standby,
    Fault,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PowerFlowPreset {
    SolarHome,
    SolarBattery,
    GridTied,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PowerNodeRole {
    Source,
    Sink,
    Storage,
    Converter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Face {
    Top,
    Bottom,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AlertCondition {
    Red,
    Yellow,
    Blue,
    Green,
    Gray,
    Black,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AlertDisplay {
    Symbol,
    Band,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AlertBandStyle {
    Sweep,
    Crawl,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DpadSegmentId {
    Up,
    Down,
    Left,
    Right,
    UpLeft,
    UpRight,
    DownLeft,
    DownRight,
    Center,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SchematicPreset {
    Msd,
    WarpCore,
    Sensors,
    DeckPlan,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub enum ChartTimeRange {
    #[serde(rename = "1h")]
    H1,
    #[serde(rename = "6h")]
    H6,
    #[serde(rename = "24h")]
    H24,
    #[serde(rename = "7d")]
    D7,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Target {
    Opensolarpi,
}

// ---------------------------------------------------------------------------
// Document model (field-for-field with layoutSchema.ts; unknown keys
// are ignored by serde, exactly as zod strips them)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Thresholds {
    pub warn: Option<f64>,
    pub alert: Option<f64>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Binding {
    pub source: BindingSource,
    pub path: String,
    pub format: Option<BindingFormat>,
    pub unit: Option<String>,
    pub decimals: Option<u32>,
    pub scale: Option<f64>,
    pub thresholds: Option<Thresholds>,
}

/// A power-flow node's binding: a structured binding, or the legacy
/// Phase 3/5 free-text path (a plain string), migrated on import to
/// `{ source: "demo", path }` exactly like the Studio does.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum NodeBinding {
    Structured(Binding),
    Legacy(String),
}

impl NodeBinding {
    pub fn as_binding(&self) -> Binding {
        match self {
            NodeBinding::Structured(b) => b.clone(),
            NodeBinding::Legacy(p) => Binding {
                source: BindingSource::Demo,
                path: p.clone(),
                format: None,
                unit: None,
                decimals: None,
                scale: None,
                thresholds: None,
            },
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ButtonGroupItem {
    pub id: String,
    pub label: String,
    pub code: String,
    pub color: ColorToken,
    pub active: Option<bool>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BarGraphDatum {
    pub label: String,
    pub value: f64,
    pub color: ColorToken,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusListItem {
    pub id: String,
    pub label: String,
    pub value: String,
    pub status: ItemStatus,
    pub color: ColorToken,
    pub binding: Option<Binding>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccordionItem {
    pub id: String,
    pub title: String,
    pub content: String,
    pub open: Option<bool>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BulletItem {
    pub id: String,
    pub text: String,
    pub color: ColorToken,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PowerFlowNode {
    pub id: String,
    pub label: String,
    pub sublabel: Option<String>,
    pub kind: PowerFlowNodeKind,
    pub value: f64,
    pub unit: Option<String>,
    pub secondary_value: Option<f64>,
    pub secondary_unit: Option<String>,
    pub state: PowerFlowNodeState,
    pub binding: Option<NodeBinding>,
    pub model: Option<String>,
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PowerFlowEdge {
    pub from: String,
    pub to: String,
    pub label: Option<String>,
    pub animated: Option<bool>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DpadSegment {
    pub id: DpadSegmentId,
    pub label: String,
    pub active: Option<bool>,
    pub color: Option<ColorToken>,
    pub inactive_color: Option<ColorToken>,
    pub binding: Option<Binding>,
    pub action: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LineChartSeries {
    pub id: String,
    pub label: String,
    pub color: ColorToken,
    pub values: Option<Vec<f64>>,
    pub binding: Option<Binding>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RenderHint {
    #[serde(rename = "component")]
    Component {
        target: PwaTarget,
        component: String,
        note: Option<String>,
    },
    #[serde(rename = "chrome")]
    Chrome { note: String },
    #[serde(rename = "unmapped")]
    Unmapped { reason: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PwaTarget {
    Pwa,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenColors {
    pub primary: String,
    pub secondary: String,
    pub accent: String,
    pub info: String,
    pub highlight: String,
    pub muted: String,
    pub ice: String,
    pub alert: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenLabels {
    pub primary: String,
    pub secondary: String,
    pub accent: String,
    pub info: String,
    pub highlight: String,
    pub muted: String,
    pub ice: String,
    pub alert: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomTheme {
    pub id: String,
    pub name: String,
    pub era: String,
    pub background: String,
    pub text_on_dark: String,
    pub text_on_block: String,
    pub default_sound: SoundPreset,
    pub colors: TokenColors,
    pub color_labels: TokenLabels,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TypeScale {
    pub base: f64,
    pub ratio: f64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CanvasConfig {
    pub title: String,
    pub columns: u32,
    pub rows: u32,
    pub row_height: u32,
    pub gap: u32,
    pub theme_id: ThemeId,
    pub custom_theme: Option<CustomTheme>,
    pub snap_to_grid: Option<bool>,
    pub type_scale: Option<TypeScale>,
    pub target_width: Option<u32>,
    pub target_height: Option<u32>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Widget {
    pub id: String,
    #[serde(rename = "type")]
    pub widget_type: WidgetType,
    pub col: u32,
    pub row: u32,
    pub col_span: u32,
    pub row_span: u32,
    pub col_off: Option<u32>,
    pub row_off: Option<u32>,
    pub col_span_off: Option<u32>,
    pub row_span_off: Option<u32>,
    pub label: String,
    pub sublabel: Option<String>,
    pub code: Option<String>,
    pub entity_id: Option<String>,
    pub binding: Option<Binding>,
    pub color: ColorToken,
    pub secondary_color: Option<ColorToken>,
    pub sound: Option<SoundPreset>,
    pub locked: Option<bool>,
    pub hidden: Option<bool>,
    pub padding: Option<u32>,
    pub opacity: Option<f64>,
    // structure
    pub corner: Option<ElbowCorner>,
    pub elbow_bar_size: Option<u32>,
    pub elbow_pillar_size: Option<u32>,
    pub elbow_style: Option<ElbowStyle>,
    pub elbow_outer_curve: Option<f64>,
    pub elbow_inner_curve: Option<f64>,
    pub elbow_gap: Option<u32>,
    pub elbow_diagonal_angle: Option<f64>,
    pub cap_style: Option<CapStyle>,
    pub orientation: Option<Orientation>,
    pub align: Option<Align>,
    pub notch_position: Option<NotchPosition>,
    // interactive
    pub active: Option<bool>,
    /// Config path this control writes, e.g. `offgrid.ags.enabled`
    /// (see `layout_controls` for the section → endpoint map).
    /// Toggles flip booleans, sliders write numbers; edits stage
    /// locally and flush on the page SAVE button.
    pub config_path: Option<String>,
    /// Button action: `ags:start` | `ags:stop` | `ags:exercise` |
    /// `save` | `ota:rollback` (see `layout_controls::KNOWN_ACTIONS`).
    pub action: Option<String>,
    pub value: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub unit: Option<String>,
    pub on_label: Option<String>,
    pub off_label: Option<String>,
    pub items: Option<Vec<ButtonGroupItem>>,
    pub accordion_items: Option<Vec<AccordionItem>>,
    pub keypad_footer_labels: Option<Vec<String>>,
    pub keypad_buffer: Option<String>,
    // telemetry / display
    pub bars: Option<Vec<BarGraphDatum>>,
    pub status_items: Option<Vec<StatusListItem>>,
    /// Alert-log panel: rows come from GET /api/v1/alerts/events
    /// (real history), not from `status_items`.
    pub alert_log: Option<bool>,
    pub bullet_items: Option<Vec<BulletItem>>,
    pub schematic_preset: Option<SchematicPreset>,
    pub animated: Option<bool>,
    pub cascade_cols: Option<u32>,
    pub cascade_bullets: Option<bool>,
    pub body_text: Option<String>,
    pub image_url: Option<String>,
    // power flow
    pub power_flow_preset: Option<PowerFlowPreset>,
    pub nodes: Option<Vec<PowerFlowNode>>,
    pub edges: Option<Vec<PowerFlowEdge>>,
    pub flow_width_extra: Option<f64>,
    pub flow_alternate_colors: Option<bool>,
    pub flow_show_arrow: Option<bool>,
    pub string_graphs: Option<bool>,
    pub hidden_strings: Option<Vec<u32>>,
    // generic power node
    pub power_node_kind: Option<PowerFlowNodeKind>,
    pub power_node_role: Option<PowerNodeRole>,
    pub power_node_state: Option<PowerFlowNodeState>,
    pub power_node_model: Option<String>,
    pub power_node_spec_lines: Option<Vec<String>>,
    pub power_node_secondary_value: Option<f64>,
    pub power_node_secondary_unit: Option<String>,
    pub power_node_show_icon: Option<bool>,
    pub power_node_show_secondary: Option<bool>,
    pub power_node_show_strings: Option<bool>,
    pub power_node_show_graph: Option<bool>,
    pub power_node_show_state: Option<bool>,
    // flow line
    pub flow_line_from: Option<String>,
    pub flow_line_to: Option<String>,
    pub flow_line_from_face: Option<Face>,
    pub flow_line_to_face: Option<Face>,
    pub flow_line_width_extra: Option<f64>,
    pub flow_line_duration: Option<f64>,
    pub flow_line_speed: Option<f64>,
    pub flow_line_color: Option<ColorToken>,
    pub flow_line_alt_color: Option<ColorToken>,
    pub flow_line_alternate_colors: Option<bool>,
    pub flow_line_show_arrow: Option<bool>,
    // dpad
    pub dpad_segments: Option<Vec<DpadSegment>>,
    pub dpad_show_labels: Option<bool>,
    // alert symbol
    pub alert_condition: Option<AlertCondition>,
    pub alert_text: Option<String>,
    pub sub_text: Option<String>,
    pub alert_speed: Option<f64>,
    pub alert_display: Option<AlertDisplay>,
    pub alert_band_grow: Option<f64>,
    pub alert_band_style: Option<AlertBandStyle>,
    // group
    pub group_children: Option<Vec<String>>,
    pub show_frame_in_preview: Option<bool>,
    // status strip
    pub strip_items: Option<Vec<StatusListItem>>,
    pub show_clock: Option<bool>,
    // line chart
    pub chart_series: Option<Vec<LineChartSeries>>,
    pub chart_time_range: Option<ChartTimeRange>,
    pub chart_show_area: Option<bool>,
    pub chart_show_min_max: Option<bool>,
    // typography (no hard minimum anywhere — warnings only, per Phase 1)
    pub font_size: Option<f64>,
    pub label_size: Option<f64>,
    pub sublabel_size: Option<f64>,
    pub font_size_percent: Option<f64>,
    pub stretch: Option<f64>,
    pub line_height: Option<f64>,
    pub font_weight: Option<u16>,
    pub letter_spacing: Option<f64>,
    // OpenSolarPi export metadata (Phase 8)
    pub render_hint: Option<RenderHint>,
}

impl Widget {
    pub fn is_hidden(&self) -> bool {
        self.hidden.unwrap_or(false)
    }
    /// Primary value font size (px, design space); the widget's own
    /// `fontSize`, else the layout default for its type (see renderer).
    pub fn font_size(&self) -> Option<f64> {
        self.font_size
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutDoc {
    pub version: Option<u8>,
    pub target: Option<Target>,
    pub config: CanvasConfig,
    pub widgets: Vec<Widget>,
}

impl LayoutDoc {
    pub fn title(&self) -> &str {
        &self.config.title
    }
    /// Visible widgets, in paint order (array order = z-order).
    pub fn visible_widgets(&self) -> impl Iterator<Item = &Widget> {
        self.widgets.iter().filter(|w| !w.is_hidden())
    }
    pub fn widget(&self, id: &str) -> Option<&Widget> {
        self.widgets.iter().find(|w| w.id == id)
    }
}

// ---------------------------------------------------------------------------
// Parsing + semantic validation
// ---------------------------------------------------------------------------

/// Parse + validate a layout JSON string. Returns every issue found,
/// so a broken file can be fixed in one pass. The parsed document is
/// stamped to v2 (a v1 input loads unchanged, per the schema).
pub fn parse_layout(json: &str) -> LayoutResult<LayoutDoc> {
    let doc: LayoutDoc = serde_json::from_str(json)
        .map_err(|e| LayoutError::single(format!("JSON parse error: {e}")))?;
    let issues = validate(&doc);
    if issues.is_empty() {
        Ok(doc)
    } else {
        Err(LayoutError { issues })
    }
}

fn check(issues: &mut Vec<String>, ok: bool, msg: String) {
    if !ok {
        issues.push(msg);
    }
}

fn check_range(issues: &mut Vec<String>, what: &str, v: f64, lo: f64, hi: f64) {
    if !(lo..=hi).contains(&v) || v.is_nan() {
        issues.push(format!("{what}: {v} out of range {lo}–{hi}"));
    }
}

/// Semantic validation beyond what serde's types enforce. Mirrors the
/// zod ranges in `layoutSchema.ts` and adds the cross-references zod
/// does not check (duplicate ids, grid bounds, dangling references).
pub fn validate(doc: &LayoutDoc) -> Vec<String> {
    let mut issues = Vec::new();
    if let Some(v) = doc.version {
        check(
            &mut issues,
            v == 1 || v == 2,
            format!("version: unsupported layout version {v} (expected 1 or 2)"),
        );
    }
    let c = &doc.config;
    check_range(&mut issues, "config.columns", c.columns as f64, 1.0, 64.0);
    check_range(&mut issues, "config.rows", c.rows as f64, 1.0, 64.0);
    check_range(
        &mut issues,
        "config.rowHeight",
        c.row_height as f64,
        8.0,
        256.0,
    );
    check_range(&mut issues, "config.gap", c.gap as f64, 0.0, 64.0);
    if let Some(w) = c.target_width {
        check_range(&mut issues, "config.targetWidth", w as f64, 320.0, 3840.0);
    }
    if let Some(h) = c.target_height {
        check_range(&mut issues, "config.targetHeight", h as f64, 240.0, 2160.0);
    }
    if let Some(ts) = &c.type_scale {
        check_range(&mut issues, "config.typeScale.base", ts.base, 8.0, 32.0);
        check(
            &mut issues,
            ts.ratio == 1.2 || ts.ratio == 1.25,
            format!(
                "config.typeScale.ratio: {} (expected 1.2 or 1.25)",
                ts.ratio
            ),
        );
    }
    match (c.theme_id, &c.custom_theme) {
        (ThemeId::Custom, None) => {
            issues.push("config: themeId is 'custom' but no customTheme is present".to_string())
        }
        (_, Some(t)) => {
            for (name, hex) in [
                ("customTheme.background", &t.background),
                ("customTheme.textOnDark", &t.text_on_dark),
                ("customTheme.textOnBlock", &t.text_on_block),
                ("customTheme.colors.primary", &t.colors.primary),
                ("customTheme.colors.secondary", &t.colors.secondary),
                ("customTheme.colors.accent", &t.colors.accent),
                ("customTheme.colors.info", &t.colors.info),
                ("customTheme.colors.highlight", &t.colors.highlight),
                ("customTheme.colors.muted", &t.colors.muted),
                ("customTheme.colors.ice", &t.colors.ice),
                ("customTheme.colors.alert", &t.colors.alert),
            ] {
                check(
                    &mut issues,
                    is_hex_color(hex),
                    format!("{name}: {hex:?} is not a #rrggbb hex colour"),
                );
            }
            check(
                &mut issues,
                !t.id.is_empty(),
                "customTheme.id: must not be empty".to_string(),
            );
            check(
                &mut issues,
                !t.name.is_empty(),
                "customTheme.name: must not be empty".to_string(),
            );
        }
        _ => {}
    }

    let mut ids: HashSet<&str> = HashSet::new();
    for w in &doc.widgets {
        let here = format!("widget '{}'", w.id);
        if !ids.insert(w.id.as_str()) {
            issues.push(format!("{here}: duplicate widget id"));
        }
        if w.id.is_empty() {
            issues.push("widget '(empty id)': id must not be empty".to_string());
        }
        check(&mut issues, w.col >= 1, format!("{here}: col must be >= 1"));
        check(&mut issues, w.row >= 1, format!("{here}: row must be >= 1"));
        check(
            &mut issues,
            w.col_span >= 1,
            format!("{here}: colSpan must be >= 1"),
        );
        check(
            &mut issues,
            w.row_span >= 1,
            format!("{here}: rowSpan must be >= 1"),
        );
        check(
            &mut issues,
            w.col + w.col_span - 1 <= c.columns,
            format!(
                "{here}: col {} + colSpan {} exceeds grid width {}",
                w.col, w.col_span, c.columns
            ),
        );
        check(
            &mut issues,
            w.row + w.row_span - 1 <= c.rows,
            format!(
                "{here}: row {} + rowSpan {} exceeds grid height {}",
                w.row, w.row_span, c.rows
            ),
        );
        for (name, off) in [
            ("colOff", w.col_off),
            ("rowOff", w.row_off),
            ("colSpanOff", w.col_span_off),
            ("rowSpanOff", w.row_span_off),
        ] {
            if let Some(o) = off {
                check(
                    &mut issues,
                    o <= 7,
                    format!("{here}: {name} {o} out of range 0–7"),
                );
            }
        }
        if let Some(p) = w.padding {
            check(
                &mut issues,
                p <= 64,
                format!("{here}: padding {p} out of range 0–64"),
            );
        }
        if let Some(o) = w.opacity {
            check_range(&mut issues, &format!("{here}.opacity"), o, 0.05, 1.0);
        }
        if let Some(b) = &w.binding {
            validate_binding(&mut issues, &here, b);
        }
        // Phase 4 #25: a control's wiring must name a real config
        // path / action — a typo must fail validation, never render
        // a button that looks live and writes nowhere.
        if let Some(p) = &w.config_path {
            check(
                &mut issues,
                crate::layout_controls::config_path_is_valid(p),
                format!("{here}: configPath `{p}` is unknown (want offgrid.* | app.* | plugins.*)"),
            );
            check(
                &mut issues,
                matches!(w.widget_type, WidgetType::Toggle | WidgetType::Slider),
                format!(
                    "{here}: configPath is only meaningful on toggle/slider, not {:?}",
                    w.widget_type
                ),
            );
        }
        if let Some(a) = &w.action {
            check(
                &mut issues,
                crate::layout_controls::action_is_valid(a),
                format!("{here}: action `{a}` is unknown"),
            );
            check(
                &mut issues,
                matches!(
                    w.widget_type,
                    WidgetType::Button | WidgetType::FlatsideButton
                ),
                format!(
                    "{here}: action is only meaningful on button/flatside-button, not {:?}",
                    w.widget_type
                ),
            );
        }
        if let Some(f) = w.font_size {
            check_range(&mut issues, &format!("{here}.fontSize"), f, 0.0, 500.0);
            check(
                &mut issues,
                f > 0.0,
                format!("{here}: fontSize must be positive"),
            );
        }
        if let Some(f) = w.label_size {
            check_range(&mut issues, &format!("{here}.labelSize"), f, 0.0, 500.0);
            check(
                &mut issues,
                f > 0.0,
                format!("{here}: labelSize must be positive"),
            );
        }
        if let Some(f) = w.sublabel_size {
            check_range(&mut issues, &format!("{here}.sublabelSize"), f, 0.0, 500.0);
            check(
                &mut issues,
                f > 0.0,
                format!("{here}: sublabelSize must be positive"),
            );
        }
        if let Some(v) = w.font_size_percent {
            check_range(
                &mut issues,
                &format!("{here}.fontSizePercent"),
                v,
                1.0,
                100.0,
            );
        }
        if let Some(v) = w.stretch {
            check_range(&mut issues, &format!("{here}.stretch"), v, 1.0, 100.0);
        }
        if let Some(v) = w.line_height {
            check_range(&mut issues, &format!("{here}.lineHeight"), v, 0.5, 3.0);
        }
        if let Some(v) = w.letter_spacing {
            check_range(&mut issues, &format!("{here}.letterSpacing"), v, -5.0, 50.0);
        }
        if let Some(v) = w.font_weight {
            check(
                &mut issues,
                v == 400 || v == 600 || v == 700,
                format!("{here}: fontWeight {v} (expected 400, 600 or 700)"),
            );
        }
        if let Some(v) = w.elbow_outer_curve {
            check_range(
                &mut issues,
                &format!("{here}.elbowOuterCurve"),
                v,
                0.0,
                500.0,
            );
        }
        if let Some(v) = w.elbow_inner_curve {
            check_range(
                &mut issues,
                &format!("{here}.elbowInnerCurve"),
                v,
                0.0,
                500.0,
            );
        }
        if let Some(v) = w.elbow_gap {
            check(
                &mut issues,
                v <= 50,
                format!("{here}: elbowGap {v} out of range 0–50"),
            );
        }
        if let Some(v) = w.elbow_diagonal_angle {
            check_range(
                &mut issues,
                &format!("{here}.elbowDiagonalAngle"),
                v,
                0.0,
                90.0,
            );
        }
        if let Some(v) = w.flow_width_extra {
            check_range(&mut issues, &format!("{here}.flowWidthExtra"), v, 0.0, 32.0);
        }
        if let Some(v) = w.flow_line_width_extra {
            check_range(
                &mut issues,
                &format!("{here}.flowLineWidthExtra"),
                v,
                0.0,
                32.0,
            );
        }
        if let Some(v) = w.flow_line_duration {
            check_range(
                &mut issues,
                &format!("{here}.flowLineDuration"),
                v,
                0.2,
                10.0,
            );
        }
        if let Some(v) = w.flow_line_speed {
            check_range(&mut issues, &format!("{here}.flowLineSpeed"), v, 0.25, 4.0);
        }
        if let Some(v) = w.alert_speed {
            check_range(&mut issues, &format!("{here}.alertSpeed"), v, 0.25, 4.0);
        }
        if let Some(v) = w.alert_band_grow {
            check_range(&mut issues, &format!("{here}.alertBandGrow"), v, 1.0, 4.0);
        }
        if let Some(v) = w.cascade_cols {
            check(
                &mut issues,
                v >= 1,
                format!("{here}: cascadeCols must be >= 1"),
            );
        }
        if let Some(v) = &w.hidden_strings {
            for s in v {
                check(
                    &mut issues,
                    *s <= 15,
                    format!("{here}: hiddenStrings entry {s} out of range 0–15"),
                );
            }
        }
        if let Some(items) = &w.strip_items {
            check(
                &mut issues,
                items.len() <= 4,
                format!("{here}: stripItems has {} items (max 4)", items.len()),
            );
            for it in items {
                validate_status_item(&mut issues, &format!("{here}.stripItems"), it);
            }
        }
        if let Some(items) = &w.status_items {
            for it in items {
                validate_status_item(&mut issues, &format!("{here}.statusItems"), it);
            }
        }
        if let Some(series) = &w.chart_series {
            check(
                &mut issues,
                series.len() <= 4,
                format!("{here}: chartSeries has {} series (max 4)", series.len()),
            );
            for s in series {
                if let Some(vals) = &s.values {
                    check(
                        &mut issues,
                        vals.len() <= 288,
                        format!(
                            "{here}: chart series '{}' has {} values (max 288)",
                            s.id,
                            vals.len()
                        ),
                    );
                }
                if let Some(b) = &s.binding {
                    validate_binding(&mut issues, &format!("{here}.chartSeries '{}'", s.id), b);
                }
            }
        }
        if let Some(segs) = &w.dpad_segments {
            check(
                &mut issues,
                segs.len() <= 9,
                format!("{here}: dpadSegments has {} segments (max 9)", segs.len()),
            );
        }
        // Power-flow references.
        if let Some(nodes) = &w.nodes {
            let node_ids: HashSet<&str> = nodes.iter().map(|n| n.id.as_str()).collect();
            for n in nodes {
                check_range(
                    &mut issues,
                    &format!("{here}.node '{}' x", n.id),
                    n.x,
                    0.0,
                    1.0,
                );
                check_range(
                    &mut issues,
                    &format!("{here}.node '{}' y", n.id),
                    n.y,
                    0.0,
                    1.0,
                );
                if let Some(b) = &n.binding {
                    validate_binding(
                        &mut issues,
                        &format!("{here}.node '{}'", n.id),
                        &b.as_binding(),
                    );
                }
            }
            if let Some(edges) = &w.edges {
                for e in edges {
                    check(
                        &mut issues,
                        node_ids.contains(e.from.as_str()),
                        format!("{here}: edge from '{}' — no such node", e.from),
                    );
                    check(
                        &mut issues,
                        node_ids.contains(e.to.as_str()),
                        format!("{here}: edge to '{}' — no such node", e.to),
                    );
                }
            }
        }
        // Flow-line endpoints must name widgets in this document.
        if w.flow_line_from.is_some() || w.flow_line_to.is_some() {
            for (name, end) in [
                ("flowLineFrom", &w.flow_line_from),
                ("flowLineTo", &w.flow_line_to),
            ] {
                match end {
                    Some(id) => check(
                        &mut issues,
                        doc.widgets.iter().any(|x| &x.id == id),
                        format!("{here}: {name} '{id}' — no such widget"),
                    ),
                    None => issues.push(format!(
                        "{here}: {name} is missing (a flow-line needs both ends)"
                    )),
                }
            }
        }
        // Group children must exist and must not themselves be groups.
        if let Some(children) = &w.group_children {
            for child in children {
                match doc.widget(child) {
                    Some(cw) => check(
                        &mut issues,
                        cw.widget_type != WidgetType::Group,
                        format!("{here}: group child '{child}' is itself a group (no nesting)"),
                    ),
                    None => issues.push(format!("{here}: group child '{child}' — no such widget")),
                }
            }
        }
    }
    issues
}

fn validate_binding(issues: &mut Vec<String>, where_: &str, b: &Binding) {
    if b.path.is_empty() {
        issues.push(format!("{where_}: binding path must not be empty"));
    }
    if let Some(d) = b.decimals {
        if d > 6 {
            issues.push(format!("{where_}: binding decimals {d} out of range 0–6"));
        }
    }
    if let Some(s) = b.scale {
        if !(s > 0.0) || s.is_nan() {
            issues.push(format!("{where_}: binding scale {s} must be positive"));
        }
    }
}

fn validate_status_item(issues: &mut Vec<String>, where_: &str, it: &StatusListItem) {
    if it.id.is_empty() {
        issues.push(format!("{where_}: status item id must not be empty"));
    }
    if let Some(b) = &it.binding {
        validate_binding(issues, &format!("{where_} item '{}'", it.id), b);
    }
}

fn is_hex_color(s: &str) -> bool {
    let h = s.strip_prefix('#').unwrap_or("");
    (h.len() == 3 || h.len() == 6) && h.chars().all(|c| c.is_ascii_hexdigit())
}

// ---------------------------------------------------------------------------
// Binding resolution against a daemon snapshot
// ---------------------------------------------------------------------------

/// Resolve a dot-path with `[n]` indexes into a snapshot value.
/// `totals.pv_power_w`, `inverters[0].mppts[2].power_w`,
/// `battery_bank.soc_pct`, `site_name`. Returns `None` on any miss.
pub fn resolve_path<'a>(snapshot: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = snapshot;
    for seg in path.split('.') {
        if seg.is_empty() {
            return None;
        }
        // Split "key[0][1]" into "key", [0, 1].
        let (key, rest) = match seg.find('[') {
            Some(i) => (&seg[..i], &seg[i..]),
            None => (seg, ""),
        };
        if !key.is_empty() {
            cur = cur.get(key)?;
        }
        let mut r = rest;
        while let Some(stripped) = r.strip_prefix('[') {
            let end = stripped.find(']')?;
            let idx: usize = stripped[..end].parse().ok()?;
            cur = cur.get(idx)?;
            r = &stripped[end + 1..];
        }
        if !r.is_empty() {
            return None;
        }
    }
    Some(cur)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingStatus {
    Nominal,
    Warn,
    Alert,
}

/// A resolved binding: the display text plus the threshold status of
/// the displayed (scaled) value, plus the displayed numeric itself
/// (for gauges and charts — never re-scale it). `None` from
/// `resolve_binding` means the path is missing — the caller renders `—`.
#[derive(Clone, Debug)]
pub struct ResolvedBinding {
    pub text: String,
    pub status: BindingStatus,
    pub display_numeric: Option<f64>,
    /// The raw (unscaled) numeric value, for power-flow nodes: their
    /// values are watts while the display value may be scaled to kW.
    pub raw_numeric: Option<f64>,
}

pub fn resolve_binding(snapshot: &Value, b: &Binding) -> Option<ResolvedBinding> {
    let v = resolve_path(snapshot, &b.path)?;
    let scale = b.scale.unwrap_or(1.0);
    let decimals = b.decimals.unwrap_or(2) as usize;
    let unit = b.unit.clone().unwrap_or_default();
    let (text, displayed, raw_numeric) = match b.format.unwrap_or(BindingFormat::Number) {
        BindingFormat::Number => {
            let raw = v.as_f64()?;
            let d = raw * scale;
            (
                format!("{:.*} {}", decimals, d, unit)
                    .trim_end()
                    .to_string(),
                Some(d),
                Some(raw),
            )
        }
        BindingFormat::Percent => {
            let raw = v.as_f64()?;
            let d = raw * scale;
            let u = if unit.is_empty() {
                "%".to_string()
            } else {
                unit
            };
            (
                format!("{:.*} {}", decimals, d, u).trim_end().to_string(),
                Some(d),
                Some(raw),
            )
        }
        BindingFormat::Word => {
            if let Some(s) = v.as_str() {
                (s.to_string(), None, None)
            } else if let Some(n) = v.as_f64() {
                let d = n * scale;
                (
                    format!("{:.*} {}", decimals, d, unit)
                        .trim_end()
                        .to_string(),
                    Some(d),
                    Some(n),
                )
            } else if let Some(flag) = v.as_bool() {
                (
                    if flag {
                        "ON".to_string()
                    } else {
                        "OFF".to_string()
                    },
                    None,
                    None,
                )
            } else {
                return None;
            }
        }
    };
    let status = match (b.thresholds.as_ref(), displayed) {
        (Some(t), Some(d)) => {
            if let Some(a) = t.alert {
                if d >= a {
                    BindingStatus::Alert
                } else if t.warn.map_or(false, |w| d >= w) {
                    BindingStatus::Warn
                } else {
                    BindingStatus::Nominal
                }
            } else if t.warn.map_or(false, |w| d >= w) {
                BindingStatus::Warn
            } else {
                BindingStatus::Nominal
            }
        }
        _ => BindingStatus::Nominal,
    };
    Some(ResolvedBinding {
        text,
        status,
        display_numeric: displayed,
        raw_numeric,
    })
}

/// Format a raw demo value the way a binding would (same decimals /
/// scale / unit rules), for widgets that carry a static `value` and no
/// binding.
pub fn format_demo_value(value: f64, binding: Option<&Binding>, unit: Option<&str>) -> String {
    let (decimals, scale, u) = match binding {
        Some(b) => (
            b.decimals.unwrap_or(2) as usize,
            b.scale.unwrap_or(1.0),
            b.unit
                .clone()
                .unwrap_or_else(|| unit.unwrap_or("").to_string()),
        ),
        None => (2, 1.0, unit.unwrap_or("").to_string()),
    };
    format!("{:.*} {}", decimals, value * scale, u)
        .trim_end()
        .to_string()
}

// ---------------------------------------------------------------------------
// Themes — the Studio's exact token hexes (src/data/themes.ts, from the
// LCARS-26 SDK CSS). `custom` reads the palette off the document.
// ---------------------------------------------------------------------------

/// A resolved palette: the 8 colour tokens + canvas colours.
#[derive(Clone, Copy, Debug)]
pub struct ThemePalette {
    pub primary: Color32,
    pub secondary: Color32,
    pub accent: Color32,
    pub info: Color32,
    pub highlight: Color32,
    pub muted: Color32,
    pub ice: Color32,
    pub alert: Color32,
    pub background: Color32,
    pub text_on_dark: Color32,
    pub text_on_block: Color32,
}

impl ThemePalette {
    pub fn token(&self, t: ColorToken) -> Color32 {
        match t {
            ColorToken::Primary => self.primary,
            ColorToken::Secondary => self.secondary,
            ColorToken::Accent => self.accent,
            ColorToken::Info => self.info,
            ColorToken::Highlight => self.highlight,
            ColorToken::Muted => self.muted,
            ColorToken::Ice => self.ice,
            ColorToken::Alert => self.alert,
        }
    }
    /// Text on a filled token block: black, except on the dark tokens
    /// (primary/muted in most themes), where the theme's text-on-dark
    /// reads better. Matches the Studio's `textOnBlock` rule loosely —
    /// the Studio uses black text on blocks; keep black except where
    /// the token is darker than mid-grey.
    pub fn text_on(&self, c: Color32) -> Color32 {
        let lum = 0.299 * c.r() as f32 + 0.587 * c.g() as f32 + 0.114 * c.b() as f32;
        if lum < 90.0 {
            self.text_on_dark
        } else {
            self.text_on_block
        }
    }
}

fn hex(hex: &str) -> Color32 {
    let h = hex.strip_prefix('#').unwrap_or(hex);
    let (r, g, b) = match h.len() {
        6 => (
            u8::from_str_radix(&h[0..2], 16).unwrap_or(0),
            u8::from_str_radix(&h[2..4], 16).unwrap_or(0),
            u8::from_str_radix(&h[4..6], 16).unwrap_or(0),
        ),
        3 => (
            u8::from_str_radix(&h[0..1], 16).unwrap_or(0) * 17,
            u8::from_str_radix(&h[1..2], 16).unwrap_or(0) * 17,
            u8::from_str_radix(&h[2..3], 16).unwrap_or(0) * 17,
        ),
        _ => (0, 0, 0),
    };
    Color32::from_rgb(r, g, b)
}

fn palette_from_hexes(
    colors: (&str, &str, &str, &str, &str, &str, &str, &str),
    background: &str,
    text_on_dark: &str,
    text_on_block: &str,
) -> ThemePalette {
    ThemePalette {
        primary: hex(colors.0),
        secondary: hex(colors.1),
        accent: hex(colors.2),
        info: hex(colors.3),
        highlight: hex(colors.4),
        muted: hex(colors.5),
        ice: hex(colors.6),
        alert: hex(colors.7),
        background: hex(background),
        text_on_dark: hex(text_on_dark),
        text_on_block: hex(text_on_block),
    }
}

/// The palette a layout renders with: `custom` + `customTheme` wins,
/// else the built-in theme for `themeId`.
pub fn theme_palette(config: &CanvasConfig) -> ThemePalette {
    if config.theme_id == ThemeId::Custom {
        if let Some(t) = &config.custom_theme {
            return palette_from_hexes(
                (
                    &t.colors.primary,
                    &t.colors.secondary,
                    &t.colors.accent,
                    &t.colors.info,
                    &t.colors.highlight,
                    &t.colors.muted,
                    &t.colors.ice,
                    &t.colors.alert,
                ),
                &t.background,
                &t.text_on_dark,
                &t.text_on_block,
            );
        }
    }
    match config.theme_id {
        ThemeId::Custom => palette_from_hexes(
            (
                "#6d748c", "#9ea5ba", "#ff977b", "#37a6d1", "#d2d5df", "#52596e", "#41c4f7",
                "#e7442a",
            ),
            "#000000",
            "#9ea5ba",
            "#000000",
        ),
        other => theme_palette_for_id(other),
    }
}

/// Palette for one built-in theme id — the device theme
/// (Settings → Appearance) as well as a layout file's baked theme.
pub fn theme_palette_for_id(id: ThemeId) -> ThemePalette {
    match id {
        ThemeId::Classic => palette_from_hexes(
            (
                "#eb943a", "#baa4e5", "#ea9c72", "#8899ff", "#edb378", "#c47d69", "#fcc19f",
                "#cf4f4f",
            ),
            "#000000",
            "#baa4e5",
            "#000000",
        ),
        ThemeId::Picard => palette_from_hexes(
            (
                "#6d748c", "#9ea5ba", "#ff977b", "#37a6d1", "#d2d5df", "#52596e", "#41c4f7",
                "#e7442a",
            ),
            "#000000",
            "#9ea5ba",
            "#000000",
        ),
        ThemeId::Voyager => palette_from_hexes(
            (
                "#ffbb33", "#828cad", "#ffe1ca", "#2288ff", "#fb9004", "#74788b", "#99ccff",
                "#ff3300",
            ),
            "#000000",
            "#70b5ff",
            "#000000",
        ),
        ThemeId::LowerDecks => palette_from_hexes(
            (
                "#ff7700", "#ff4400", "#ffaa44", "#ffcc99", "#ff9911", "#cc5500", "#ffeecc",
                "#ff3300",
            ),
            "#000000",
            "#ff9911",
            "#000000",
        ),
        ThemeId::LowerDecksPadd => palette_from_hexes(
            (
                "#5588ee", "#7799dd", "#66ccff", "#88eeff", "#99ccff", "#455580", "#f3f3fc",
                "#ff3300",
            ),
            "#000000",
            "#7799dd",
            "#000000",
        ),
        ThemeId::NemesisBlue => palette_from_hexes(
            (
                "#2266ff", "#6699ff", "#d29270", "#88bbff", "#ff8833", "#52526a", "#ebf0ff",
                "#da2537",
            ),
            "#000000",
            "#6699ff",
            "#000000",
        ),
        ThemeId::RedAlert => palette_from_hexes(
            (
                "#ee2222", "#aa1111", "#ff6655", "#cc3322", "#ff9988", "#881111", "#ffbbbb",
                "#ff0000",
            ),
            "#080000",
            "#ff4433",
            "#000000",
        ),
        ThemeId::Custom => palette_from_hexes(
            (
                "#6d748c", "#9ea5ba", "#ff977b", "#37a6d1", "#d2d5df", "#52596e", "#41c4f7",
                "#e7442a",
            ),
            "#000000",
            "#9ea5ba",
            "#000000",
        ),
    }
}

// ---------------------------------------------------------------------------
// Grid geometry (design space, px)
// ---------------------------------------------------------------------------

/// The design-space canvas for one document: target size (or the grid
/// implied by rows × rowHeight) and the per-cell geometry.
#[derive(Clone, Copy, Debug)]
pub struct GridGeom {
    pub design_w: f32,
    pub design_h: f32,
    pub cell_w: f32,
    pub row_h: f32,
    pub gap: f32,
}

impl GridGeom {
    pub fn for_doc(doc: &LayoutDoc) -> Self {
        let c = &doc.config;
        let cols = c.columns as f32;
        let gap = c.gap as f32;
        let row_h = c.row_height as f32;
        let design_w = c.target_width.map(|w| w as f32).unwrap_or(1024.0);
        let design_h = c
            .target_height
            .map(|h| h as f32)
            .unwrap_or(c.rows as f32 * row_h + (c.rows as f32 - 1.0) * gap);
        let cell_w = (design_w - (cols - 1.0) * gap) / cols;
        GridGeom {
            design_w,
            design_h,
            cell_w,
            row_h,
            gap,
        }
    }

    /// A widget's rect in design px, honouring sub-grid offsets
    /// (eighths of a cell; 0 = exactly on the main grid).
    pub fn widget_rect(&self, w: &Widget) -> egui::Rect {
        let unit_x = self.cell_w + self.gap;
        let unit_y = self.row_h + self.gap;
        let x = (w.col as f32 - 1.0) * unit_x + w.col_off.unwrap_or(0) as f32 * unit_x / 8.0;
        let y = (w.row as f32 - 1.0) * unit_y + w.row_off.unwrap_or(0) as f32 * unit_y / 8.0;
        let width = w.col_span as f32 * self.cell_w
            + (w.col_span as f32 - 1.0) * self.gap
            + w.col_span_off.unwrap_or(0) as f32 * self.cell_w / 8.0;
        let height = w.row_span as f32 * self.row_h
            + (w.row_span as f32 - 1.0) * self.gap
            + w.row_span_off.unwrap_or(0) as f32 * self.row_h / 8.0;
        egui::Rect::from_min_size(egui::Pos2::new(x, y), egui::Vec2::new(width, height))
    }
}

// ---------------------------------------------------------------------------
// Built-in layouts (embedded at build time; a `layouts/` folder next
// to the binary overrides them — see layout_render::load_screens)
// ---------------------------------------------------------------------------

/// (file stem, embedded JSON) for the six screens.
pub const SCREENS: [(&str, &str); 6] = [
    (
        "opensolarpi-power-flow",
        include_str!("../layouts/opensolarpi-power-flow.lcars.json"),
    ),
    (
        "opensolarpi-energy",
        include_str!("../layouts/opensolarpi-energy.lcars.json"),
    ),
    (
        "opensolarpi-devices",
        include_str!("../layouts/opensolarpi-devices.lcars.json"),
    ),
    (
        "opensolarpi-controls",
        include_str!("../layouts/opensolarpi-controls.lcars.json"),
    ),
    (
        "opensolarpi-alerts",
        include_str!("../layouts/opensolarpi-alerts.lcars.json"),
    ),
    (
        "opensolarpi-settings",
        include_str!("../layouts/opensolarpi-settings.lcars.json"),
    ),
];

/// (file stem, embedded JSON) for the 14 settings subpages.
pub const SETTING_SUBPAGES: [(&str, &str); 14] = [
    (
        "opensolarpi-settings-site-and-polling",
        include_str!("../layouts/opensolarpi-settings-site-and-polling.lcars.json"),
    ),
    (
        "opensolarpi-settings-devices",
        include_str!("../layouts/opensolarpi-settings-devices.lcars.json"),
    ),
    (
        "opensolarpi-settings-write-safety",
        include_str!("../layouts/opensolarpi-settings-write-safety.lcars.json"),
    ),
    (
        "opensolarpi-settings-generator-ags",
        include_str!("../layouts/opensolarpi-settings-generator-ags.lcars.json"),
    ),
    (
        "opensolarpi-settings-battery-and-can-bms",
        include_str!("../layouts/opensolarpi-settings-battery-and-can-bms.lcars.json"),
    ),
    (
        "opensolarpi-settings-load-shedding",
        include_str!("../layouts/opensolarpi-settings-load-shedding.lcars.json"),
    ),
    (
        "opensolarpi-settings-alerts",
        include_str!("../layouts/opensolarpi-settings-alerts.lcars.json"),
    ),
    (
        "opensolarpi-settings-homestead-and-hardware",
        include_str!("../layouts/opensolarpi-settings-homestead-and-hardware.lcars.json"),
    ),
    (
        "opensolarpi-settings-mqtt",
        include_str!("../layouts/opensolarpi-settings-mqtt.lcars.json"),
    ),
    (
        "opensolarpi-settings-plugins",
        include_str!("../layouts/opensolarpi-settings-plugins.lcars.json"),
    ),
    (
        "opensolarpi-settings-ota-and-appliance",
        include_str!("../layouts/opensolarpi-settings-ota-and-appliance.lcars.json"),
    ),
    (
        "opensolarpi-settings-profiles",
        include_str!("../layouts/opensolarpi-settings-profiles.lcars.json"),
    ),
    (
        "opensolarpi-settings-appearance",
        include_str!("../layouts/opensolarpi-settings-appearance.lcars.json"),
    ),
    (
        "opensolarpi-settings-security-and-2fa",
        include_str!("../layouts/opensolarpi-settings-security-and-2fa.lcars.json"),
    ),
];

/// Section label (as shown in the settings `status-list`) → subpage
/// file stem. The label is the layout's own text, not an invented key.
pub const SETTING_SECTIONS: [(&str, &str); 14] = [
    ("Site & Polling", "opensolarpi-settings-site-and-polling"),
    ("Devices", "opensolarpi-settings-devices"),
    ("Write Safety", "opensolarpi-settings-write-safety"),
    ("Generator (AGS)", "opensolarpi-settings-generator-ags"),
    (
        "Battery & CAN-BMS",
        "opensolarpi-settings-battery-and-can-bms",
    ),
    ("Load Shedding", "opensolarpi-settings-load-shedding"),
    ("Alerts", "opensolarpi-settings-alerts"),
    (
        "Homestead & Hardware",
        "opensolarpi-settings-homestead-and-hardware",
    ),
    ("MQTT", "opensolarpi-settings-mqtt"),
    ("Plugins", "opensolarpi-settings-plugins"),
    ("OTA & Appliance", "opensolarpi-settings-ota-and-appliance"),
    ("Profiles", "opensolarpi-settings-profiles"),
    ("Appearance", "opensolarpi-settings-appearance"),
    ("Security & 2FA", "opensolarpi-settings-security-and-2fa"),
];

/// Load one screen from disk (`layouts/<stem>.lcars.json` next to the
/// executable, else `./layouts/`), falling back to the embedded copy.
/// A disk file that fails validation is an error, never a silent
/// fallback to the embedded copy — the operator must see it.
pub fn load_screen(stem: &str) -> LayoutResult<LayoutDoc> {
    let embedded = SCREENS
        .iter()
        .chain(SETTING_SUBPAGES.iter())
        .find(|(s, _)| *s == stem)
        .map(|(_, j)| *j);
    let file_name = format!("{stem}.lcars.json");
    for dir in layout_dirs() {
        let path = dir.join(&file_name);
        if path.is_file() {
            let text = std::fs::read_to_string(&path).map_err(|e| {
                LayoutError::single(format!("{}: cannot read {}: {e}", stem, path.display()))
            })?;
            return parse_layout(&text).map_err(|mut err| {
                err.issues
                    .insert(0, format!("{}: {}", stem, path.display()));
                err
            });
        }
    }
    match embedded {
        Some(json) => parse_layout(json),
        None => Err(LayoutError::single(format!(
            "{stem}: unknown layout screen"
        ))),
    }
}

/// Candidate layout folders, in priority order: next to the running
/// executable, then the working directory. Both are optional.
pub fn layout_dirs() -> Vec<std::path::PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() {
            dirs.push(d.join("layouts"));
        }
    }
    dirs.push(std::path::PathBuf::from("layouts"));
    dirs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn power_flow_json() -> &'static str {
        SCREENS[0].1
    }

    /// A layout with widget-level readouts and bindings (Energy).
    /// Power Flow no longer has any — its readouts live inside the
    /// diagram nodes after the redesign, so tests that mutate a
    /// readout/binding must use this one, not power_flow_json().
    fn readout_json() -> &'static str {
        SCREENS[1].1
    }

    #[test]
    fn all_embedded_layouts_parse() {
        for (stem, json) in SCREENS.iter().chain(SETTING_SUBPAGES.iter()) {
            parse_layout(json).unwrap_or_else(|e| panic!("{stem}: {e}"));
        }
    }

    /// The chrome in every screen (grid config, title bar, elbows,
    /// nav, settings sections, SAVE, STATUS strip, footer bar) is
    /// stamped from the single shared definition
    /// `layouts/shared-chrome.json` by `layouts/generate-chrome.mjs`.
    /// Hand-editing a stamped copy (or editing the definition
    /// without regenerating) fails here and in the web suite;
    /// regenerate instead of editing layout files.
    #[test]
    fn chrome_matches_shared_definition() {
        let def_path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../layouts/shared-chrome.json");
        let def: Value = serde_json::from_str(
            &std::fs::read_to_string(&def_path)
                .unwrap_or_else(|e| panic!("{}: {e}", def_path.display())),
        )
        .unwrap();
        let regen = "run node layouts/generate-chrome.mjs";

        // The hand-coded section routing table must name the same
        // sections, in the same order, as the shared definition.
        let def_sections: Vec<&str> = def["sections"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        let routed: Vec<&str> = SETTING_SECTIONS.iter().map(|(label, _)| *label).collect();
        assert_eq!(
            routed, def_sections,
            "SETTING_SECTIONS vs shared-chrome.json"
        );

        // Widget equality ignoring ids (per-screen, preserved by the
        // generator), recursively for item lists.
        fn sans_ids(v: &Value) -> Value {
            match v {
                Value::Object(map) => Value::Object(
                    map.iter()
                        .filter(|(k, _)| *k != "id")
                        .map(|(k, v)| (k.clone(), sans_ids(v)))
                        .collect(),
                ),
                Value::Array(items) => Value::Array(items.iter().map(sans_ids).collect()),
                other => other.clone(),
            }
        }
        fn merged(base: &Value, extra: Value) -> Value {
            let mut out = base.as_object().unwrap().clone();
            for (k, v) in extra.as_object().unwrap() {
                out.insert(k.clone(), v.clone());
            }
            Value::Object(out)
        }

        for (stem, json) in SCREENS.iter().chain(SETTING_SUBPAGES.iter()) {
            let doc: Value = serde_json::from_str(json).unwrap();
            let class = def["screenClass"][stem].as_str().unwrap_or_else(|| {
                panic!("{stem}: not in shared-chrome.json screenClass — {regen}")
            });
            let title = &def["titleBar"]["titleByScreen"][stem];

            let mut want_config = def["config"].clone();
            want_config["title"] = title["configTitle"].clone();
            assert_eq!(doc["config"], want_config, "{stem}: config — {regen}");

            let widgets = doc["widgets"].as_array().unwrap();
            let find = |name: &str, pred: &dyn Fn(&Value) -> bool| -> &Value {
                let found: Vec<&Value> = widgets.iter().filter(|w| pred(w)).collect();
                assert_eq!(found.len(), 1, "{stem}: expected one {name}");
                found[0]
            };
            let check = |name: &str, got: &Value, want: Value| {
                assert_eq!(sans_ids(got), sans_ids(&want), "{stem}: {name} — {regen}");
            };

            check(
                "title bar",
                find("title bar", &|w| {
                    w["row"] == 1 && w["col"] == 3 && w["type"] == "bar"
                }),
                merged(
                    &def["titleBar"]["widget"],
                    serde_json::json!({
                        "label": format!(
                            "{} // {}",
                            title["barTitle"].as_str().unwrap(),
                            def["titleBar"]["headline"].as_str().unwrap()
                        )
                    }),
                ),
            );
            check(
                "top elbow",
                find("top elbow", &|w| {
                    w["type"] == "elbow" && w["corner"] == "top-left"
                }),
                def["topElbow"].clone(),
            );
            check(
                "bottom elbow",
                find("bottom elbow", &|w| {
                    w["type"] == "elbow" && w["corner"] == "bottom-left"
                }),
                def["bottomElbow"].clone(),
            );

            let nav_items: Vec<Value> = def["nav"]["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| {
                    let mut item = item.clone();
                    if item["label"] == def["nav"]["activeByScreen"][stem] {
                        item["active"] = Value::Bool(true);
                    }
                    item
                })
                .collect();
            check(
                "nav",
                find("nav", &|w| {
                    w["type"] == "button-group" && w["label"] == def["nav"]["widget"]["label"]
                }),
                merged(
                    &def["nav"]["widget"],
                    serde_json::json!({ "items": nav_items }),
                ),
            );

            let mut footer = def["footerBar"]["widget"].clone();
            if class == "settings" {
                footer["binding"] = def["footerBar"]["settingsBinding"].clone();
            }
            check(
                "footer bar",
                find("footer bar", &|w| {
                    w["label"] == def["footerBar"]["widget"]["label"]
                }),
                footer,
            );

            if class == "settings" {
                let open = &def["sections"]["openByScreen"][stem];
                let status_items: Vec<Value> = def["sections"]["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|label| {
                        let is_open = label == open;
                        serde_json::json!({
                            "label": label,
                            "value": if is_open { "OPEN ›" } else { "›" },
                            "status": "nominal",
                            "color": if is_open { "accent" } else { "ice" },
                        })
                    })
                    .collect();
                check(
                    "settings sections",
                    find("settings sections", &|w| {
                        w["label"] == def["sections"]["widget"]["label"]
                    }),
                    merged(
                        &def["sections"]["widget"],
                        serde_json::json!({ "statusItems": status_items }),
                    ),
                );
                check(
                    "SAVE button",
                    find("SAVE button", &|w| {
                        w["label"] == def["save"]["label"] && w["action"] == def["save"]["action"]
                    }),
                    def["save"].clone(),
                );
            } else {
                check(
                    "STATUS strip",
                    find("STATUS strip", &|w| {
                        w["type"] == "status-strip" && w["label"] == def["statusStrip"]["label"]
                    }),
                    def["statusStrip"].clone(),
                );
            }
        }
    }

    #[test]
    fn version_rejected() {
        let bad = power_flow_json().replacen("\"version\": 2", "\"version\": 3", 1);
        let err = parse_layout(&bad).unwrap_err();
        assert!(err.issues.iter().any(|i| i.contains("version")));
    }

    #[test]
    fn unknown_widget_type_rejected() {
        // Energy is minified (Studio export): no space after the colon.
        let bad = readout_json().replacen("\"type\":\"readout\"", "\"type\":\"warp-drive\"", 1);
        assert!(parse_layout(&bad).is_err());
    }

    #[test]
    fn unknown_color_token_rejected() {
        let bad =
            power_flow_json().replacen("\"color\": \"primary\"", "\"color\": \"ultraviolet\"", 1);
        assert!(parse_layout(&bad).is_err());
    }

    #[test]
    fn duplicate_id_rejected() {
        let mut doc: LayoutDoc = serde_json::from_str(power_flow_json()).unwrap();
        let mut dup = doc.widgets[1].clone();
        dup.id = doc.widgets[0].id.clone();
        doc.widgets.push(dup);
        let issues = validate(&doc);
        assert!(issues.iter().any(|i| i.contains("duplicate")));
    }

    #[test]
    fn grid_overflow_rejected() {
        let mut doc: LayoutDoc = serde_json::from_str(power_flow_json()).unwrap();
        doc.widgets[0].col = 12;
        doc.widgets[0].col_span = 2;
        let issues = validate(&doc);
        assert!(issues.iter().any(|i| i.contains("exceeds grid width")));
    }

    #[test]
    fn dangling_flow_line_rejected() {
        let mut doc: LayoutDoc = serde_json::from_str(power_flow_json()).unwrap();
        doc.widgets[0].flow_line_from = Some("no-such-widget".to_string());
        doc.widgets[0].flow_line_to = Some("also-missing".to_string());
        let issues = validate(&doc);
        assert_eq!(
            issues
                .iter()
                .filter(|i| i.contains("no such widget"))
                .count(),
            2
        );
    }

    #[test]
    fn bad_binding_decimals_rejected() {
        let mut doc: LayoutDoc = serde_json::from_str(readout_json()).unwrap();
        let w = doc
            .widgets
            .iter_mut()
            .find(|w| w.binding.is_some())
            .unwrap();
        w.binding.as_mut().unwrap().decimals = Some(9);
        let issues = validate(&doc);
        assert!(issues.iter().any(|i| i.contains("decimals")));
    }

    #[test]
    fn resolve_path_indexes() {
        let snap = serde_json::json!({
            "totals": { "pv_power_w": 4820.0 },
            "inverters": [{ "mppts": [{ "power_w": 1200.0 }, { "power_w": 1300.0 }] }],
            "site_name": "Home Solar"
        });
        assert_eq!(
            resolve_path(&snap, "inverters[0].mppts[1].power_w").and_then(|v| v.as_f64()),
            Some(1300.0)
        );
        assert_eq!(
            resolve_path(&snap, "totals.pv_power_w").and_then(|v| v.as_f64()),
            Some(4820.0)
        );
        assert_eq!(
            resolve_path(&snap, "site_name").and_then(|v| v.as_str()),
            Some("Home Solar")
        );
        assert!(resolve_path(&snap, "inverters[3].mppts[0].power_w").is_none());
        assert!(resolve_path(&snap, "totals.nope").is_none());
        assert!(resolve_path(&snap, "totals.").is_none());
    }

    #[test]
    fn binding_formats_and_thresholds() {
        let snap = serde_json::json!({ "totals": { "pv_power_w": 10400.0 } });
        let b = Binding {
            source: BindingSource::Opensolarpi,
            path: "totals.pv_power_w".to_string(),
            format: Some(BindingFormat::Number),
            unit: Some("kW".to_string()),
            decimals: Some(2),
            scale: Some(0.001),
            thresholds: Some(Thresholds {
                warn: Some(8.0),
                alert: Some(12.0),
            }),
        };
        let r = resolve_binding(&snap, &b).unwrap();
        assert_eq!(r.text, "10.40 kW");
        assert_eq!(r.status, BindingStatus::Warn);
        // Missing path -> None (caller renders "—").
        let missing = Binding {
            path: "totals.nope".to_string(),
            ..b.clone()
        };
        assert!(resolve_binding(&snap, &missing).is_none());
    }

    #[test]
    fn picard_tokens_match_studio() {
        let doc = parse_layout(power_flow_json()).unwrap();
        let pal = theme_palette(&doc.config);
        assert_eq!(pal.primary, Color32::from_rgb(0x6d, 0x74, 0x8c));
        assert_eq!(pal.accent, Color32::from_rgb(0xff, 0x97, 0x7b));
        assert_eq!(pal.alert, Color32::from_rgb(0xe7, 0x44, 0x2a));
        assert_eq!(pal.ice, Color32::from_rgb(0x41, 0xc4, 0xf7));
    }

    #[test]
    fn grid_geometry_matches_design() {
        let doc = parse_layout(power_flow_json()).unwrap();
        let g = GridGeom::for_doc(&doc);
        // 12 cols, gap 6, width 1024 -> cell 79.833..; 12 rows x 44 + 11 gaps = 594.
        assert!((g.cell_w - (1024.0 - 11.0 * 6.0) / 12.0).abs() < 0.01);
        let nav = doc.widget("pf-nav").unwrap();
        let r = g.widget_rect(nav);
        assert!((r.min.x - 0.0).abs() < 0.01);
        assert!((r.min.y - (2.0 * 44.0 + 2.0 * 6.0)).abs() < 0.01);
        assert!((r.width() - (2.0 * g.cell_w + 6.0)).abs() < 0.01);
    }
}
