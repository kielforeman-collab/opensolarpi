//! Split out of `layout_render.rs` — moved verbatim.

use crate::layout;
use crate::layout::BindingStatus;
use crate::layout::ItemStatus;
use crate::layout::ThemePalette;
use egui::Color32;

pub(crate) const PANEL_BG: Color32 = Color32::from_rgb(0x05, 0x05, 0x07);

pub(crate) const PANEL_BG2: Color32 = Color32::from_rgb(0x06, 0x06, 0x08);

pub(crate) const TRACK_BG: Color32 = Color32::from_rgb(0x13, 0x15, 0x1B);

pub(crate) const GAUGE_TRACK: Color32 = Color32::from_rgb(0x1A, 0x1D, 0x24);

pub(crate) const SUBLABEL_GRAY: Color32 = Color32::from_rgb(0xA3, 0xA3, 0xA3);

pub(crate) const ROW_LABEL: Color32 = Color32::from_rgb(0xE5, 0xE5, 0xE5);

pub(crate) const DIM_GRAY: Color32 = Color32::from_rgb(0x88, 0x88, 0x88);

/// Threshold status colour (Studio `statusValueColor`): alert → alert
/// token, caution → highlight token, nominal → the fallback.
pub(crate) fn status_color(pal: &ThemePalette, fallback: Color32, st: BindingStatus) -> Color32 {
    match st {
        BindingStatus::Alert => pal.alert,
        BindingStatus::Warn => pal.highlight,
        BindingStatus::Nominal => fallback,
    }
}

pub(crate) fn item_status_color(pal: &ThemePalette, fallback: Color32, st: ItemStatus) -> Color32 {
    match st {
        ItemStatus::Alert => pal.alert,
        ItemStatus::Caution => pal.highlight,
        ItemStatus::Nominal => fallback,
    }
}

// ---------------------------------------------------------------------------
// Live values
// ---------------------------------------------------------------------------

/// Theme id for a DISPLAY THEMES row label — only the six themes the
/// app ships (`lcars::Theme::all()`). Anything else has no theme to
/// switch to and stays inert.
pub(crate) fn theme_id_for_label(label: &str) -> Option<&'static str> {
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
pub(crate) fn device_theme_palette(config: &layout::CanvasConfig) -> layout::ThemePalette {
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
