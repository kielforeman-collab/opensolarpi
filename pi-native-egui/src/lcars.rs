//! LCARS design tokens — the single source of truth for the egui app's
//! theme layer (LCARdS alignment, 2026-12-04; Picard buttons/elbows and
//! six SDK themes, 2026-12-04).
//!
//! Source hierarchy: (1) Sternbach & Okuda, *TNG Technical Manual* (1991);
//! (2) the LCARS-26 SDK themes (`picard.css`, `classic.css`,
//! `nemesis-blue.css`, `lower-decks.css`, `lower-decks-padd.css`,
//! `voyager.css` — exact palettes, the authority for every theme's
//! colours); (3) LCARdS — the component/token system (palette scales,
//! role tokens, button/elbow presets, alert-mode mechanics, animation
//! and sound models).
//!
//! Every colour resolves from the active `Theme` (default Picard).
//! Button shapes (Standard/Pill/Sidebar) and elbows are identical in
//! every theme; only the palette changes. Status/alert colours
//! (LED green, alert yellow) stay semantically the same in every theme.
//!
//! No colour/size/font literal may live in a view file again — views import
//! from here. The 11-tone scales are hardcoded hexes interpolated in OKLCH
//! from the Classic base hexes (anchors: tone 05/20/30/50/70/90/95 canon,
//! 10/40/60/80 interpolated; lightness anchors relative to the base so
//! every ramp is monotonic). They were generated offline, not at runtime.

use egui::Color32;

// ---------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------

/// The single gap size, everywhere (spec §2 + LCARdS §1.10).
pub const GAP: f32 = 5.0;

/// Inactive opacity step.
pub const OPACITY_INACTIVE: f32 = 0.7;

// ---------------------------------------------------------------------------
// Fonts
// ---------------------------------------------------------------------------

/// Condensed display face (Antonio, OFL — see assets/fonts/).
pub const FONT_ANTONIO: &str = "Antonio";
/// Bold condensed face, for numbers and titles.
pub const FONT_ANTONIO_BOLD: &str = "Antonio-Bold";

// ---------------------------------------------------------------------------
// Themes — the six LCARS-26 SDK themes. Every colour below is that
// theme's CSS variable value (see the per-theme comments); `dark` is a
// documented darken() of a named CSS colour where the theme has no
// dark panel tone of its own. Nothing here is invented.
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Theme {
    Picard,
    Classic,
    NemesisBlue,
    LowerDecks,
    LowerDecksPadd,
    Voyager,
}

impl Theme {
    pub fn all() -> [Theme; 6] {
        [
            Theme::Picard,
            Theme::Classic,
            Theme::NemesisBlue,
            Theme::LowerDecks,
            Theme::LowerDecksPadd,
            Theme::Voyager,
        ]
    }

    /// Stable id, persisted by the app (and the legacy "lcars" id).
    pub fn id(self) -> &'static str {
        match self {
            Theme::Picard => "picard",
            Theme::Classic => "classic",
            Theme::NemesisBlue => "nemesis-blue",
            Theme::LowerDecks => "lower-decks",
            Theme::LowerDecksPadd => "lower-decks-padd",
            Theme::Voyager => "voyager",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Theme::Picard => "Picard",
            Theme::Classic => "Classic",
            Theme::NemesisBlue => "Nemesis Blue",
            Theme::LowerDecks => "Lower Decks",
            Theme::LowerDecksPadd => "Lower Decks PADD",
            Theme::Voyager => "Voyager",
        }
    }

    /// Unknown (and legacy "lcars") ids fall back to the default, Picard.
    pub fn from_id(s: &str) -> Theme {
        match s {
            "classic" => Theme::Classic,
            "nemesis-blue" => Theme::NemesisBlue,
            "lower-decks" => Theme::LowerDecks,
            "lower-decks-padd" => Theme::LowerDecksPadd,
            "voyager" => Theme::Voyager,
            _ => Theme::Picard,
        }
    }

    pub fn colors(self) -> ThemeColors {
        ThemeColors::for_theme(self)
    }
}

