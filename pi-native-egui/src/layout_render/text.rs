//! Split out of `layout_render.rs` — moved verbatim.

use crate::layout::Widget;
use crate::layout::WidgetType;
use crate::lcars;
use egui::Align2;
use egui::Color32;
use egui::FontFamily;
use egui::FontId;
use egui::Painter;
use egui::Pos2;

#[derive(Clone, Copy)]
pub(crate) struct Typo {
    pub(crate) value: f32,
    pub(crate) label: f32,
    pub(crate) sublabel: f32,
}

pub(crate) fn typo(w: &Widget) -> Typo {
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

pub(crate) fn antonio(size: f32) -> FontId {
    FontId::new(size.max(6.0), FontFamily::Name(lcars::FONT_ANTONIO.into()))
}

pub(crate) fn antonio_bold(size: f32) -> FontId {
    FontId::new(
        size.max(6.0),
        FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into()),
    )
}

pub(crate) fn mono(size: f32) -> FontId {
    FontId::monospace(size.max(6.0))
}

pub(crate) fn text(p: &Painter, pos: Pos2, align: Align2, s: &str, size: f32, color: Color32) {
    p.text(pos, align, s, antonio(size), color);
}

pub(crate) fn text_bold(p: &Painter, pos: Pos2, align: Align2, s: &str, size: f32, color: Color32) {
    p.text(pos, align, s, antonio_bold(size), color);
}

pub(crate) fn text_mono(p: &Painter, pos: Pos2, align: Align2, s: &str, size: f32, color: Color32) {
    p.text(pos, align, s, mono(size), color);
}

/// True rendered width of `s` in bold Antonio at `size` px, measured
/// from the loaded font (egui layout) — not the CHAR_W estimate, which
/// overstates digits and lowercase and shifts centred groups left.
pub(crate) fn measure_bold(p: &Painter, s: &str, size: f32) -> f32 {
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
pub(crate) fn measure_line(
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
pub(crate) fn fit_to_width(size: f32, total_w: f32, max_w: f32, min: f32) -> f32 {
    if total_w <= max_w || total_w <= 0.0 {
        size
    } else {
        (size * max_w / total_w).max(min)
    }
}

/// Truncate with an ellipsis to fit `max_w` px at `size` px.
/// Char width for bold Antonio is ~0.62 em/char (measured against the
/// embedded font; the old 0.55 estimate let long labels overflow).
pub(crate) const CHAR_W: f32 = 0.62;

pub(crate) fn truncate(s: &str, max_w: f32, size: f32) -> String {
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
pub(crate) fn fit_size(s: &str, size: f32, max_w: f32, min: f32) -> f32 {
    let approx = s.chars().count() as f32 * size * CHAR_W;
    if approx <= max_w || approx <= 0.0 {
        size
    } else {
        (size * max_w / approx).max(min)
    }
}

pub(crate) fn alpha(c: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a.clamp(0.0, 1.0) * 255.0) as u8)
}
