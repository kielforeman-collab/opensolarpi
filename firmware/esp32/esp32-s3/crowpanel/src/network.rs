//! Network screen + keyboard overlay, shared by the 800x480 and
//! 480x320 layouts (geometry differs, logic does not).
//!
//! Three tabs — WIFI | MQTT | UPDATE — over the shared model editors
//! (`WifiPanelSettings` / `MqttPanelSettings` / `OtaPanelSettings`).
//! This module owns: the tab/field/button rectangles for both panel
//! sizes, rendering, keyboard layout + hit testing, and the pure
//! editor-routing state transitions ([`apply_net_action`]). The ESP
//! main loop turns the returned [`NetOutcome`] flags into NVS saves,
//! shared-settings refreshes and OTA thread requests; nothing here
//! touches hardware, so all of it is host-tested.
//!
//! Wi-Fi is station-only (join the house LAN as a client); there is
//! no access-point mode anywhere in this UI. Credentials are entered
//! on the panel and persisted to NVS by the main loop — nothing is
//! hardcoded. Generator control is untouched (locked, elsewhere).

use open_solar_esp32_common::font::Font;
use open_solar_esp32_common::ota::FIRMWARE_VERSION;

use crate::fb::Fb;
use crate::font::AtlasFont;
use crate::screens::{wrap, Action, Rect, Ui};
use crate::theme::Palette;
use open_solar_esp32_model as m;

/// Which editor currently owns the keyboard overlay, if any. Only one
/// editor can be open at a time — [`apply_net_action`] cancels the
/// others when one begins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Editor {
    Wifi,
    Mqtt,
    Ota,
}

pub fn editing_editor(s: &m::SystemState) -> Option<Editor> {
    if s.wifi.editing {
        Some(Editor::Wifi)
    } else if s.mqtt.editing {
        Some(Editor::Mqtt)
    } else if s.ota.editing {
        Some(Editor::Ota)
    } else {
        None
    }
}

/// Drawer NETWORK row label: link state at a glance.
pub fn drawer_network_label(s: &m::SystemState) -> String {
    let word = if !s.wifi.enabled {
        "OFF"
    } else {
        match s.wifi.status {
            2 => "CONNECTED",
            1 => "CONNECTING",
            _ => "NOT STARTED",
        }
    };
    format!("NETWORK: {word}")
}

// ---------------------------------------------------------------------------
// Geometry (both panel sizes)
// ---------------------------------------------------------------------------

/// Rectangles + type sizes for the Network screen at one panel size.
/// The screens modules embed one of these in their `Layout`.
#[derive(Clone, Copy, Debug)]
pub struct NetGeom {
    pub title: (i32, i32),
    pub tabs: [Rect; 3],
    pub wifi_toggle: Rect,
    pub wifi_fields: [Rect; 2],
    /// SHOW/HIDE pill inside the Wi-Fi password row.
    pub wifi_show: Rect,
    pub wifi_status_y: i32,
    pub mqtt_toggle: Rect,
    pub mqtt_fields: [Rect; 6],
    /// SHOW/HIDE pill inside the MQTT password field.
    pub mqtt_show: Rect,
    pub mqtt_status_y: i32,
    pub ota_version_y: i32,
    pub ota_host: Rect,
    pub ota_check: Rect,
    pub ota_install: Rect,
    pub ota_status_y: i32,
    /// Keyboard overlay area (bottom of the panel, full width).
    pub kb_area: Rect,
    pub kb_header_h: i32,
    /// Scale for field values / edit buffer.
    pub value_scale: u8,
    /// Scale for keyboard key labels.
    pub key_scale: u8,
    /// Content column (x, w) for status lines.
    pub content_x: i32,
    pub content_w: i32,
}

impl NetGeom {
    pub fn for_800x480() -> Self {
        Self {
            // No bottom tab bar (Dec 12): fields/buttons stretch to
            // the 12 px bottom margin instead of stopping at y=424.
            title: (12, 64),
            tabs: [
                Rect::new(12, 100, 256, 50),
                Rect::new(272, 100, 256, 50),
                Rect::new(532, 100, 256, 50),
            ],
            wifi_toggle: Rect::new(12, 162, 776, 58),
            wifi_fields: [Rect::new(12, 232, 776, 72), Rect::new(12, 316, 776, 72)],
            wifi_show: Rect::new(692, 334, 84, 36),
            wifi_status_y: 400,
            mqtt_toggle: Rect::new(12, 162, 776, 50),
            mqtt_fields: [
                Rect::new(12, 224, 382, 60),
                Rect::new(406, 224, 382, 60),
                Rect::new(12, 296, 382, 60),
                Rect::new(406, 296, 382, 60),
                Rect::new(12, 368, 382, 60),
                Rect::new(406, 368, 382, 60),
            ],
            mqtt_show: Rect::new(692, 308, 84, 36),
            mqtt_status_y: 440,
            ota_version_y: 164,
            ota_host: Rect::new(12, 194, 776, 72),
            ota_check: Rect::new(12, 278, 382, 68),
            ota_install: Rect::new(406, 278, 382, 68),
            ota_status_y: 362,
            kb_area: Rect::new(0, 196, 800, 284),
            kb_header_h: 78,
            value_scale: 3,
            key_scale: 3,
            content_x: 12,
            content_w: 776,
        }
    }