/// One theme's base colours (all `Color32`, all from that theme's SDK
/// `:root`). Roles: `accent` = primary; `orange_red` = side-bar/alarm;
/// `pale` = warm secondary/headings; `blue` = tertiary; `bright_blue` =
/// light blue; `med_dark_blue` = darker blue; `light_gray` = default
/// fill; `ghost_gray` = near-white fill; `primary_gray` = structure
/// gray; `starlight` = near-white;
/// `dark` = dark panel; `text` = body text on black (the theme's
/// `--font-color`, except Picard whose body text is `--light-gray`).
#[derive(Clone, Copy)]
pub struct ThemeColors {
    pub accent: Color32,
    pub orange_red: Color32,
    pub pale: Color32,
    pub blue: Color32,
    pub bright_blue: Color32,
    pub med_dark_blue: Color32,
    pub light_gray: Color32,
    pub ghost_gray: Color32,
    pub primary_gray: Color32,
    /// Medium-dark gray (Picard `--medium-dark-gray`; other themes
    /// derive it as the midpoint of their primary gray and dark tones).
    pub med_dark_gray: Color32,
    pub starlight: Color32,
    pub dark: Color32,
    pub text: Color32,
}

impl ThemeColors {
    pub fn for_theme(t: Theme) -> Self {
        match t {
            // picard.css
            Theme::Picard => ThemeColors {
                accent: Color32::from_rgb(0xFF, 0x67, 0x53), // --light-orange-red
                orange_red: Color32::from_rgb(0xE7, 0x44, 0x2A), // --orange-red
                pale: Color32::from_rgb(0xFF, 0x97, 0x7B),   // --pale-orange-red
                blue: Color32::from_rgb(0x37, 0xA6, 0xD1),   // --blue
                bright_blue: Color32::from_rgb(0x41, 0xC4, 0xF7), // --bright-blue
                med_dark_blue: Color32::from_rgb(0x2A, 0x71, 0x93), // --medium-dark-blue
                light_gray: Color32::from_rgb(0x9E, 0xA5, 0xBA), // --light-gray
                ghost_gray: Color32::from_rgb(0xD2, 0xD5, 0xDF), // --ghost-gray
                primary_gray: Color32::from_rgb(0x6D, 0x74, 0x8C), // --primary-gray
                med_dark_gray: Color32::from_rgb(0x52, 0x59, 0x6E), // --medium-dark-gray
                starlight: Color32::from_rgb(0xF3, 0xF4, 0xF7), // --starlight
                dark: Color32::from_rgb(0x2F, 0x37, 0x49),   // --dark-gray
                text: Color32::from_rgb(0x9E, 0xA5, 0xBA),   // --light-gray (body)
            },
            // classic.css
            Theme::Classic => ThemeColors {
                accent: Color32::from_rgb(0xEB, 0x94, 0x3A), // --orange
                orange_red: Color32::from_rgb(0xFF, 0x22, 0x00), // --mars
                pale: Color32::from_rgb(0xFC, 0xC1, 0x9F),   // --almond-creme
                blue: Color32::from_rgb(0x88, 0x99, 0xFF),   // --bluey
                bright_blue: Color32::from_rgb(0xBA, 0xA4, 0xE5), // --african-violet
                med_dark_blue: Color32::from_rgb(0x8A, 0x72, 0xA7), // --lilac
                light_gray: Color32::from_rgb(0xD2, 0x9B, 0x7F), // --almond
                ghost_gray: Color32::from_rgb(0xED, 0xB3, 0x78), // --barley
                primary_gray: Color32::from_rgb(0xC4, 0x7D, 0x69), // --subdued-sienna
                med_dark_gray: mix(
                    Color32::from_rgb(0xC4, 0x7D, 0x69),
                    darken(Color32::from_rgb(0x89, 0x51, 0x29), 0.6),
                    0.5,
                ),
                starlight: Color32::from_rgb(0xFC, 0xC1, 0x9F), // --almond-creme
                dark: darken(Color32::from_rgb(0x89, 0x51, 0x29), 0.6), // --brown, darkened
                text: Color32::from_rgb(0xBA, 0xA4, 0xE5),      // --african-violet (--font-color)
            },
            // nemesis-blue.css
            Theme::NemesisBlue => ThemeColors {
                accent: Color32::from_rgb(0x22, 0x66, 0xFF), // --evening
                orange_red: Color32::from_rgb(0xE6, 0x3D, 0x00), // --pumpkin
                pale: Color32::from_rgb(0xFF, 0xCC, 0x99),   // --honey
                blue: Color32::from_rgb(0x66, 0x99, 0xFF),   // --cool
                bright_blue: Color32::from_rgb(0x88, 0xBB, 0xFF), // --ghost
                med_dark_blue: Color32::from_rgb(0x00, 0x48, 0xF0), // --midnight
                light_gray: Color32::from_rgb(0xD1, 0xA1, 0x6C), // --wheat
                ghost_gray: Color32::from_rgb(0xEB, 0xF0, 0xFF), // --moonbeam
                primary_gray: Color32::from_rgb(0x52, 0x52, 0x6A), // --galaxy-gray
                med_dark_gray: mix(
                    Color32::from_rgb(0x52, 0x52, 0x6A),
                    darken(Color32::from_rgb(0x52, 0x52, 0x6A), 0.55),
                    0.5,
                ),
                starlight: Color32::from_rgb(0xEB, 0xF0, 0xFF), // --moonbeam
                dark: darken(Color32::from_rgb(0x52, 0x52, 0x6A), 0.55), // --galaxy-gray, darkened
                text: Color32::from_rgb(0x66, 0x99, 0xFF),      // --cool (--font-color)
            },
            // lower-decks.css (all-orange; roles spread across its 7 hues)
            Theme::LowerDecks => ThemeColors {
                accent: Color32::from_rgb(0xFF, 0x99, 0x11), // --daybreak
                orange_red: Color32::from_rgb(0xFF, 0x44, 0x00), // --october-sunset
                pale: Color32::from_rgb(0xFF, 0xCC, 0x99),   // --honey
                blue: Color32::from_rgb(0xFF, 0xAA, 0x44),   // --harvestgold
                bright_blue: Color32::from_rgb(0xFF, 0x99, 0x11), // --daybreak
                med_dark_blue: Color32::from_rgb(0xCC, 0x55, 0x00), // --pumpkin-pie
                light_gray: Color32::from_rgb(0xFF, 0xEE, 0xCC), // --butter
                ghost_gray: Color32::from_rgb(0xFF, 0x77, 0x00), // --orange
                primary_gray: Color32::from_rgb(0xFF, 0x77, 0x00), // --orange
                med_dark_gray: mix(
                    Color32::from_rgb(0xFF, 0x77, 0x00),
                    darken(Color32::from_rgb(0xCC, 0x55, 0x00), 0.6),
                    0.5,
                ),
                starlight: Color32::from_rgb(0xFF, 0xEE, 0xCC), // --butter
                dark: darken(Color32::from_rgb(0xCC, 0x55, 0x00), 0.6), // --pumpkin-pie, darkened
                text: Color32::from_rgb(0xFF, 0x99, 0x11),      // --daybreak (--font-color)
            },
            // lower-decks-padd.css
            Theme::LowerDecksPadd => ThemeColors {
                accent: Color32::from_rgb(0x55, 0x88, 0xEE), // --alpha-blue
                orange_red: Color32::from_rgb(0xFF, 0x33, 0x00), // --sunset-red
                pale: Color32::from_rgb(0x99, 0xCC, 0xFF),   // --arctic-snow
                blue: Color32::from_rgb(0x77, 0x99, 0xDD),   // --beta-blue
                bright_blue: Color32::from_rgb(0x88, 0xEE, 0xFF), // --radioactive
                med_dark_blue: Color32::from_rgb(0x34, 0x44, 0x70), // --night-cloud
                light_gray: Color32::from_rgb(0x66, 0xCC, 0xFF), // --arctic-ice
                ghost_gray: Color32::from_rgb(0xF3, 0xF3, 0xFC), // --starship-white
                primary_gray: Color32::from_rgb(0x45, 0x55, 0x80), // --night-rain
                med_dark_gray: mix(
                    Color32::from_rgb(0x45, 0x55, 0x80),
                    Color32::from_rgb(0x34, 0x44, 0x70),
                    0.5,
                ),
                starlight: Color32::from_rgb(0xF3, 0xF3, 0xFC), // --starship-white
                dark: Color32::from_rgb(0x34, 0x44, 0x70),      // --night-cloud
                text: Color32::from_rgb(0x77, 0x99, 0xDD),      // --beta-blue (--font-color)
            },
            // voyager.css
            Theme::Voyager => ThemeColors {
                accent: Color32::from_rgb(0xFF, 0xBB, 0x33), // --command-gold
                orange_red: Color32::from_rgb(0xFF, 0x33, 0x00), // --red-alert
                pale: Color32::from_rgb(0xFF, 0xE1, 0xCA),   // --pumpkin-seed
                blue: Color32::from_rgb(0x22, 0x88, 0xFF),   // --science-blue
                bright_blue: Color32::from_rgb(0x55, 0xA7, 0xFF), // --andorian-blue
                med_dark_blue: Color32::from_rgb(0x70, 0xB5, 0xFF), // --sky
                light_gray: Color32::from_rgb(0xBE, 0xC2, 0xCF), // --luna
                ghost_gray: Color32::from_rgb(0xE6, 0xF2, 0xFF), // --frozen-pond
                primary_gray: Color32::from_rgb(0x82, 0x8C, 0xAD), // --silver
                med_dark_gray: mix(
                    Color32::from_rgb(0x82, 0x8C, 0xAD),
                    darken(Color32::from_rgb(0x58, 0x5A, 0x68), 0.55),
                    0.5,
                ),
                starlight: Color32::from_rgb(0xE6, 0xF2, 0xFF), // --frozen-pond
                dark: darken(Color32::from_rgb(0x58, 0x5A, 0x68), 0.55), // --smoke, darkened
                text: Color32::from_rgb(0x70, 0xB5, 0xFF),      // --sky (--font-color)
            },
        }
    }
}

