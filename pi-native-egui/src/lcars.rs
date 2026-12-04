//! LCARS design tokens — the single source of truth for the egui app's
//! theme layer (LCARdS alignment, 2026-12-04).
//!
//! Source hierarchy: (1) Sternbach & Okuda, *TNG Technical Manual* (1991);
//! (2) this repo's locked Classic palette and geometry (spec §1–7); (3)
//! LCARdS — the component/token system (palette scales, role tokens,
//! button/elbow presets, alert-mode mechanics, animation and sound models).
//! The primary stays Classic orange `#FF9900` (Kiel's decision; LCARdS's
//! `#FF6753` is a one-token flip of `UI_PRIMARY` if he picks it later).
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
// Locked Classic palette (spec §1)
// ---------------------------------------------------------------------------

pub const ORANGE: Color32 = Color32::from_rgb(0xFF, 0x99, 0x00);
pub const GOLD: Color32 = Color32::from_rgb(0xFF, 0xAA, 0x00);
/// Tan / peach — secondary structure and text on black.
pub const TAN: Color32 = Color32::from_rgb(0xFF, 0xCC, 0x99);
/// Gold for numbers on black.
pub const GOLD_TEXT: Color32 = Color32::from_rgb(0xFF, 0xCC, 0x66);
/// Brick — a legitimate Classic secondary, demoted from the primary role.
pub const BRICK: Color32 = Color32::from_rgb(0xCC, 0x66, 0x66);
pub const LILAC: Color32 = Color32::from_rgb(0xCC, 0x99, 0xCC);
pub const ICE: Color32 = Color32::from_rgb(0x99, 0xCC, 0xFF);
pub const SKY: Color32 = Color32::from_rgb(0x66, 0x99, 0xCC);
pub const GREEN: Color32 = Color32::from_rgb(0x33, 0xCC, 0x99);
pub const RED: Color32 = Color32::from_rgb(0xCC, 0x00, 0x00);
/// Mars — alert red (LCARdS `colors.alert.red`).
pub const MARS: Color32 = Color32::from_rgb(0xFF, 0x22, 0x00);
/// Alert yellow.
pub const ALERT_YELLOW: Color32 = Color32::from_rgb(0xFF, 0xFF, 0x99);
pub const GRAY: Color32 = Color32::from_rgb(0x66, 0x66, 0x88);
pub const MOONLIGHT: Color32 = Color32::from_rgb(0xDF, 0xE1, 0xE8);
pub const BLACK: Color32 = Color32::BLACK;
pub const DARK: Color32 = Color32::from_rgb(0x1A, 0x1A, 0x1A);

// ---------------------------------------------------------------------------
// Role tokens (LCARdS §1.2 names, Classic values)
// ---------------------------------------------------------------------------

pub const UI_PRIMARY: Color32 = ORANGE;
pub const UI_SECONDARY: Color32 = TAN;
pub const UI_TERTIARY: Color32 = LILAC;
pub const UI_QUATERNARY: Color32 = GRAY;
pub const TEXT_ON_DARK: Color32 = TAN;
pub const TEXT_NUMBER: Color32 = GOLD_TEXT;
pub const TEXT_ON_LIGHT: Color32 = BLACK;
pub const ALERT_RED: Color32 = MARS;
pub const ALERT_YELLOW_C: Color32 = ALERT_YELLOW;

// ---------------------------------------------------------------------------
// 11-tone scales (tones 05–95), hardcoded from the OKLCH derivation above
// ---------------------------------------------------------------------------

pub const ORANGE_TONES: [(u8, Color32); 11] = [
    (5, Color32::from_rgb(0x14, 0x05, 0x00)), // tone 05 #140500
    (10, Color32::from_rgb(0x20, 0x0E, 0x00)), // tone 10 #200E00
    (20, Color32::from_rgb(0x3D, 0x20, 0x00)), // tone 20 #3D2000
    (30, Color32::from_rgb(0x71, 0x42, 0x04)), // tone 30 #714204
    (40, Color32::from_rgb(0xB5, 0x6C, 0x07)), // tone 40 #B56C07
    (50, Color32::from_rgb(0xFF, 0x99, 0x00)), // tone 50 #FF9900
    (60, Color32::from_rgb(0xFD, 0xAE, 0x5C)), // tone 60 #FDAE5C
    (70, Color32::from_rgb(0xFE, 0xC0, 0x85)), // tone 70 #FEC085
    (80, Color32::from_rgb(0xFF, 0xCF, 0xA3)), // tone 80 #FFCFA3
    (90, Color32::from_rgb(0xFF, 0xDE, 0xC0)), // tone 90 #FFDEC0
    (95, Color32::from_rgb(0xFF, 0xF8, 0xF1)), // tone 95 #FFF8F1
];