    pub fn for_480x320() -> Self {
        Self {
            title: (8, 46),
            tabs: [
                Rect::new(168, 44, 96, 36),
                Rect::new(272, 44, 96, 36),
                Rect::new(376, 44, 96, 36),
            ],
            wifi_toggle: Rect::new(8, 88, 464, 38),
            wifi_fields: [Rect::new(8, 132, 464, 52), Rect::new(8, 190, 464, 52)],
            wifi_show: Rect::new(388, 198, 76, 36),
            wifi_status_y: 250,
            mqtt_toggle: Rect::new(8, 88, 464, 34),
            mqtt_fields: [
                Rect::new(8, 128, 228, 44),
                Rect::new(244, 128, 228, 44),
                Rect::new(8, 178, 228, 44),
                Rect::new(244, 178, 228, 44),
                Rect::new(8, 228, 228, 44),
                Rect::new(244, 228, 228, 44),
            ],
            mqtt_show: Rect::new(388, 184, 76, 32),
            mqtt_status_y: 278,
            ota_version_y: 88,
            ota_host: Rect::new(8, 110, 464, 52),
            ota_check: Rect::new(8, 170, 228, 46),
            ota_install: Rect::new(244, 170, 228, 46),
            ota_status_y: 224,
            kb_area: Rect::new(0, 112, 480, 208),
            kb_header_h: 58,
            value_scale: 2,
            key_scale: 2,
            content_x: 8,
            content_w: 464,
        }
    }
}

// ---------------------------------------------------------------------------
// Pure editor routing (host-tested; main loop does the side effects)
// ---------------------------------------------------------------------------

/// Side effects the main loop must perform after a network action.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NetOutcome {
    /// Visible state changed — redraw.
    pub changed: bool,
    pub save_wifi: bool,
    pub save_mqtt: bool,
    pub save_ota: bool,
    /// OTA host committed: reset the OTA handle's prior check result.
    pub ota_host_changed: bool,
    pub ota_check: bool,
    pub ota_install: bool,
}

/// Route one network action into the model editors. Non-network
/// actions are ignored (the main loop handles those itself).
pub fn apply_net_action(action: Action, s: &mut m::SystemState, ui: &mut Ui) -> NetOutcome {
    let mut out = NetOutcome::default();
    match action {
        Action::NetTab(tab) => {
            let tab = tab.min(2);
            if ui.net_tab != tab || editing_editor(s).is_some() {
                ui.net_tab = tab;
                s.wifi.cancel_edit();
                s.mqtt.cancel_edit();
                s.ota.cancel_edit();
                out.changed = true;
            }
        }
        Action::WifiToggle => {
            s.wifi.enabled = !s.wifi.enabled;
            if !s.wifi.enabled {
                s.wifi.cancel_edit();
            }
            out.changed = true;
            out.save_wifi = true;
        }
        Action::WifiField(field) => {
            s.mqtt.cancel_edit();
            s.ota.cancel_edit();
            s.wifi.begin_edit(field);
            out.changed = s.wifi.editing;
        }
        Action::MqttToggle => {
            s.mqtt.enabled = !s.mqtt.enabled;
            if !s.mqtt.enabled {
                s.mqtt.cancel_edit();
            }
            out.changed = true;
            out.save_mqtt = true;
        }
        Action::MqttField(field) => {
            s.wifi.cancel_edit();
            s.ota.cancel_edit();
            s.mqtt.begin_edit(field);
            out.changed = s.mqtt.editing;
        }
        Action::OtaHostField => {
            s.wifi.cancel_edit();
            s.mqtt.cancel_edit();
            s.ota.begin_edit();
            out.changed = s.ota.editing;
        }
        Action::OtaCheck => {
            s.ota.cancel_edit();
            out.changed = true;
            out.ota_check = true;
        }
        Action::OtaInstall => {
            out.changed = true;
            out.ota_install = true;
        }
        Action::Key(key) => match editing_editor(s) {
            Some(Editor::Wifi) => {
                s.wifi.key_press(key);
                out.changed = true;
            }
            Some(Editor::Mqtt) => {
                s.mqtt.key_press(key);
                out.changed = true;
            }
            Some(Editor::Ota) => {
                s.ota.key_press(key);
                out.changed = true;
            }
            None => {}
        },
        Action::KeyShift => {
            // Shift/symbols are mutually exclusive layers (slint rule).
            if s.wifi.editing {
                s.wifi.shift = !s.wifi.shift;
                if s.wifi.shift {
                    s.wifi.symbols = false;
                }
                out.changed = true;
            } else if s.mqtt.editing {
                s.mqtt.shift = !s.mqtt.shift;
                if s.mqtt.shift {
                    s.mqtt.symbols = false;
                }
                out.changed = true;
            }
        }
        Action::KeySymbols => {
            if s.wifi.editing {
                s.wifi.symbols = !s.wifi.symbols;
                if s.wifi.symbols {
                    s.wifi.shift = false;
                }
                out.changed = true;
            } else if s.mqtt.editing {
                s.mqtt.symbols = !s.mqtt.symbols;
                if s.mqtt.symbols {
                    s.mqtt.shift = false;
                }
                out.changed = true;
            }
        }
        Action::KeyDone => match editing_editor(s) {
            Some(Editor::Wifi) => {
                out.save_wifi = s.wifi.commit_edit();
                out.changed = true;
            }
            Some(Editor::Mqtt) => {
                out.save_mqtt = s.mqtt.commit_edit();
                out.changed = true;
            }
            Some(Editor::Ota) => {
                out.save_ota = s.ota.commit_edit();
                out.ota_host_changed = out.save_ota;
                out.changed = true;
            }
            None => {}
        },
        Action::KeyCancel => match editing_editor(s) {
            Some(Editor::Wifi) => {
                s.wifi.cancel_edit();
                out.changed = true;
            }
            Some(Editor::Mqtt) => {
                s.mqtt.cancel_edit();
                out.changed = true;
            }
            Some(Editor::Ota) => {
                s.ota.cancel_edit();
                out.changed = true;
            }
            None => {}
        },
        Action::KeyNext => match editing_editor(s) {
            // NEXT advances; past the last field it commits (model
            // rule), and a commit that closed the editor saves.
            Some(Editor::Wifi) => {
                s.wifi.next_field();
                out.save_wifi = !s.wifi.editing;
                out.changed = true;
            }
            Some(Editor::Mqtt) => {
                s.mqtt.next_field();
                out.save_mqtt = !s.mqtt.editing;
                out.changed = true;
            }
            Some(Editor::Ota) => {
                out.save_ota = s.ota.commit_edit();
                out.ota_host_changed = out.save_ota;
                out.changed = true;
            }
            None => {}
        },
        Action::ToggleShowPass => {
            // The open editor wins; otherwise the visible tab decides.
            match editing_editor(s) {
                Some(Editor::Wifi) => s.wifi.show_password = !s.wifi.show_password,
                Some(Editor::Mqtt) => s.mqtt.show_password = !s.mqtt.show_password,
                _ if ui.net_tab == 1 => s.mqtt.show_password = !s.mqtt.show_password,
                _ => s.wifi.show_password = !s.wifi.show_password,
            }
            out.changed = true;
        }
        _ => {}
    }
    out
}