/// The active theme, app-wide (Picard = 0). Set once at startup from
/// the saved id and whenever the user picks a theme in Settings.
static CURRENT_THEME: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

fn theme_index(t: Theme) -> u8 {
    match t {
        Theme::Picard => 0,
        Theme::Classic => 1,
        Theme::NemesisBlue => 2,
        Theme::LowerDecks => 3,
        Theme::LowerDecksPadd => 4,
        Theme::Voyager => 5,
    }
}

fn theme_from_index(i: u8) -> Theme {
    match i {
        1 => Theme::Classic,
        2 => Theme::NemesisBlue,
        3 => Theme::LowerDecks,
        4 => Theme::LowerDecksPadd,
        5 => Theme::Voyager,
        _ => Theme::Picard,
    }
}

pub fn set_theme(t: Theme) {
    CURRENT_THEME.store(theme_index(t), std::sync::atomic::Ordering::SeqCst);
}

pub fn theme() -> Theme {
    theme_from_index(CURRENT_THEME.load(std::sync::atomic::Ordering::SeqCst))
}

fn cur() -> ThemeColors {
    theme().colors()
}

/// Theme colour accessors — every colour resolves from the active theme.
pub fn accent() -> Color32 {
    cur().accent
}
pub fn orange_red() -> Color32 {
    cur().orange_red
}
pub fn pale() -> Color32 {
    cur().pale
}
pub fn blue() -> Color32 {
    cur().blue
}
pub fn bright_blue() -> Color32 {
    cur().bright_blue
}
pub fn med_dark_blue() -> Color32 {
    cur().med_dark_blue
}
pub fn primary_gray() -> Color32 {
    cur().primary_gray
}
pub fn dark() -> Color32 {
    cur().dark
}
/// Body text on black (the theme's `--font-color`).
pub fn text() -> Color32 {
    cur().text
}
/// Numbers/headings (the theme's pale tone).
pub fn text_number() -> Color32 {
    cur().pale
}

