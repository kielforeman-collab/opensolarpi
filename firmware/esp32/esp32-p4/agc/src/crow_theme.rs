//! Theme palettes for the clean-room CrowPanel UI.
//!
//! One layout, three palettes — nothing is carried by colour alone:
//! direction/state is always also a word, a shape, or a line style.
//! Hex values are taken verbatim from the clean-room mockup
//! (`crowpanel-clean-room-display-mockup`, inspected Dec 8, 2026).
//!
//! - Light: the default on load.
//! - Dark: same hues lifted; the inverter card inverts to light.
//! - E-ink: pure black on white, 3 px outlines, no colour, no gradients,
//!   no animation. State by shape/text/line style: square status dot,
//!   diamond when the generator runs, generator node dashed while idle,
//!   home node double-ruled, history solar dashed / battery thick.
//!   In E-ink the theme is fixed by the outside switch — the in-display
//!   theme buttons are disabled (see screens.rs).

/// RGB888 -> RGB565.
pub const fn rgb565(r: u8, g: u8, b: u8) -> u16 {
    ((r as u16 & 0xF8) << 8) | ((g as u16 & 0xFC) << 3) | (b as u16 >> 3)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    Light,
    Dark,
    EInk,
}

impl Theme {
    pub fn palette(self) -> Palette {
        match self {
            Theme::Light => Palette {
                bg: rgb565(0xf6, 0xf8, 0xf9),
                panel: rgb565(0xff, 0xff, 0xff),
                ink: rgb565(0x17, 0x21, 0x2b),
                muted: rgb565(0x52, 0x62, 0x6f),
                line: rgb565(0xdd, 0xe4, 0xea),
                soft: rgb565(0xee, 0xf1, 0xf3),
                solar: rgb565(0xd9, 0x77, 0x06),
                gen: rgb565(0x7c, 0x3a, 0xed),
                home: rgb565(0x25, 0x63, 0xeb),
                batt: rgb565(0x0e, 0x74, 0x90),
                solar_tint: rgb565(0xfd, 0xf0, 0xd5),
                home_tint: rgb565(0xdb, 0xea, 0xfe),
                batt_tint: rgb565(0xcf, 0xf0, 0xf5),
                inv_bg: rgb565(0x17, 0x21, 0x2b),
                inv_ink: rgb565(0xee, 0xf3, 0xf7),
                inv_label: rgb565(0x9f, 0xc6, 0xd4),
                alarm_bg: rgb565(0xee, 0xf7, 0xf0),
                alarm_ink: rgb565(0x16, 0x65, 0x34),
                alarm_dot: rgb565(0x16, 0xa3, 0x4a),
                accent: rgb565(0x0e, 0x74, 0x90),
                warn: rgb565(0xd9, 0x77, 0x06),
                outline_w: 1,
                flow_dots: true,
            },
            Theme::Dark => Palette {
                bg: rgb565(0x0f, 0x16, 0x1d),
                panel: rgb565(0x18, 0x22, 0x2c),
                ink: rgb565(0xe9, 0xf0, 0xf5),
                muted: rgb565(0x9d, 0xb0, 0xbf),
                line: rgb565(0x2c, 0x3a, 0x47),
                soft: rgb565(0x22, 0x30, 0x3c),
                solar: rgb565(0xf5, 0xa6, 0x23),
                gen: rgb565(0xa7, 0x8b, 0xfa),
                home: rgb565(0x60, 0xa5, 0xfa),
                batt: rgb565(0x38, 0xb6, 0xd3),
                solar_tint: rgb565(0x3d, 0x2f, 0x10),
                home_tint: rgb565(0x16, 0x28, 0x3d),
                batt_tint: rgb565(0x0f, 0x2e, 0x38),
                // Inverter card INVERTS in Dark (light card, dark text).
                inv_bg: rgb565(0xe9, 0xf0, 0xf5),
                inv_ink: rgb565(0x17, 0x21, 0x2b),
                inv_label: rgb565(0x0e, 0x74, 0x90),
                alarm_bg: rgb565(0x12, 0x35, 0x24),
                alarm_ink: rgb565(0x7e, 0xe2, 0xa8),
                alarm_dot: rgb565(0x22, 0xc5, 0x5e),
                accent: rgb565(0x38, 0xb6, 0xd3),
                warn: rgb565(0xf5, 0xa6, 0x23),
                outline_w: 1,
                flow_dots: true,
            },
            Theme::EInk => Palette {
                // Pure black on white. Every node colour is black; state
                // is carried by shape/text/line style, never colour.
                bg: rgb565(0xff, 0xff, 0xff),
                panel: rgb565(0xff, 0xff, 0xff),
                ink: rgb565(0x00, 0x00, 0x00),
                muted: rgb565(0x00, 0x00, 0x00),
                line: rgb565(0x00, 0x00, 0x00),
                soft: rgb565(0xff, 0xff, 0xff),
                solar: rgb565(0x00, 0x00, 0x00),
                gen: rgb565(0x00, 0x00, 0x00),
                home: rgb565(0x00, 0x00, 0x00),
                batt: rgb565(0x00, 0x00, 0x00),
                // No fills in E-ink.
                solar_tint: rgb565(0xff, 0xff, 0xff),
                home_tint: rgb565(0xff, 0xff, 0xff),
                batt_tint: rgb565(0xff, 0xff, 0xff),
                inv_bg: rgb565(0xff, 0xff, 0xff),
                inv_ink: rgb565(0x00, 0x00, 0x00),
                inv_label: rgb565(0x00, 0x00, 0x00),
                alarm_bg: rgb565(0xff, 0xff, 0xff),
                alarm_ink: rgb565(0x00, 0x00, 0x00),
                alarm_dot: rgb565(0x00, 0x00, 0x00),
                accent: rgb565(0x00, 0x00, 0x00),
                warn: rgb565(0x00, 0x00, 0x00),
                outline_w: 3,
                flow_dots: false,
            },
        }
    }
}