// ---------------------------------------------------------------------------
// Keyboard layout (shared logic, per-size geometry)
// ---------------------------------------------------------------------------

/// Charset class of the field being edited — decides which layers
/// the keyboard offers. Restricted fields never see shift/symbols
/// keys whose characters the editor would reject anyway.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Charset {
    /// Printable ASCII + space (Wi-Fi SSID/password, MQTT user/pass).
    Full,
    /// Lowercase/digits/`.`/`-` (MQTT broker host, OTA daemon host).
    Host,
    /// Lowercase/digits/`-`/`_` (MQTT panel id, topic prefix).
    Segment,
    /// Digits only (MQTT port).
    Digits,
}

fn charset_of(s: &m::SystemState) -> Option<(Editor, Charset)> {
    match editing_editor(s)? {
        Editor::Wifi => Some((Editor::Wifi, Charset::Full)),
        Editor::Ota => Some((Editor::Ota, Charset::Host)),
        Editor::Mqtt => Some((
            Editor::Mqtt,
            match s.mqtt.field {
                0 => Charset::Host,
                1 => Charset::Digits,
                4 | 5 => Charset::Segment,
                _ => Charset::Full,
            },
        )),
    }
}

const DIGITS: [&str; 10] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"];
const ROW_Q_LO: [&str; 10] = ["q", "w", "e", "r", "t", "y", "u", "i", "o", "p"];
const ROW_Q_HI: [&str; 10] = ["Q", "W", "E", "R", "T", "Y", "U", "I", "O", "P"];
const ROW_A_LO: [&str; 9] = ["a", "s", "d", "f", "g", "h", "j", "k", "l"];
const ROW_A_HI: [&str; 9] = ["A", "S", "D", "F", "G", "H", "J", "K", "L"];
const ROW_Z_LO: [&str; 7] = ["z", "x", "c", "v", "b", "n", "m"];
const ROW_Z_HI: [&str; 7] = ["Z", "X", "C", "V", "B", "N", "M"];
const SYM_1: [&str; 10] = ["!", "@", "#", "$", "%", "^", "&", "*", "(", ")"];
const SYM_2: [&str; 10] = ["-", "_", "=", "+", "[", "]", "{", "}", ";", ":"];
const SYM_3: [&str; 9] = ["'", "\"", "<", ">", ",", ".", "?", "/", "\\"];
const SYM_4: [&str; 3] = ["`", "~", "|"];
const BACKSPACE: &str = "\u{232b}";

/// One tappable key: rectangle, action, label, pressed-layer state.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyCell {
    pub rect: Rect,
    pub action: Action,
    pub label: String,
    pub active: bool,
}

/// SHOW/HIDE pill in the keyboard header (password fields only).
pub fn kb_show_rect(g: &NetGeom) -> Rect {
    Rect::new(g.kb_area.x + g.kb_area.w - 92, g.kb_area.y + 1, 84, 20)
}

fn editing_password(s: &m::SystemState) -> bool {
    (s.wifi.editing && s.wifi.field == 1) || (s.mqtt.editing && s.mqtt.field == 3)
}