/// LED green — a data colour, pinned (not a theme colour).
pub const GREEN: Color32 = Color32::from_rgb(0x33, 0xCC, 0x99);
/// Alert yellow — a data colour, pinned (not a theme colour).
pub const ALERT_YELLOW: Color32 = Color32::from_rgb(0xFF, 0xFF, 0x99);
pub const BLACK: Color32 = Color32::BLACK;
/// Dark text on light fills (black in every theme).
pub const TEXT_ON_LIGHT: Color32 = BLACK;

// ---------------------------------------------------------------------------
// Colour helpers (LCARdS §1.2 — hover/pressed colours derive from the base)
// ---------------------------------------------------------------------------

pub fn alpha(c: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a.clamp(0.0, 1.0) * 255.0) as u8)
}

/// Mix `c` toward white by `t` (0 = the colour, 1 = white).
pub fn lighten(c: Color32, t: f32) -> Color32 {
    let m = |v: u8| (v as f32 * (1.0 - t) + 255.0 * t) as u8;
    Color32::from_rgb(m(c.r()), m(c.g()), m(c.b()))
}

/// Mix `c` toward black by `t` (0 = the colour, 1 = black).
pub fn darken(c: Color32, t: f32) -> Color32 {
    let m = |v: u8| (v as f32 * (1.0 - t)) as u8;
    Color32::from_rgb(m(c.r()), m(c.g()), m(c.b()))
}