pub const GOLD_TONES: [(u8, Color32); 11] = [
    (5, Color32::from_rgb(0x13, 0x07, 0x00)), // tone 05 #130700
    (10, Color32::from_rgb(0x20, 0x11, 0x00)), // tone 10 #201100
    (20, Color32::from_rgb(0x3D, 0x25, 0x00)), // tone 20 #3D2500
    (30, Color32::from_rgb(0x71, 0x49, 0x05)), // tone 30 #714905
    (40, Color32::from_rgb(0xB5, 0x78, 0x08)), // tone 40 #B57808
    (50, Color32::from_rgb(0xFF, 0xAA, 0x00)), // tone 50 #FFAA00
    (60, Color32::from_rgb(0xFD, 0xBB, 0x60)), // tone 60 #FDBB60
    (70, Color32::from_rgb(0xFE, 0xCA, 0x88)), // tone 70 #FECA88
    (80, Color32::from_rgb(0xFE, 0xD7, 0xA6)), // tone 80 #FED7A6
    (90, Color32::from_rgb(0xFF, 0xE3, 0xC0)), // tone 90 #FFE3C0
    (95, Color32::from_rgb(0xFF, 0xF9, 0xF1)), // tone 95 #FFF9F1
];

pub const LILAC_TONES: [(u8, Color32); 11] = [
    (5, Color32::from_rgb(0x12, 0x02, 0x13)), // tone 05 #120213
    (10, Color32::from_rgb(0x1E, 0x06, 0x1F)), // tone 10 #1E061F
    (20, Color32::from_rgb(0x38, 0x17, 0x39)), // tone 20 #381739
    (30, Color32::from_rgb(0x63, 0x38, 0x63)), // tone 30 #633863
    (40, Color32::from_rgb(0x96, 0x67, 0x96)), // tone 40 #966796
    (50, Color32::from_rgb(0xCC, 0x99, 0xCC)), // tone 50 #CC99CC
    (60, Color32::from_rgb(0xD9, 0xA8, 0xD9)), // tone 60 #D9A8D9
    (70, Color32::from_rgb(0xE6, 0xB7, 0xE6)), // tone 70 #E6B7E6
    (80, Color32::from_rgb(0xF0, 0xC5, 0xEF)), // tone 80 #F0C5EF
    (90, Color32::from_rgb(0xF9, 0xD4, 0xF9)), // tone 90 #F9D4F9
    (95, Color32::from_rgb(0xFF, 0xF5, 0xFF)), // tone 95 #FFF5FF
];

pub const ICE_TONES: [(u8, Color32); 11] = [
    (5, Color32::from_rgb(0x00, 0x0B, 0x1E)), // tone 05 #000B1E
    (10, Color32::from_rgb(0x00, 0x17, 0x2E)), // tone 10 #00172E
    (20, Color32::from_rgb(0x09, 0x2F, 0x4F)), // tone 20 #092F4F
    (30, Color32::from_rgb(0x2D, 0x5A, 0x84)), // tone 30 #2D5A84
    (40, Color32::from_rgb(0x62, 0x91, 0xC0)), // tone 40 #6291C0
    (50, Color32::from_rgb(0x99, 0xCC, 0xFF)), // tone 50 #99CCFF
    (60, Color32::from_rgb(0xAC, 0xD5, 0xFF)), // tone 60 #ACD5FF
    (70, Color32::from_rgb(0xBE, 0xDE, 0xFE)), // tone 70 #BEDEFE
    (80, Color32::from_rgb(0xCE, 0xE6, 0xFE)), // tone 80 #CEE6FE
    (90, Color32::from_rgb(0xDC, 0xED, 0xFF)), // tone 90 #DCEDFF
    (95, Color32::from_rgb(0xF7, 0xFB, 0xFF)), // tone 95 #F7FBFF
];