/// All keyboard cells for the current editor state. Empty when no
/// editor is open. Rows are weighted (control keys wider); the grid
/// fills the overlay below its header, keys capped in height so the
/// digits-only port pad does not stretch absurdly.
pub fn keyboard_cells(s: &m::SystemState, g: &NetGeom) -> Vec<KeyCell> {
    let Some((editor, charset)) = charset_of(s) else {
        return Vec::new();
    };
    let (shift, symbols) = match editor {
        Editor::Wifi => (s.wifi.shift, s.wifi.symbols),
        Editor::Mqtt => (s.mqtt.shift, s.mqtt.symbols),
        Editor::Ota => (false, false),
    };
    // (label, action, weight, active)
    type Cell = (String, Action, i32, bool);
    let ch = |k: &'static str| -> Cell { (k.to_string(), Action::Key(k), 2, false) };
    let back: Cell = ("<-".to_string(), Action::Key(BACKSPACE), 2, false);
    let mut rows: Vec<Vec<Cell>> = Vec::new();
    match charset {
        Charset::Digits => {
            let mut r: Vec<Cell> = DIGITS.iter().map(|k| ch(k)).collect();
            r.push(back.clone());
            rows.push(r);
        }
        Charset::Full if symbols => {
            rows.push(SYM_1.iter().map(|k| ch(k)).collect());
            rows.push(SYM_2.iter().map(|k| ch(k)).collect());
            let mut r: Vec<Cell> = SYM_3.iter().map(|k| ch(k)).collect();
            r.push(back.clone());
            rows.push(r);
            rows.push(SYM_4.iter().map(|k| ch(k)).collect());
        }
        _ => {
            rows.push(DIGITS.iter().map(|k| ch(k)).collect());
            let (q, a, z) = if shift && charset == Charset::Full {
                (&ROW_Q_HI, &ROW_A_HI, &ROW_Z_HI)
            } else {
                (&ROW_Q_LO, &ROW_A_LO, &ROW_Z_LO)
            };
            rows.push(q.iter().map(|k| ch(k)).collect());
            let mut r: Vec<Cell> = a.iter().map(|k| ch(k)).collect();
            r.push(back.clone());
            rows.push(r);
            let mut r: Vec<Cell> = z.iter().map(|k| ch(k)).collect();
            // Punctuation the restricted charsets need lives on the
            // letter layer, so host/segment fields never need symbols.
            match charset {
                Charset::Segment => {
                    r.push(ch("-"));
                    r.push(ch("_"));
                }
                _ => {
                    r.push(ch("."));
                    r.push(ch("-"));
                    if charset == Charset::Full {
                        r.push(ch("_"));
                    }
                }
            }
            rows.push(r);
        }
    }
    // Control row.
    let narrow = g.kb_area.w < 600;
    let mut control: Vec<Cell> = Vec::new();
    if charset == Charset::Full {
        control.push(("SHIFT".into(), Action::KeyShift, 3, shift));
        control.push((
            if symbols {
                "ABC".into()
            } else if narrow {
                "SYM".into()
            } else {
                "SYMBOLS".into()
            },
            Action::KeySymbols,
            3,
            symbols,
        ));
        control.push(("SPACE".into(), Action::Key(" "), 6, false));
    }
    control.push(("CANCEL".into(), Action::KeyCancel, 3, false));
    control.push(("NEXT".into(), Action::KeyNext, 3, false));
    control.push(("DONE".into(), Action::KeyDone, 3, false));
    rows.push(control);

    // Lay the rows out in the overlay below the header.
    let area = g.kb_area;
    let margin = if narrow { 6 } else { 8 };
    let gap = if narrow { 3 } else { 4 };
    let rows_top = area.y + g.kb_header_h;
    let rows_h = area.y + area.h - 6 - rows_top;
    let n = rows.len() as i32;
    let key_h = ((rows_h - gap * (n - 1)) / n).min(52);
    let total_h = key_h * n + gap * (n - 1);
    let mut y = area.y + area.h - 6 - total_h;
    let mut cells = Vec::new();
    for row in rows {
        let weight: i32 = row.iter().map(|c| c.2).sum();
        let avail = area.w - 2 * margin - gap * (row.len() as i32 - 1);
        let unit = avail / weight;
        let mut x = area.x + margin;
        let n_cells = row.len();
        for (i, (label, action, w, active)) in row.into_iter().enumerate() {
            // Last cell takes the remainder so rows end flush.
            let cw = if i + 1 == n_cells {
                area.x + area.w - margin - x
            } else {
                unit * w
            };
            let cw = if x + cw > area.x + area.w - margin {
                area.x + area.w - margin - x
            } else {
                cw
            };
            cells.push(KeyCell {
                rect: Rect::new(x, y, cw, key_h),
                action,
                label,
                active,
            });
            x += cw + gap;
        }
        y += key_h + gap;
    }
    cells
}

/// Keyboard hit test: header SHOW pill first, then keys. Returns
/// `Some` for any tap inside the overlay (taps between keys are
/// swallowed so they cannot fall through to the screen behind).
pub fn keyboard_hit(s: &m::SystemState, g: &NetGeom, x: i32, y: i32) -> Option<Action> {
    if editing_editor(s).is_none() || !g.kb_area.contains(x, y) {
        return None;
    }
    if editing_password(s) && kb_show_rect(g).contains(x, y) {
        return Some(Action::ToggleShowPass);
    }
    for cell in keyboard_cells(s, g) {
        if cell.rect.contains(x, y) {
            return Some(cell.action);
        }
    }
    Some(Action::Key("")) // swallowed: no editor accepts the empty key
}