/// Mix `c1` toward `c2` by `w` (0 = c1, 1 = c2).
pub fn mix(c1: Color32, c2: Color32, w: f32) -> Color32 {
    let m = |a: u8, b: u8| (a as f32 * (1.0 - w) + b as f32 * w) as u8;
    Color32::from_rgb(m(c1.r(), c2.r()), m(c1.g(), c2.g()), m(c1.b(), c2.b()))
}

/// Desaturate `c` toward its own grey by `t` (0 = the colour, 1 = grey).
pub fn desaturate(c: Color32, t: f32) -> Color32 {
    let g = (c.r() as f32 * 0.299 + c.g() as f32 * 0.587 + c.b() as f32 * 0.114) as u8;
    mix(c, Color32::from_rgb(g, g, g), t)
}

// ---------------------------------------------------------------------------
// Alert modes — the whole palette shifts in place (LCARdS §1.7)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AlertMode {
    Green,
    Red,
    Yellow,
    Blue,
    Gray,
    Black,
}

impl AlertMode {
    pub fn label(self) -> &'static str {
        match self {
            AlertMode::Green => "GREEN",
            AlertMode::Red => "RED",
            AlertMode::Yellow => "YELLOW",
            AlertMode::Blue => "BLUE",
            AlertMode::Gray => "GRAY",
            AlertMode::Black => "BLACK",
        }
    }

    /// The alert pill's fill colour for this mode (theme-aware).
    pub fn pill_color(self, pal: &Palette) -> Color32 {
        match self {
            AlertMode::Green => GREEN,
            AlertMode::Red => pal.brick,
            AlertMode::Yellow => ALERT_YELLOW,
            AlertMode::Blue => pal.blue,
            AlertMode::Gray => pal.quaternary,
            AlertMode::Black => Color32::from_rgb(0x33, 0x33, 0x33),
        }
    }
}

