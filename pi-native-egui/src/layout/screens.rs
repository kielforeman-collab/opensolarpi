//! Split from `layout.rs` (Phase 2.2) — moved verbatim;
//! visibility widened to pub(crate) where siblings need it.

#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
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
        include_str!("../../layouts/opensolarpi-power-flow.lcars.json"),
    ),
    (
        "opensolarpi-energy",
        include_str!("../../layouts/opensolarpi-energy.lcars.json"),
    ),
    (
        "opensolarpi-devices",
        include_str!("../../layouts/opensolarpi-devices.lcars.json"),
    ),
    (
        "opensolarpi-controls",
        include_str!("../../layouts/opensolarpi-controls.lcars.json"),
    ),
    (
        "opensolarpi-alerts",
        include_str!("../../layouts/opensolarpi-alerts.lcars.json"),
    ),
    (
        "opensolarpi-settings",
        include_str!("../../layouts/opensolarpi-settings.lcars.json"),
    ),
];

/// (file stem, embedded JSON) for the 14 settings subpages.
pub const SETTING_SUBPAGES: [(&str, &str); 14] = [
    (
        "opensolarpi-settings-site-and-polling",
        include_str!("../../layouts/opensolarpi-settings-site-and-polling.lcars.json"),
    ),
    (
        "opensolarpi-settings-devices",
        include_str!("../../layouts/opensolarpi-settings-devices.lcars.json"),
    ),
    (
        "opensolarpi-settings-write-safety",
        include_str!("../../layouts/opensolarpi-settings-write-safety.lcars.json"),
    ),
    (
        "opensolarpi-settings-generator-ags",
        include_str!("../../layouts/opensolarpi-settings-generator-ags.lcars.json"),
    ),
    (
        "opensolarpi-settings-battery-and-can-bms",
        include_str!("../../layouts/opensolarpi-settings-battery-and-can-bms.lcars.json"),
    ),
    (
        "opensolarpi-settings-load-shedding",
        include_str!("../../layouts/opensolarpi-settings-load-shedding.lcars.json"),
    ),
    (
        "opensolarpi-settings-alerts",
        include_str!("../../layouts/opensolarpi-settings-alerts.lcars.json"),
    ),
    (
        "opensolarpi-settings-homestead-and-hardware",
        include_str!("../../layouts/opensolarpi-settings-homestead-and-hardware.lcars.json"),
    ),
    (
        "opensolarpi-settings-mqtt",
        include_str!("../../layouts/opensolarpi-settings-mqtt.lcars.json"),
    ),
    (
        "opensolarpi-settings-plugins",
        include_str!("../../layouts/opensolarpi-settings-plugins.lcars.json"),
    ),
    (
        "opensolarpi-settings-ota-and-appliance",
        include_str!("../../layouts/opensolarpi-settings-ota-and-appliance.lcars.json"),
    ),
    (
        "opensolarpi-settings-profiles",
        include_str!("../../layouts/opensolarpi-settings-profiles.lcars.json"),
    ),
    (
        "opensolarpi-settings-appearance",
        include_str!("../../layouts/opensolarpi-settings-appearance.lcars.json"),
    ),
    (
        "opensolarpi-settings-security-and-2fa",
        include_str!("../../layouts/opensolarpi-settings-security-and-2fa.lcars.json"),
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
