//! Split from `layout.rs` (Phase 2.2) — moved verbatim;
//! visibility widened to pub(crate) where siblings need it.

#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
use egui::Color32;
use serde_json::Value;

// ---------------------------------------------------------------------------
// Binding resolution against a daemon snapshot
// ---------------------------------------------------------------------------

/// One precompiled segment of a binding path (Phase 2.2): paths are
/// parsed once at layout load instead of split/parsed every frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PathSeg {
    Key(String),
    Index(usize),
}

/// A binding path precompiled into segments. `compile` applies the
/// exact validation `resolve_path` always did (empty segment, bad
/// index, or trailing junk after `]` is a miss); `resolve` then walks
/// the snapshot with no string work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompiledPath {
    pub segs: Vec<PathSeg>,
}

impl CompiledPath {
    pub fn compile(path: &str) -> Option<CompiledPath> {
        let mut segs = Vec::new();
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
                segs.push(PathSeg::Key(key.to_string()));
            }
            let mut r = rest;
            while let Some(stripped) = r.strip_prefix('[') {
                let end = stripped.find(']')?;
                let idx: usize = stripped[..end].parse().ok()?;
                segs.push(PathSeg::Index(idx));
                r = &stripped[end + 1..];
            }
            if !r.is_empty() {
                return None;
            }
        }
        Some(CompiledPath { segs })
    }

    pub fn resolve<'a>(&self, snapshot: &'a Value) -> Option<&'a Value> {
        let mut cur = snapshot;
        for seg in &self.segs {
            cur = match seg {
                PathSeg::Key(k) => cur.get(k)?,
                PathSeg::Index(i) => cur.get(*i)?,
            };
        }
        Some(cur)
    }
}

/// Resolve a dot-path with `[n]` indexes into a snapshot value.
/// `totals.pv_power_w`, `inverters[0].mppts[2].power_w`,
/// `battery_bank.soc_pct`, `site_name`. Returns `None` on any miss.
/// (Compiles per call; hot paths use the doc's precompiled cache.)
pub fn resolve_path<'a>(snapshot: &'a Value, path: &str) -> Option<&'a Value> {
    CompiledPath::compile(path)?.resolve(snapshot)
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

/// A binding with its path precompiled (Phase 2.2). The renderer
/// resolves through the layout doc's cache of these; formatting and
/// threshold rules are identical to `resolve_binding`.
#[derive(Clone, Debug)]
pub struct CompiledBinding {
    pub path: CompiledPath,
    pub binding: Binding,
}

impl CompiledBinding {
    pub fn compile(b: &Binding) -> Option<CompiledBinding> {
        Some(CompiledBinding {
            path: CompiledPath::compile(&b.path)?,
            binding: b.clone(),
        })
    }
    pub fn resolve(&self, snapshot: &Value) -> Option<ResolvedBinding> {
        format_resolved(self.path.resolve(snapshot)?, &self.binding)
    }
}

pub fn resolve_binding(snapshot: &Value, b: &Binding) -> Option<ResolvedBinding> {
    format_resolved(resolve_path(snapshot, &b.path)?, b)
}

/// `resolve_binding` through a precompiled path when the doc cache
/// has one for this binding's path; falls back to compiling.
pub fn resolve_binding_compiled(
    snapshot: &Value,
    b: &Binding,
    compiled: Option<&CompiledPath>,
) -> Option<ResolvedBinding> {
    match compiled {
        Some(p) => format_resolved(p.resolve(snapshot)?, b),
        None => resolve_binding(snapshot, b),
    }
}

fn format_resolved(v: &Value, b: &Binding) -> Option<ResolvedBinding> {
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

pub(crate) fn hex(hex: &str) -> Color32 {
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

pub(crate) fn palette_from_hexes(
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