/// The palette a view draws with. `for_theme(t)` is the green-alert
/// palette for that theme; `normal()` is the active theme's;
/// `shifted(mode)` recolours the structure in place for an alert mode.
/// Data colours (LED green, flow pipes, pack SOC) are pinned — callers use
/// the `GREEN` const / the theme accessors directly for those, never the
/// shifted palette.
#[derive(Clone)]
pub struct Palette {
    pub primary: Color32,
    pub secondary: Color32,
    pub tertiary: Color32,
    pub quaternary: Color32,
    pub text_on_dark: Color32,
    pub text_number: Color32,
    pub text_on_light: Color32,
    pub blue: Color32,
    pub sky: Color32,
    pub brick: Color32,
    pub gold: Color32,
    pub dark: Color32,
    pub pale: Color32,
    pub light_gray: Color32,
    pub ghost_gray: Color32,
    pub med_dark_gray: Color32,
    pub text_dim: Color32,
}

impl Palette {
    /// The green-alert palette for a theme.
    pub fn for_theme(t: Theme) -> Self {
        let c = t.colors();
        Palette {
            primary: c.accent,
            secondary: c.pale,
            tertiary: c.blue,
            quaternary: c.primary_gray,
            text_on_dark: c.text,
            text_number: c.pale,
            text_on_light: TEXT_ON_LIGHT,
            blue: c.bright_blue,
            sky: c.med_dark_blue,
            brick: c.orange_red,
            gold: c.pale,
            dark: c.dark,
            pale: c.pale,
            light_gray: c.light_gray,
            ghost_gray: c.ghost_gray,
            med_dark_gray: c.med_dark_gray,
            text_dim: mix(c.primary_gray, c.starlight, 0.45),
        }
    }

    /// The green-alert palette for the active theme.
    pub fn normal() -> Self {
        Palette::for_theme(theme())
    }

    /// Whole-palette shift for an alert mode. Structure colours move
    /// toward the alert hue; text stays readable on black.
    pub fn shifted(mode: AlertMode) -> Self {
        let n = Palette::normal();
        match mode {
            AlertMode::Green => n,
            AlertMode::Red => Palette {
                primary: n.brick,
                secondary: mix(n.secondary, n.brick, 0.55),
                tertiary: mix(n.tertiary, n.brick, 0.55),
                quaternary: mix(n.quaternary, n.brick, 0.45),
                blue: mix(n.blue, n.brick, 0.55),
                sky: mix(n.sky, n.brick, 0.55),
                brick: n.brick,
                gold: mix(n.gold, n.brick, 0.5),
                pale: mix(n.pale, n.brick, 0.55),
                light_gray: mix(n.light_gray, n.brick, 0.5),
                ghost_gray: mix(n.ghost_gray, n.brick, 0.5),
                text_dim: mix(n.text_dim, n.brick, 0.5),
                ..n
            },
            AlertMode::Yellow => Palette {
                primary: mix(n.primary, ALERT_YELLOW, 0.55),
                secondary: mix(n.secondary, ALERT_YELLOW, 0.5),
                tertiary: mix(n.tertiary, ALERT_YELLOW, 0.5),
                quaternary: mix(n.quaternary, ALERT_YELLOW, 0.4),
                blue: mix(n.blue, ALERT_YELLOW, 0.5),
                sky: mix(n.sky, ALERT_YELLOW, 0.5),
                brick: mix(n.brick, ALERT_YELLOW, 0.5),
                gold: n.gold,
                pale: mix(n.pale, ALERT_YELLOW, 0.5),
                light_gray: mix(n.light_gray, ALERT_YELLOW, 0.4),
                ghost_gray: mix(n.ghost_gray, ALERT_YELLOW, 0.4),
                text_dim: mix(n.text_dim, ALERT_YELLOW, 0.4),
                ..n
            },
            AlertMode::Blue => Palette {
                primary: mix(n.primary, n.blue, 0.55),
                secondary: mix(n.secondary, n.blue, 0.5),
                tertiary: mix(n.tertiary, n.blue, 0.5),
                quaternary: mix(n.quaternary, n.blue, 0.4),
                blue: n.blue,
                sky: n.sky,
                brick: mix(n.brick, n.blue, 0.5),
                gold: mix(n.gold, n.blue, 0.5),
                pale: mix(n.pale, n.blue, 0.5),
                light_gray: mix(n.light_gray, n.blue, 0.5),
                ghost_gray: mix(n.ghost_gray, n.blue, 0.5),
                text_dim: mix(n.text_dim, n.blue, 0.5),
                ..n
            },
            AlertMode::Gray => Palette {
                primary: desaturate(n.primary, 0.85),
                secondary: desaturate(n.secondary, 0.85),
                tertiary: desaturate(n.tertiary, 0.85),
                quaternary: desaturate(n.quaternary, 0.5),
                blue: desaturate(n.blue, 0.85),
                sky: desaturate(n.sky, 0.85),
                brick: desaturate(n.brick, 0.85),
                gold: desaturate(n.gold, 0.85),
                pale: desaturate(n.pale, 0.85),
                light_gray: desaturate(n.light_gray, 0.85),
                ghost_gray: desaturate(n.ghost_gray, 0.85),
                text_dim: desaturate(n.text_dim, 0.85),
                ..n
            },
            AlertMode::Black => Palette {
                primary: darken(desaturate(n.primary, 0.9), 0.55),
                secondary: darken(desaturate(n.secondary, 0.9), 0.55),
                tertiary: darken(desaturate(n.tertiary, 0.9), 0.55),
                quaternary: darken(n.quaternary, 0.4),
                blue: darken(desaturate(n.blue, 0.9), 0.55),
                sky: darken(desaturate(n.sky, 0.9), 0.55),
                brick: darken(desaturate(n.brick, 0.9), 0.55),
                gold: darken(desaturate(n.gold, 0.9), 0.55),
                pale: darken(desaturate(n.pale, 0.9), 0.55),
                light_gray: darken(desaturate(n.light_gray, 0.9), 0.55),
                ghost_gray: darken(desaturate(n.ghost_gray, 0.9), 0.55),
                text_dim: darken(desaturate(n.text_dim, 0.9), 0.55),
                ..n
            },
        }
    }
}