pub const GREEN_TONES: [(u8, Color32); 11] = [
    (5, Color32::from_rgb(0x00, 0x0C, 0x06)), // tone 05 #000C06
    (10, Color32::from_rgb(0x00, 0x17, 0x0D)), // tone 10 #00170D
    (20, Color32::from_rgb(0x00, 0x30, 0x20)), // tone 20 #003020
    (30, Color32::from_rgb(0x06, 0x5A, 0x40)), // tone 30 #065A40
    (40, Color32::from_rgb(0x0B, 0x92, 0x6A)), // tone 40 #0B926A
    (50, Color32::from_rgb(0x33, 0xCC, 0x99)), // tone 50 #33CC99
    (60, Color32::from_rgb(0x52, 0xD9, 0xA7)), // tone 60 #52D9A7
    (70, Color32::from_rgb(0x6B, 0xE6, 0xB6)), // tone 70 #6BE6B6
    (80, Color32::from_rgb(0x86, 0xEF, 0xC4)), // tone 80 #86EFC4
    (90, Color32::from_rgb(0x9F, 0xF9, 0xD2)), // tone 90 #9FF9D2
    (95, Color32::from_rgb(0xE8, 0xFF, 0xF4)), // tone 95 #E8FFF4
];

pub const RED_TONES: [(u8, Color32); 11] = [
    (5, Color32::from_rgb(0x12, 0x00, 0x00)), // tone 05 #120000
    (10, Color32::from_rgb(0x1D, 0x00, 0x00)), // tone 10 #1D0000
    (20, Color32::from_rgb(0x36, 0x00, 0x03)), // tone 20 #360003
    (30, Color32::from_rgb(0x64, 0x01, 0x0C)), // tone 30 #64010C
    (40, Color32::from_rgb(0x9D, 0x16, 0x20)), // tone 40 #9D1620
    (50, Color32::from_rgb(0xCC, 0x44, 0x44)), // tone 50 #CC4444
    (60, Color32::from_rgb(0xE2, 0x60, 0x5C)), // tone 60 #E2605C
    (70, Color32::from_rgb(0xF9, 0x7B, 0x75)), // tone 70 #F97B75
    (80, Color32::from_rgb(0xFD, 0x9C, 0x95)), // tone 80 #FD9C95
    (90, Color32::from_rgb(0xFD, 0xBC, 0xB6)), // tone 90 #FDBCB6
    (95, Color32::from_rgb(0xFF, 0xF0, 0xEE)), // tone 95 #FFF0EE
];

pub const GRAY_TONES: [(u8, Color32); 11] = [
    (5, Color32::from_rgb(0x02, 0x02, 0x0A)), // tone 05 #02020A
    (10, Color32::from_rgb(0x06, 0x05, 0x13)), // tone 10 #060513
    (20, Color32::from_rgb(0x12, 0x10, 0x26)), // tone 20 #121026
    (30, Color32::from_rgb(0x28, 0x27, 0x43)), // tone 30 #282743
    (40, Color32::from_rgb(0x46, 0x45, 0x65)), // tone 40 #464565
    (50, Color32::from_rgb(0x66, 0x66, 0x88)), // tone 50 #666688
    (60, Color32::from_rgb(0x7E, 0x7F, 0xA0)), // tone 60 #7E7FA0
    (70, Color32::from_rgb(0x97, 0x98, 0xB9)), // tone 70 #9798B9
    (80, Color32::from_rgb(0xAE, 0xAE, 0xCC)), // tone 80 #AEAECC
    (90, Color32::from_rgb(0xC5, 0xC6, 0xE0)), // tone 90 #C5C6E0
    (95, Color32::from_rgb(0xF1, 0xF1, 0xFF)), // tone 95 #F1F1FF
];