/// One screen's colours, resolved from the active theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub bg: u16,
    pub panel: u16,
    pub ink: u16,
    pub muted: u16,
    pub line: u16,
    /// Soft-grey row background (drawer items, Light/Dark only).
    pub soft: u16,
    pub solar: u16,
    pub gen: u16,
    pub home: u16,
    pub batt: u16,
    /// Pale chart fills (Light/Dark only; white in E-ink = no fill).
    pub solar_tint: u16,
    pub home_tint: u16,
    pub batt_tint: u16,
    pub inv_bg: u16,
    pub inv_ink: u16,
    pub inv_label: u16,
    pub alarm_bg: u16,
    pub alarm_ink: u16,
    pub alarm_dot: u16,
    /// Selected tab / pager pill / pressed theme button.
    pub accent: u16,
    /// Locked / warning text.
    pub warn: u16,
    /// Card outline thickness (1 colour themes, 3 E-ink).
    pub outline_w: i32,
    /// Animated crawling dots on the flow lines (colour themes only).
    pub flow_dots: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_is_default_palette_values() {
        let p = Theme::Light.palette();
        assert_eq!(p.bg, rgb565(0xf6, 0xf8, 0xf9));
        assert_eq!(p.solar, rgb565(0xd9, 0x77, 0x06));
        assert_eq!(p.outline_w, 1);
        assert!(p.flow_dots);
    }

    #[test]
    fn dark_inverter_card_inverts() {
        let p = Theme::Dark.palette();
        assert_eq!(p.inv_bg, rgb565(0xe9, 0xf0, 0xf5));
        assert_eq!(p.inv_ink, rgb565(0x17, 0x21, 0x2b));
    }

    #[test]
    fn eink_is_pure_black_on_white_with_thick_outlines_and_no_dots() {
        let p = Theme::EInk.palette();
        assert_eq!(p.bg, rgb565(0xff, 0xff, 0xff));
        assert_eq!(p.ink, rgb565(0x00, 0x00, 0x00));
        assert_eq!(p.solar, rgb565(0x00, 0x00, 0x00));
        assert_eq!(p.outline_w, 3);
        assert!(!p.flow_dots);
    }

    #[test]
    fn rgb565_known_values() {
        assert_eq!(rgb565(0xff, 0xff, 0xff), 0xffff);
        assert_eq!(rgb565(0x00, 0x00, 0x00), 0x0000);
        assert_eq!(rgb565(0x33, 0xff, 0x66), 0x37ec);
    }
}