// ---------------------------------------------------------------------------
// Animation helpers (LCARdS §1.8) — egui-time functions returning the
// current frame's transform. All no-ops when reduced motion is on.
// ---------------------------------------------------------------------------

/// Reduced motion: egui 0.36 does not expose the OS setting, so this honours
/// `OPENSOLARPI_REDUCED_MOTION=1`. When on, bounce/pulse/glow/fade all
/// resolve to their end state immediately.
pub fn reduced_motion() -> bool {
    static RM: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *RM.get_or_init(|| std::env::var("OPENSOLARPI_REDUCED_MOTION").is_ok_and(|v| v != "0"))
}

/// Bounce on tap: 400 ms, scale_max 1.08, 2 bounces. `t` is seconds since
/// the tap; returns the scale factor (1.0 when idle).
pub fn bounce_scale(t: f32) -> f32 {
    const DUR: f32 = 0.4;
    if t < 0.0 || t >= DUR {
        return 1.0;
    }
    let p = t / DUR;
    1.0 + 0.08 * (1.0 - p) * (p * std::f32::consts::PI * 2.0).sin().abs()
}

/// Pulse while on: loops, max scale 1.05. `t` is absolute time.
pub fn pulse_scale(t: f32) -> f32 {
    1.0 + 0.05 * (0.5 + 0.5 * (t * std::f32::consts::PI * 2.0 / 1.6).sin())
}

/// Glow on hover: 0..1 alpha ramp, driven by egui's animated bool.
pub fn glow_alpha(ctx: &egui::Context, id: egui::Id, hovered: bool) -> f32 {
    ctx.animate_bool(id, hovered)
}

// ---------------------------------------------------------------------------
// Sound events (LCARdS §1.9) — the hookup point for the synthesised sounds.
// Sounds stay OFF by default behind a master switch (Settings →
// Appearance); `sound::play` is a no-op while off.
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SoundEvent {
    CardTap,
    CardHold,
    CardDoubleTap,
    CardHover,
    ToggleOn,
    ToggleOff,
    ViewSwitch,
    AlertRed,
    AlertYellow,
    AlertClear,
}
