//! Split from `layout.rs` (Phase 2.2) — moved verbatim;
//! visibility widened to pub(crate) where siblings need it.

#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
use serde::Deserialize;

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
    pub widget_type: WidgetKind,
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
    /// Precompiled binding paths keyed by path string (Phase 2.2),
    /// populated by `parse_layout`; not part of the JSON contract.
    #[serde(skip)]
    pub compiled_paths: std::collections::HashMap<String, CompiledPath>,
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
