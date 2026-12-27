//! Split from `layout.rs` (Phase 2.2) — moved verbatim;
//! visibility widened to pub(crate) where siblings need it.

#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
use serde::Deserialize;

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

/// The kind of a layout widget (JSON `type`, kebab-case).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WidgetKind {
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

/// Back-compat alias (Phase 2.2 renamed the enum to `WidgetKind`;
/// the JSON `type` values are unchanged).
pub type WidgetType = WidgetKind;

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