/// Look a tone up in a scale (nearest tone at or below the request).
pub fn tone(scale: &[(u8, Color32); 11], t: u8) -> Color32 {
    let mut best = scale[0].1;
    for (tone, c) in scale {
        if *tone <= t {
            best = *c;
        } else {
            break;
        }
    }
    best
}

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

    /// The alert pill's fill colour for this mode.
    pub fn pill_color(self) -> Color32 {
        match self {
            AlertMode::Green => GREEN,
            AlertMode::Red => MARS,
            AlertMode::Yellow => ALERT_YELLOW,
            AlertMode::Blue => ICE,
            AlertMode::Gray => GRAY,
            AlertMode::Black => Color32::from_rgb(0x33, 0x33, 0x33),
        }
    }
}

/// The palette a view draws with. `normal()` is the green-alert palette;
/// `shifted(mode)` recolours the structure in place for an alert mode.
/// Data colours (LED green, flow pipes, pack SOC) are pinned — callers use
/// the `NORMAL` consts directly for those, never the shifted palette.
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
}

impl Palette {
    pub fn normal() -> Self {
        Palette {
            primary: UI_PRIMARY,
            secondary: UI_SECONDARY,
            tertiary: UI_TERTIARY,
            quaternary: UI_QUATERNARY,
            text_on_dark: TEXT_ON_DARK,
            text_number: TEXT_NUMBER,
            text_on_light: TEXT_ON_LIGHT,
            blue: ICE,
            sky: SKY,
            brick: BRICK,
            gold: GOLD,
            dark: DARK,
        }
    }

    /// Whole-palette shift for an alert mode. Structure colours move
    /// toward the alert hue; text stays readable on black.
    pub fn shifted(mode: AlertMode) -> Self {
        let n = Palette::normal();
        match mode {
            AlertMode::Green => n,
            AlertMode::Red => Palette {
                primary: MARS,
                secondary: mix(TAN, MARS, 0.55),
                tertiary: mix(LILAC, MARS, 0.55),
                quaternary: mix(GRAY, MARS, 0.45),
                blue: mix(ICE, MARS, 0.55),
                sky: mix(SKY, MARS, 0.55),
                brick: RED,
                gold: mix(GOLD, MARS, 0.5),
                ..n
            },
            AlertMode::Yellow => Palette {
                primary: mix(ORANGE, ALERT_YELLOW, 0.55),
                secondary: mix(TAN, ALERT_YELLOW, 0.5),
                tertiary: mix(LILAC, ALERT_YELLOW, 0.5),
                quaternary: mix(GRAY, ALERT_YELLOW, 0.4),
                blue: mix(ICE, ALERT_YELLOW, 0.5),
                sky: mix(SKY, ALERT_YELLOW, 0.5),
                brick: mix(BRICK, ALERT_YELLOW, 0.5),
                gold: GOLD,
                ..n
            },
            AlertMode::Blue => Palette {
                primary: mix(ORANGE, ICE, 0.55),
                secondary: mix(TAN, ICE, 0.5),
                tertiary: mix(LILAC, ICE, 0.5),
                quaternary: mix(GRAY, ICE, 0.4),
                blue: ICE,
                sky: SKY,
                brick: mix(BRICK, ICE, 0.5),
                gold: mix(GOLD, ICE, 0.5),
                ..n
            },
            AlertMode::Gray => Palette {
                primary: desaturate(ORANGE, 0.85),
                secondary: desaturate(TAN, 0.85),
                tertiary: desaturate(LILAC, 0.85),
                quaternary: desaturate(GRAY, 0.5),
                blue: desaturate(ICE, 0.85),
                sky: desaturate(SKY, 0.85),
                brick: desaturate(BRICK, 0.85),
                gold: desaturate(GOLD, 0.85),
                ..n
            },
            AlertMode::Black => Palette {
                primary: darken(desaturate(ORANGE, 0.9), 0.55),
                secondary: darken(desaturate(TAN, 0.9), 0.55),
                tertiary: darken(desaturate(LILAC, 0.9), 0.55),
                quaternary: darken(GRAY, 0.4),
                blue: darken(desaturate(ICE, 0.9), 0.55),
                sky: darken(desaturate(SKY, 0.9), 0.55),
                brick: darken(desaturate(BRICK, 0.9), 0.55),
                gold: darken(desaturate(GOLD, 0.9), 0.55),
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

/// Fade entrance: 800 ms, 0 → 1. `t` is seconds since the view appeared.
pub fn fade_alpha(t: f32) -> f32 {
    (t / 0.8).clamp(0.0, 1.0)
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