/// Network-screen hit test (tabs + the visible tab's rows/buttons).
/// The keyboard overlay is checked by the caller first.
pub fn network_hit(s: &m::SystemState, ui: &Ui, g: &NetGeom, x: i32, y: i32) -> Option<Action> {
    for (i, r) in g.tabs.iter().enumerate() {
        if r.contains(x, y) {
            return Some(Action::NetTab(i as u8));
        }
    }
    match ui.net_tab {
        0 => {
            if g.wifi_toggle.contains(x, y) {
                return Some(Action::WifiToggle);
            }
            if !s.wifi.password.is_empty() && g.wifi_show.contains(x, y) {
                return Some(Action::ToggleShowPass);
            }
            for (i, r) in g.wifi_fields.iter().enumerate() {
                if r.contains(x, y) {
                    return Some(Action::WifiField(i as u8));
                }
            }
            None
        }
        1 => {
            if g.mqtt_toggle.contains(x, y) {
                return Some(Action::MqttToggle);
            }
            if !s.mqtt.password.is_empty() && g.mqtt_show.contains(x, y) {
                return Some(Action::ToggleShowPass);
            }
            for (i, r) in g.mqtt_fields.iter().enumerate() {
                if r.contains(x, y) {
                    return Some(Action::MqttField(i as u8));
                }
            }
            None
        }
        _ => {
            if g.ota_host.contains(x, y) {
                return Some(Action::OtaHostField);
            }
            if g.ota_check.contains(x, y) {
                return Some(Action::OtaCheck);
            }
            if g.ota_install.contains(x, y) {
                return Some(Action::OtaInstall);
            }
            None
        }
    }
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

/// The atlas subset has no ellipsis glyph; model status strings use
/// one. Render it as three dots instead of dropping it silently.
fn clean(s: &str) -> String {
    s.replace('\u{2026}', "...")
}

/// Truncate `s` to fit `max_w` px at `scale`, keeping the head
/// (values) — marked with ".." when cut.
fn fit_head(s: &str, max_w: i32, scale: u8) -> String {
    if AtlasFont.text_width(s, scale) as i32 <= max_w {
        return s.to_string();
    }
    let mut out = String::new();
    for c in s.chars() {
        let trial = format!("{out}{c}..");
        if AtlasFont.text_width(&trial, scale) as i32 > max_w {
            break;
        }
        out.push(c);
    }
    format!("{out}..")
}

/// Truncate keeping the tail (edit buffer: the cursor end matters).
fn fit_tail(s: &str, max_w: i32, scale: u8) -> String {
    if AtlasFont.text_width(s, scale) as i32 <= max_w {
        return s.to_string();
    }
    let mut start = s.len();
    for (i, _) in s.char_indices() {
        let trial = format!("..{}", &s[i..]);
        if AtlasFont.text_width(&trial, scale) as i32 <= max_w {
            start = i;
            break;
        }
    }
    format!("..{}", &s[start..])
}

fn pill(fb: &mut Fb, r: Rect, label: &str, pressed: bool, enabled: bool, pal: &Palette) {
    if pressed && enabled {
        fb.fill_rect(r.x, r.y, r.w, r.h, pal.accent);
        fb.text_center(r.cx(), r.y + (r.h - 14) / 2, label, 2, pal.bg);
    } else {
        let c = if enabled { pal.ink } else { pal.muted };
        fb.rect_thick(
            r.x,
            r.y,
            r.w,
            r.h,
            if enabled { pal.line } else { pal.muted },
            pal.outline_w,
        );
        fb.text_center(r.cx(), r.y + (r.h - 14) / 2, label, 2, c);
    }
}

fn toggle_row(fb: &mut Fb, r: Rect, label: &str, on: bool, g: &NetGeom, pal: &Palette) {
    fb.fill_rect(r.x, r.y, r.w, r.h, pal.panel);
    fb.rect_thick(r.x, r.y, r.w, r.h, pal.line, pal.outline_w);
    let scale = if g.content_w > 600 { 3 } else { 2 };
    fb.text(
        r.x + 12,
        r.y + (r.h - if scale == 3 { 21 } else { 14 }) / 2,
        label,
        scale,
        pal.ink,
    );
    let pill_w = if g.content_w > 600 { 110 } else { 84 };
    let pr = Rect::new(r.x + r.w - pill_w - 8, r.y + 6, pill_w, r.h - 12);
    pill(fb, pr, if on { "ON" } else { "OFF" }, on, true, pal);
}

/// One labelled field row. `dim` = locked (toggle off): muted text,
/// dashed outline in E-ink where muted is still black.
fn field_row(
    fb: &mut Fb,
    r: Rect,
    label: &str,
    value: &str,
    dim: bool,
    g: &NetGeom,
    pal: &Palette,
) {
    fb.fill_rect(r.x, r.y, r.w, r.h, pal.panel);
    if dim && pal.outline_w > 1 {
        fb.rect_dashed(r.x, r.y, r.w, r.h, pal.line, 6);
    } else {
        fb.rect_thick(r.x, r.y, r.w, r.h, pal.line, pal.outline_w);
    }
    let label_c = pal.muted;
    let value_c = if dim { pal.muted } else { pal.ink };
    fb.text(r.x + 10, r.y + 6, label, 2, label_c);
    let vy = r.y + (r.h / 2) + if g.value_scale == 3 { 2 } else { 0 };
    let shown = fit_head(value, r.w - 20, g.value_scale);
    fb.text(r.x + 10, vy, &shown, g.value_scale, value_c);
}

fn status_lines(fb: &mut Fb, g: &NetGeom, y: i32, text: &str, pal: &Palette) {
    for (i, line) in wrap(&clean(text), g.content_w, 2).iter().enumerate() {
        fb.text(g.content_x, y + i as i32 * 18, line, 2, pal.muted);
    }
}

pub fn render_network(fb: &mut Fb, s: &m::SystemState, ui: &Ui, g: &NetGeom, pal: &Palette) {
    fb.text(g.title.0, g.title.1, "NETWORK", 3, pal.ink);
    for (i, label) in ["WIFI", "MQTT", "UPDATE"].iter().enumerate() {
        pill(fb, g.tabs[i], label, ui.net_tab as usize == i, true, pal);
    }
    match ui.net_tab {
        0 => render_wifi(fb, s, g, pal),
        1 => render_mqtt(fb, s, g, pal),
        _ => render_update(fb, s, g, pal),
    }
}

/// Keyboard overlay, drawn by the screens modules AFTER the status
/// strip / drawer so it covers them while editing.
pub fn render_keyboard_overlay(fb: &mut Fb, s: &m::SystemState, g: &NetGeom, pal: &Palette) {
    if editing_editor(s).is_some() {
        render_keyboard(fb, s, g, pal);
    }
}

fn render_wifi(fb: &mut Fb, s: &m::SystemState, g: &NetGeom, pal: &Palette) {
    toggle_row(fb, g.wifi_toggle, "WI-FI", s.wifi.enabled, g, pal);
    let dim = !s.wifi.enabled;
    let ssid = if s.wifi.ssid.is_empty() {
        "Not set"
    } else {
        &s.wifi.ssid
    };
    field_row(
        fb,
        g.wifi_fields[0],
        m::WifiPanelSettings::FIELD_LABELS[0],
        ssid,
        dim,
        g,
        pal,
    );
    let pass = s.wifi.password_display();
    let pass = if pass.is_empty() {
        "(open network)".to_string()
    } else {
        pass
    };
    field_row(
        fb,
        g.wifi_fields[1],
        m::WifiPanelSettings::FIELD_LABELS[1],
        &pass,
        dim,
        g,
        pal,
    );
    if !s.wifi.password.is_empty() {
        pill(
            fb,
            g.wifi_show,
            if s.wifi.show_password { "HIDE" } else { "SHOW" },
            s.wifi.show_password,
            !dim,
            pal,
        );
    }
    let status = match (s.wifi.enabled, s.current_ip) {
        (true, Some(ip)) => format!(
            "{} - IP {}.{}.{}.{}",
            s.wifi.status_text(),
            ip[0],
            ip[1],
            ip[2],
            ip[3]
        ),
        _ => s.wifi.status_text(),
    };
    status_lines(fb, g, g.wifi_status_y, &status, pal);
    status_lines(
        fb,
        g,
        g.wifi_status_y + 22,
        "Station only: joins your LAN for MQTT and updates. No access point.",
        pal,
    );
}

fn render_mqtt(fb: &mut Fb, s: &m::SystemState, g: &NetGeom, pal: &Palette) {
    toggle_row(
        fb,
        g.mqtt_toggle,
        "PUBLISH TELEMETRY",
        s.mqtt.enabled,
        g,
        pal,
    );
    let dim = !s.mqtt.enabled;
    let pass = s.mqtt.password_display();
    let values: [String; 6] = [
        if s.mqtt.host.is_empty() {
            "Not set".into()
        } else {
            s.mqtt.host.clone()
        },
        s.mqtt.port.to_string(),
        if s.mqtt.username.is_empty() {
            "Not set".into()
        } else {
            s.mqtt.username.clone()
        },
        if pass.is_empty() {
            "Not set".into()
        } else {
            pass
        },
        s.mqtt.panel_id.clone(),
        s.mqtt.prefix.clone(),
    ];
    for i in 0..6 {
        field_row(
            fb,
            g.mqtt_fields[i],
            m::MqttPanelSettings::FIELD_LABELS[i],
            &values[i],
            dim,
            g,
            pal,
        );
    }
    if !s.mqtt.password.is_empty() {
        pill(
            fb,
            g.mqtt_show,
            if s.mqtt.show_password { "HIDE" } else { "SHOW" },
            s.mqtt.show_password,
            !dim,
            pal,
        );
    }
    status_lines(fb, g, g.mqtt_status_y, &s.mqtt.status_text(), pal);
}

fn render_update(fb: &mut Fb, s: &m::SystemState, g: &NetGeom, pal: &Palette) {
    let mut version = format!("FIRMWARE {FIRMWARE_VERSION}");
    if let Some(v) = s.ota.available_version {
        version.push_str(&format!(" - {v} AVAILABLE"));
    }
    fb.text(g.content_x, g.ota_version_y, &version, 2, pal.muted);
    let host = if s.ota.host.is_empty() {
        "Not set"
    } else {
        &s.ota.host
    };
    field_row(
        fb,
        g.ota_host,
        "DAEMON HOST (PI ADDRESS)",
        host,
        false,
        g,
        pal,
    );
    // CHECK runs whenever the OTA thread is idle; INSTALL only for a
    // verified newer version (model rule, mirrors slint).
    let busy = s.ota.status.is_busy();
    pill(fb, g.ota_check, "CHECK FOR UPDATE", false, !busy, pal);
    pill(
        fb,
        g.ota_install,
        "INSTALL",
        s.ota.status.can_install(),
        s.ota.status.can_install(),
        pal,
    );
    let running = open_solar_esp32_common::ota::running_version();
    status_lines(
        fb,
        g,
        g.ota_status_y,
        &s.ota.status.status_text(running, s.ota.available_version),
        pal,
    );
}

fn render_keyboard(fb: &mut Fb, s: &m::SystemState, g: &NetGeom, pal: &Palette) {
    let area = g.kb_area;
    fb.fill_rect(area.x, area.y, area.w, area.h, pal.panel);
    fb.hline(area.x, area.x + area.w - 1, area.y, pal.line);
    if pal.outline_w > 1 {
        fb.hline(area.x, area.x + area.w - 1, area.y + 1, pal.line);
        fb.hline(area.x, area.x + area.w - 1, area.y + 2, pal.line);
    }
    // Header: field label, edit buffer (masked for passwords unless
    // shown), validation error.
    let (label, buffer, error, show) = match editing_editor(s) {
        Some(Editor::Wifi) => {
            let f = s.wifi.field as usize;
            let buf = if f == 1 && !s.wifi.show_password {
                "*".repeat(s.wifi.edit[1].len().min(24))
            } else {
                s.wifi.edit[f].clone()
            };
            (
                m::WifiPanelSettings::FIELD_LABELS[f].to_string(),
                buf,
                s.wifi.error.clone(),
                s.wifi.show_password,
            )
        }
        Some(Editor::Mqtt) => {
            let f = s.mqtt.field as usize;
            let buf = if f == 3 && !s.mqtt.show_password {
                "*".repeat(s.mqtt.edit[3].len().min(24))
            } else {
                s.mqtt.edit[f].clone()
            };
            (
                m::MqttPanelSettings::FIELD_LABELS[f].to_string(),
                buf,
                s.mqtt.error.clone(),
                s.mqtt.show_password,
            )
        }
        Some(Editor::Ota) => (
            "DAEMON HOST (PI ADDRESS)".to_string(),
            s.ota.edit.clone(),
            s.ota.error.clone(),
            false,
        ),
        None => return,
    };
    let margin = if area.w < 600 { 6 } else { 8 };
    fb.text(area.x + margin, area.y + 5, &label, 2, pal.muted);
    if editing_password(s) {
        pill(
            fb,
            kb_show_rect(g),
            if show { "HIDE" } else { "SHOW" },
            show,
            true,
            pal,
        );
    }
    let box_y = area.y + 22;
    let box_h = g.kb_header_h - 40;
    let box_r = Rect::new(area.x + margin, box_y, area.w - 2 * margin, box_h);
    fb.fill_rect(box_r.x, box_r.y, box_r.w, box_r.h, pal.soft);
    fb.rect_thick(
        box_r.x,
        box_r.y,
        box_r.w,
        box_r.h,
        if error.is_empty() { pal.line } else { pal.warn },
        pal.outline_w,
    );
    let shown = fit_tail(&format!("{buffer}|"), box_r.w - 20, g.value_scale);
    let cap = if g.value_scale == 3 { 21 } else { 14 };
    fb.text(
        box_r.x + 10,
        box_r.y + (box_h - cap) / 2,
        &shown,
        g.value_scale,
        pal.ink,
    );
    if !error.is_empty() {
        // Error sits on the label line's right side when it fits,
        // else under the buffer box would collide with keys — the
        // header label is short, so wrap to one fitted line.
        let err = fit_head(&clean(&error), area.w - 2 * margin, 2);
        fb.text(
            area.x + margin,
            area.y + g.kb_header_h - 15,
            &err,
            2,
            pal.warn,
        );
    }
    for cell in keyboard_cells(s, g) {
        let r = cell.rect;
        let done = cell.action == Action::KeyDone;
        if done || cell.active {
            fb.fill_rect(r.x, r.y, r.w, r.h, pal.accent);
            let c = pal.bg;
            let cap = if g.key_scale == 3 { 21 } else { 14 };
            fb.text_center(r.cx(), r.y + (r.h - cap) / 2, &cell.label, g.key_scale, c);
        } else {
            fb.fill_rect(r.x, r.y, r.w, r.h, pal.soft);
            fb.rect_thick(r.x, r.y, r.w, r.h, pal.line, pal.outline_w);
            // Long control labels drop to scale 2 if they would not
            // fit the key at key_scale.
            let scale = if AtlasFont.text_width(&cell.label, g.key_scale) as i32 > r.w - 6 {
                2
            } else {
                g.key_scale
            };
            let cap = if scale == 3 { 21 } else { 14 };
            fb.text_center(r.cx(), r.y + (r.h - cap) / 2, &cell.label, scale, pal.ink);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> m::SystemState {
        let mut s = m::SystemState::empty();
        s.wifi.enabled = true;
        s.wifi.ssid = "HomeNet".into();
        s.wifi.password = "correct horse".into();
        s.wifi.sync_edit();
        s.wifi.status = 2;
        s.link_up = true;
        s.current_ip = Some([192, 168, 1, 142]);
        s.mqtt.enabled = true;
        s.mqtt.host = "192.168.1.10".into();
        s.mqtt.username = "panel".into();
        s.mqtt.password = "secret".into();
        s.mqtt.sync_edit();
        s.mqtt.status = 2;
        s.mqtt.daemon = 1;
        s.ota.host = "192.168.1.10".into();
        s.ota.edit = s.ota.host.clone();
        s.ota.status = m::ota::OtaState::Idle;
        s
    }

    #[test]
    fn drawer_label_reflects_link_state() {
        let mut s = state();
        assert_eq!(drawer_network_label(&s), "NETWORK: CONNECTED");
        s.wifi.status = 1;
        assert_eq!(drawer_network_label(&s), "NETWORK: CONNECTING");
        s.wifi.enabled = false;
        assert_eq!(drawer_network_label(&s), "NETWORK: OFF");
    }

    #[test]
    fn wifi_editor_routing_saves_on_done_not_cancel() {
        let mut s = state();
        let mut ui = Ui::default();
        let out = apply_net_action(Action::WifiField(0), &mut s, &mut ui);
        assert!(out.changed && s.wifi.editing);
        apply_net_action(Action::Key("X"), &mut s, &mut ui);
        assert_eq!(s.wifi.edit[0], "HomeNetX");
        let out = apply_net_action(Action::KeyCancel, &mut s, &mut ui);
        assert!(!out.save_wifi && !s.wifi.editing);
        assert_eq!(s.wifi.ssid, "HomeNet");
        // NEXT from SSID advances; NEXT from password commits + saves.
        apply_net_action(Action::WifiField(0), &mut s, &mut ui);
        let out = apply_net_action(Action::KeyNext, &mut s, &mut ui);
        assert!(!out.save_wifi && s.wifi.field == 1 && s.wifi.editing);
        let out = apply_net_action(Action::KeyNext, &mut s, &mut ui);
        assert!(out.save_wifi && !s.wifi.editing);
    }

    #[test]
    fn invalid_done_stays_editing_and_does_not_save() {
        let mut s = state();
        let mut ui = Ui::default();
        apply_net_action(Action::WifiField(1), &mut s, &mut ui);
        for _ in 0..20 {
            apply_net_action(Action::Key(BACKSPACE), &mut s, &mut ui);
        }
        apply_net_action(Action::Key("a"), &mut s, &mut ui);
        let out = apply_net_action(Action::KeyDone, &mut s, &mut ui);
        assert!(!out.save_wifi && s.wifi.editing && !s.wifi.error.is_empty());
    }

    #[test]
    fn toggles_save_immediately_and_lock_fields() {
        let mut s = state();
        let mut ui = Ui::default();
        let out = apply_net_action(Action::WifiToggle, &mut s, &mut ui);
        assert!(out.save_wifi && !s.wifi.enabled);
        let out = apply_net_action(Action::WifiField(0), &mut s, &mut ui);
        assert!(!out.changed && !s.wifi.editing);
        let out = apply_net_action(Action::MqttToggle, &mut s, &mut ui);
        assert!(out.save_mqtt && !s.mqtt.enabled);
        let out = apply_net_action(Action::MqttField(0), &mut s, &mut ui);
        assert!(!out.changed && !s.mqtt.editing);
    }

    #[test]
    fn mqtt_and_ota_routing_and_tab_cancel() {
        let mut s = state();
        let mut ui = Ui {
            net_tab: 1,
            ..Default::default()
        };
        apply_net_action(Action::MqttField(3), &mut s, &mut ui);
        apply_net_action(Action::KeyShift, &mut s, &mut ui);
        assert!(s.mqtt.shift);
        apply_net_action(Action::KeySymbols, &mut s, &mut ui);
        assert!(s.mqtt.symbols && !s.mqtt.shift);
        // Tab switch cancels the editor without saving.
        let out = apply_net_action(Action::NetTab(2), &mut s, &mut ui);
        assert!(out.changed && !s.mqtt.editing && ui.net_tab == 2);
        // OTA host: NEXT commits and flags the handle reset.
        apply_net_action(Action::OtaHostField, &mut s, &mut ui);
        assert!(s.ota.editing);
        let out = apply_net_action(Action::KeyNext, &mut s, &mut ui);
        assert!(out.save_ota && out.ota_host_changed && !s.ota.editing);
        let out = apply_net_action(Action::OtaCheck, &mut s, &mut ui);
        assert!(out.ota_check);
        let out = apply_net_action(Action::OtaInstall, &mut s, &mut ui);
        assert!(out.ota_install);
    }

    #[test]
    fn keyboard_offers_layers_only_where_charset_needs_them() {
        let g = NetGeom::for_800x480();
        let mut s = state();
        let mut ui = Ui::default();
        // Wi-Fi password: full layers + space.
        apply_net_action(Action::WifiField(1), &mut s, &mut ui);
        let cells = keyboard_cells(&s, &g);
        assert!(cells.iter().any(|c| c.action == Action::KeyShift));
        assert!(cells.iter().any(|c| c.action == Action::Key(" ")));
        assert!(cells.iter().any(|c| c.action == Action::Key(BACKSPACE)));
        // Symbols layer replaces letters.
        apply_net_action(Action::KeySymbols, &mut s, &mut ui);
        let cells = keyboard_cells(&s, &g);
        assert!(cells.iter().any(|c| c.action == Action::Key("@")));
        assert!(!cells.iter().any(|c| c.action == Action::Key("q")));
        // OTA host: lowercase/digits/.- only, no layers, no space.
        s.wifi.cancel_edit();
        apply_net_action(Action::OtaHostField, &mut s, &mut ui);
        let cells = keyboard_cells(&s, &g);
        assert!(!cells.iter().any(|c| c.action == Action::KeyShift));
        assert!(!cells.iter().any(|c| c.action == Action::Key(" ")));
        assert!(cells.iter().any(|c| c.action == Action::Key(".")));
        assert!(cells.iter().any(|c| c.action == Action::Key("-")));
        // MQTT port: digits + control only.
        s.ota.cancel_edit();
        apply_net_action(Action::MqttField(1), &mut s, &mut ui);
        let cells = keyboard_cells(&s, &g);
        assert!(cells.iter().all(|c| !matches!(c.action, Action::Key(k) if k.len() == 1 && !k.chars().next().unwrap().is_ascii_digit())));
    }

    #[test]
    fn keyboard_cells_stay_inside_overlay_both_sizes() {
        for g in [NetGeom::for_800x480(), NetGeom::for_480x320()] {
            let mut s = state();
            let mut ui = Ui::default();
            for field in [
                Action::WifiField(1),
                Action::MqttField(1),
                Action::OtaHostField,
            ] {
                s.wifi.cancel_edit();
                s.mqtt.cancel_edit();
                s.ota.cancel_edit();
                apply_net_action(field, &mut s, &mut ui);
                for cell in keyboard_cells(&s, &g) {
                    assert!(cell.rect.x >= g.kb_area.x && cell.rect.y >= g.kb_area.y);
                    assert!(cell.rect.x + cell.rect.w <= g.kb_area.x + g.kb_area.w);
                    assert!(cell.rect.y + cell.rect.h <= g.kb_area.y + g.kb_area.h);
                    assert!(
                        cell.rect.w >= 36 && cell.rect.h >= 24,
                        "key too small: {:?}",
                        cell.rect
                    );
                }
            }
        }
    }

    #[test]
    fn network_and_keyboard_hits() {
        let g = NetGeom::for_800x480();
        let mut s = state();
        let mut ui = Ui::default();
        assert_eq!(
            network_hit(&s, &ui, &g, g.tabs[1].cx(), g.tabs[1].cy()),
            Some(Action::NetTab(1))
        );
        assert_eq!(
            network_hit(&s, &ui, &g, g.wifi_toggle.cx(), g.wifi_toggle.cy()),
            Some(Action::WifiToggle)
        );
        assert_eq!(
            network_hit(&s, &ui, &g, g.wifi_show.cx(), g.wifi_show.cy()),
            Some(Action::ToggleShowPass)
        );
        ui.net_tab = 2;
        assert_eq!(
            network_hit(&s, &ui, &g, g.ota_check.cx(), g.ota_check.cy()),
            Some(Action::OtaCheck)
        );
        assert_eq!(
            network_hit(&s, &ui, &g, g.ota_install.cx(), g.ota_install.cy()),
            Some(Action::OtaInstall)
        );
        // Keyboard: DONE and backspace cells hit their actions; taps
        // between keys are swallowed, taps above the overlay miss.
        ui.net_tab = 0;
        apply_net_action(Action::WifiField(0), &mut s, &mut ui);
        let cells = keyboard_cells(&s, &g);
        let done = cells.iter().find(|c| c.action == Action::KeyDone).unwrap();
        assert_eq!(
            keyboard_hit(&s, &g, done.rect.cx(), done.rect.cy()),
            Some(Action::KeyDone)
        );
        let back = cells
            .iter()
            .find(|c| c.action == Action::Key(BACKSPACE))
            .unwrap();
        assert_eq!(
            keyboard_hit(&s, &g, back.rect.cx(), back.rect.cy()),
            Some(Action::Key(BACKSPACE))
        );
        assert_eq!(keyboard_hit(&s, &g, 400, 100), None);
    }
}
