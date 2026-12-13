//! Network screen + keyboard overlay for the AGC variant, shared by
//! both UIs (wireframe green-on-black and clean-room Crow) at both
//! panel sizes (1280x800, 800x480).
//!
//! Three tabs — ETHERNET | MQTT | UPDATE. The P4 has no Wi-Fi radio,
//! so this panel is Ethernet-only (Kiel: hardwired only; the S3
//! CrowPanel is the Wi-Fi variant). Ethernet settings are read at
//! boot (`common::eth::EthNetwork::bring_up`, same as slint), so
//! DHCP/static edits save to NVS and apply on reboot — the screen
//! says so. MQTT and OTA settings apply live (the client threads
//! re-read them), exactly as on CrowPanel.
//!
//! This module owns: the pure editor-routing transitions
//! ([`apply_net_action`]), keyboard layout + hit testing, tab/field
//! geometry for both UIs and sizes, and rendering in both skins
//! (one layout/content path, two palettes/fonts via [`Canvas`]).
//! The ESP main loop turns [`NetOutcome`] flags into NVS saves,
//! shared-settings refreshes and OTA thread requests; nothing here
//! touches hardware, so all of it is host-tested. Credentials are
//! entered on the panel and persisted to NVS by the main loop —
//! nothing is hardcoded. Generator control is untouched (locked,
//! elsewhere).

use open_solar_esp32_common::fb::Fb;
use open_solar_esp32_common::font::{BitmapFont, Font};
use open_solar_esp32_common::netsettings::parse_ipv4;
use open_solar_esp32_common::ota::FIRMWARE_VERSION;
use open_solar_esp32_model as m;

use crate::crow_screens::{CrowFb, Rect};
use crate::crow_theme::Palette;
use crate::screens::{DIM, GREEN};

// ---------------------------------------------------------------------------
// UI state + actions
// ---------------------------------------------------------------------------

/// Network-screen UI state owned by the main loop (not the model).
/// Lives inside the Crow `Ui` so one copy serves both UIs — the tab
/// and any open editor survive switching between them (the main loop
/// cancels editors on a UI switch, so nothing strands).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetUi {
    /// 0 ETHERNET, 1 MQTT, 2 UPDATE.
    pub tab: u8,
    /// The static-IP keypad editor is open (field = `state.keypad_field`).
    pub eth_editing: bool,
    /// Validation message for the Ethernet editor; empty = none.
    pub eth_error: &'static str,
}

impl Default for NetUi {
    fn default() -> Self {
        Self {
            tab: 0,
            eth_editing: false,
            eth_error: "",
        }
    }
}

/// One network-screen tap. Both UIs wrap this in their own `Action`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetAction {
    Tab(u8),
    DhcpToggle,
    EthField(u8),
    MqttToggle,
    MqttField(u8),
    OtaHostField,
    OtaCheck,
    OtaInstall,
    Key(&'static str),
    KeyShift,
    KeySymbols,
    KeyDone,
    KeyCancel,
    KeyNext,
    ToggleShowPass,
}

/// Which editor currently owns the keyboard overlay, if any. Only one
/// editor can be open at a time — [`apply_net_action`] cancels the
/// others when one begins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Editor {
    Eth,
    Mqtt,
    Ota,
}

pub fn editing_editor(s: &m::SystemState, ui: &NetUi) -> Option<Editor> {
    if ui.eth_editing {
        Some(Editor::Eth)
    } else if s.mqtt.editing {
        Some(Editor::Mqtt)
    } else if s.ota.editing {
        Some(Editor::Ota)
    } else {
        None
    }
}

/// Cancel whichever editor is open (leaving the screen / UI switch).
pub fn cancel_editors(s: &mut m::SystemState, ui: &mut NetUi) {
    cancel_eth(s, ui);
    s.mqtt.cancel_edit();
    s.ota.cancel_edit();
}

fn cancel_eth(s: &mut m::SystemState, ui: &mut NetUi) {
    if ui.eth_editing {
        sync_net_edit(s);
        ui.eth_editing = false;
        ui.eth_error = "";
    }
}

/// Edit buffers mirror the saved static values.
fn sync_net_edit(s: &mut m::SystemState) {
    s.net_edit = [
        m::fmt_ip(s.net.ip),
        m::fmt_ip(s.net.mask),
        m::fmt_ip(s.net.gateway),
        m::fmt_ip(s.net.dns),
    ];
}

/// Drawer NETWORK row label: link state at a glance.
pub fn drawer_network_label(s: &m::SystemState) -> String {
    match (s.link_up, s.current_ip) {
        (true, Some(ip)) => format!("NETWORK: {}", m::fmt_ip(ip)),
        (true, None) => "NETWORK: LINK UP".to_string(),
        _ => "NETWORK: NO LINK".to_string(),
    }
}

pub const ETH_FIELD_LABELS: [&str; 4] = ["STATIC IP", "MASK", "GATEWAY", "DNS"];

// ---------------------------------------------------------------------------
// Pure editor routing (host-tested; main loop does the side effects)
// ---------------------------------------------------------------------------

/// Side effects the main loop must perform after a network action.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NetOutcome {
    /// Visible state changed — redraw.
    pub changed: bool,
    pub save_eth: bool,
    pub save_mqtt: bool,
    pub save_ota: bool,
    /// OTA host committed: reset the OTA handle's prior check result.
    pub ota_host_changed: bool,
    pub ota_check: bool,
    pub ota_install: bool,
}

/// Validate the four static buffers as a whole. On success returns
/// the parsed values; on failure the offending field + message.
/// Mask must be a contiguous prefix (255.255.255.0, not
/// 255.0.255.0) and neither IP nor mask may be 0.0.0.0 — both would
/// leave the panel unreachable after the reboot that applies them.
fn validate_eth(edit: &[String; 4]) -> Result<[[u8; 4]; 4], (u8, &'static str)> {
    let mut out = [[0u8; 4]; 4];
    for (i, text) in edit.iter().enumerate() {
        match parse_ipv4(text) {
            Some(ip) => out[i] = ip,
            None => return Err((i as u8, "Must be four numbers 0-255, like 192.168.1.50.")),
        }
    }
    if out[0] == [0, 0, 0, 0] {
        return Err((0, "Static IP cannot be 0.0.0.0."));
    }
    let mask = u32::from_be_bytes(out[1]);
    // Contiguous ones then zeros: ~mask must be 2^k - 1 (mask 0
    // would pass that test via wraparound, so reject it first).
    let inv = !mask;
    if mask == 0 || inv & inv.wrapping_add(1) != 0 {
        return Err((1, "Mask must be like 255.255.255.0."));
    }
    Ok(out)
}

/// DONE for the Ethernet editor: validate everything, commit, close.
/// Invalid input stays in the editor on the offending field.
fn commit_eth(s: &mut m::SystemState, ui: &mut NetUi) -> bool {
    match validate_eth(&s.net_edit) {
        Ok([ip, mask, gateway, dns]) => {
            s.net.ip = ip;
            s.net.mask = mask;
            s.net.gateway = gateway;
            s.net.dns = dns;
            sync_net_edit(s);
            ui.eth_editing = false;
            ui.eth_error = "";
            true
        }
        Err((field, msg)) => {
            s.keypad_field = field;
            ui.eth_error = msg;
            false
        }
    }
}

/// Route one network action into the model editors.
pub fn apply_net_action(action: NetAction, s: &mut m::SystemState, ui: &mut NetUi) -> NetOutcome {
    let mut out = NetOutcome::default();
    match action {
        NetAction::Tab(tab) => {
            let tab = tab.min(2);
            if ui.tab != tab || editing_editor(s, ui).is_some() {
                ui.tab = tab;
                cancel_editors(s, ui);
                out.changed = true;
            }
        }
        NetAction::DhcpToggle => {
            s.net.dhcp = !s.net.dhcp;
            cancel_eth(s, ui);
            out.changed = true;
            out.save_eth = true;
        }
        NetAction::EthField(field) => {
            // Static fields are locked while DHCP is on.
            if !s.net.dhcp {
                s.mqtt.cancel_edit();
                s.ota.cancel_edit();
                sync_net_edit(s);
                s.keypad_field = field.min(3);
                ui.eth_editing = true;
                ui.eth_error = "";
                out.changed = true;
            }
        }
        NetAction::MqttToggle => {
            s.mqtt.enabled = !s.mqtt.enabled;
            if !s.mqtt.enabled {
                s.mqtt.cancel_edit();
            }
            out.changed = true;
            out.save_mqtt = true;
        }
        NetAction::MqttField(field) => {
            cancel_eth(s, ui);
            s.ota.cancel_edit();
            s.mqtt.begin_edit(field);
            out.changed = s.mqtt.editing;
        }
        NetAction::OtaHostField => {
            cancel_eth(s, ui);
            s.mqtt.cancel_edit();
            s.ota.begin_edit();
            out.changed = s.ota.editing;
        }
        NetAction::OtaCheck => {
            s.ota.cancel_edit();
            out.changed = true;
            out.ota_check = true;
        }
        NetAction::OtaInstall => {
            out.changed = true;
            out.ota_install = true;
        }
        NetAction::Key(key) => match editing_editor(s, ui) {
            Some(Editor::Eth) => {
                let field = (s.keypad_field as usize).min(3);
                if key == BACKSPACE {
                    s.net_edit[field].pop();
                } else if key.len() == 1
                    && (key.as_bytes()[0].is_ascii_digit() || key == ".")
                    && s.net_edit[field].len() < 15
                {
                    s.net_edit[field].push_str(key);
                    ui.eth_error = "";
                }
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
        NetAction::KeyShift => {
            // Shift/symbols are mutually exclusive layers (slint rule).
            if s.mqtt.editing {
                s.mqtt.shift = !s.mqtt.shift;
                if s.mqtt.shift {
                    s.mqtt.symbols = false;
                }
                out.changed = true;
            }
        }
        NetAction::KeySymbols => {
            if s.mqtt.editing {
                s.mqtt.symbols = !s.mqtt.symbols;
                if s.mqtt.symbols {
                    s.mqtt.shift = false;
                }
                out.changed = true;
            }
        }
        NetAction::KeyDone => match editing_editor(s, ui) {
            Some(Editor::Eth) => {
                out.save_eth = commit_eth(s, ui);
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
        NetAction::KeyCancel => {
            if editing_editor(s, ui).is_some() {
                cancel_editors(s, ui);
                out.changed = true;
            }
        }
        NetAction::KeyNext => match editing_editor(s, ui) {
            // NEXT advances; past the last field it commits, and a
            // commit that closed the editor saves.
            Some(Editor::Eth) => {
                if s.keypad_field >= 3 {
                    out.save_eth = commit_eth(s, ui);
                } else {
                    s.keypad_field += 1;
                    ui.eth_error = "";
                }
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
        NetAction::ToggleShowPass => {
            // Only the MQTT password exists on this panel.
            s.mqtt.show_password = !s.mqtt.show_password;
            out.changed = true;
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Geometry (both UIs, both panel sizes)
// ---------------------------------------------------------------------------

/// Rectangles + type scales for the Network screen in one skin/size.
/// Coordinates are in the skin's own space: Crow logical (800x480)
/// or physical (1280x800 hi-res), wireframe physical.
#[derive(Clone, Copy, Debug)]
pub struct NetGeom {
    pub title: Option<(i32, i32)>,
    pub tabs: [Rect; 3],
    pub eth_toggle: Rect,
    pub eth_fields: [Rect; 4],
    pub eth_status_y: i32,
    pub mqtt_toggle: Rect,
    pub mqtt_fields: [Rect; 6],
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
    pub label_scale: u8,
    pub value_scale: u8,
    pub key_scale: u8,
    pub status_scale: u8,
    pub title_scale: u8,
    /// Content column (x, w) for status lines.
    pub content_x: i32,
    pub content_w: i32,
    /// Status line pitch.
    pub status_pitch: i32,
    /// Key height cap (digits pads must not stretch absurdly).
    pub key_h_cap: i32,
}

struct GeomParams {
    x: i32,
    w: i32,
    title: Option<(i32, i32)>,
    tabs_y: i32,
    tab_h: i32,
    gap: i32,
    toggle_h: i32,
    field_h: i32,
    ota_version_h: i32,
    kb_y: i32,
    kb_h: i32,
    kb_header_h: i32,
    label_scale: u8,
    value_scale: u8,
    key_scale: u8,
    status_scale: u8,
    title_scale: u8,
    status_pitch: i32,
    key_h_cap: i32,
}

fn build_geom(p: GeomParams) -> NetGeom {
    let half_w = (p.w - p.gap) / 2;
    let col = |i: i32| p.x + i * (half_w + p.gap);
    let tab_w = (p.w - 2 * p.gap) / 3;
    let tabs = [
        Rect::new(p.x, p.tabs_y, tab_w, p.tab_h),
        Rect::new(p.x + tab_w + p.gap, p.tabs_y, tab_w, p.tab_h),
        Rect::new(
            p.x + 2 * (tab_w + p.gap),
            p.tabs_y,
            p.w - 2 * (tab_w + p.gap),
            p.tab_h,
        ),
    ];
    let toggle_y = p.tabs_y + p.tab_h + p.gap;
    let fields_y = toggle_y + p.toggle_h + p.gap;
    let row = |r: i32| fields_y + r * (p.field_h + p.gap);
    let eth_fields = [
        Rect::new(col(0), row(0), half_w, p.field_h),
        Rect::new(col(1), row(0), half_w, p.field_h),
        Rect::new(col(0), row(1), half_w, p.field_h),
        Rect::new(col(1), row(1), half_w, p.field_h),
    ];
    let mqtt_fields = [
        Rect::new(col(0), row(0), half_w, p.field_h),
        Rect::new(col(1), row(0), half_w, p.field_h),
        Rect::new(col(0), row(1), half_w, p.field_h),
        Rect::new(col(1), row(1), half_w, p.field_h),
        Rect::new(col(0), row(2), half_w, p.field_h),
        Rect::new(col(1), row(2), half_w, p.field_h),
    ];
    // SHOW/HIDE pill inside the MQTT password field (index 3).
    let pw = mqtt_fields[3];
    let pill_w = if p.w > 900 { 120 } else { 84 };
    let pill_h = (p.field_h - 16).min(40);
    let mqtt_show = Rect::new(
        pw.x + pw.w - pill_w - 8,
        pw.y + (pw.h - pill_h) / 2,
        pill_w,
        pill_h,
    );
    let ota_version_y = toggle_y;
    let ota_host = Rect::new(p.x, toggle_y + p.ota_version_h, p.w, p.field_h + 4);
    let ota_btn_y = ota_host.y + ota_host.h + p.gap;
    NetGeom {
        title: p.title,
        tabs,
        eth_toggle: Rect::new(p.x, toggle_y, p.w, p.toggle_h),
        eth_fields,
        eth_status_y: row(1) + p.field_h + p.gap + 2,
        mqtt_toggle: Rect::new(p.x, toggle_y, p.w, p.toggle_h),
        mqtt_fields,
        mqtt_show,
        mqtt_status_y: row(2) + p.field_h + p.gap + 2,
        ota_version_y,
        ota_host,
        ota_check: Rect::new(col(0), ota_btn_y, half_w, p.field_h),
        ota_install: Rect::new(col(1), ota_btn_y, half_w, p.field_h),
        ota_status_y: ota_btn_y + p.field_h + p.gap + 2,
        kb_area: Rect::new(0, p.kb_y, p.x * 2 + p.w, p.kb_h),
        kb_header_h: p.kb_header_h,
        label_scale: p.label_scale,
        value_scale: p.value_scale,
        key_scale: p.key_scale,
        status_scale: p.status_scale,
        title_scale: p.title_scale,
        content_x: p.x,
        content_w: p.w,
        status_pitch: p.status_pitch,
        key_h_cap: p.key_h_cap,
    }
}

impl NetGeom {
    /// Crow UI, 800x480 logical (strip 56, no bottom tab bar —
    /// fields stretch into the reclaimed height).
    pub fn crow_800x480() -> Self {
        build_geom(GeomParams {
            x: 12,
            w: 776,
            title: Some((12, 64)),
            tabs_y: 100,
            tab_h: 48,
            gap: 10,
            toggle_h: 52,
            field_h: 64,
            ota_version_h: 30,
            kb_y: 194,
            kb_h: 286,
            kb_header_h: 76,
            label_scale: 2,
            value_scale: 3,
            key_scale: 3,
            status_scale: 2,
            title_scale: 3,
            status_pitch: 20,
            key_h_cap: 52,
        })
    }

    /// Crow UI, native 1280x800 (strip 72, no bottom tab bar).
    pub fn crow_1280x800() -> Self {
        build_geom(GeomParams {
            x: 16,
            w: 1248,
            title: Some((16, 88)),
            tabs_y: 136,
            tab_h: 56,
            gap: 12,
            toggle_h: 56,
            field_h: 76,
            ota_version_h: 36,
            kb_y: 268,
            kb_h: 532,
            kb_header_h: 96,
            label_scale: 3,
            value_scale: 4,
            key_scale: 4,
            status_scale: 3,
            title_scale: 4,
            status_pitch: 28,
            key_h_cap: 68,
        })
    }

    /// Wireframe UI, 800x480 (title bar 56 + BACK sub-header).
    /// Body text is scale 3 everywhere in this UI, labels included.
    pub fn wire_800x480() -> Self {
        build_geom(GeomParams {
            x: 12,
            w: 776,
            title: None,
            tabs_y: 120,
            tab_h: 38,
            gap: 6,
            toggle_h: 38,
            field_h: 56,
            ota_version_h: 30,
            kb_y: 160,
            kb_h: 320,
            kb_header_h: 82,
            label_scale: 3,
            value_scale: 3,
            key_scale: 3,
            status_scale: 3,
            title_scale: 3,
            status_pitch: 26,
            key_h_cap: 54,
        })
    }

    /// Wireframe UI, 1280x800 (title bar 64 + BACK sub-header).
    pub fn wire_1280x800() -> Self {
        build_geom(GeomParams {
            x: 16,
            w: 1248,
            title: None,
            tabs_y: 164,
            tab_h: 48,
            gap: 12,
            toggle_h: 52,
            field_h: 64,
            ota_version_h: 36,
            kb_y: 220,
            kb_h: 580,
            kb_header_h: 96,
            label_scale: 3,
            value_scale: 3,
            key_scale: 3,
            status_scale: 3,
            title_scale: 3,
            status_pitch: 28,
            key_h_cap: 68,
        })
    }
}

// ---------------------------------------------------------------------------
// Keyboard layout (shared logic, per-skin/size geometry)
// ---------------------------------------------------------------------------

/// Charset class of the field being edited — decides which layers
/// the keyboard offers. Restricted fields never see shift/symbols
/// keys whose characters the editor would reject anyway.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Charset {
    /// Printable ASCII + space (MQTT username/password).
    Full,
    /// Lowercase/digits/`.`/`-` (MQTT broker host, OTA daemon host).
    Host,
    /// Lowercase/digits/`-`/`_` (MQTT panel id, topic prefix).
    Segment,
    /// Digits only (MQTT port).
    Digits,
    /// Digits + `.` (static IP fields).
    Ip,
}

fn charset_of(s: &m::SystemState, ui: &NetUi) -> Option<Charset> {
    match editing_editor(s, ui)? {
        Editor::Eth => Some(Charset::Ip),
        Editor::Ota => Some(Charset::Host),
        Editor::Mqtt => Some(match s.mqtt.field {
            0 => Charset::Host,
            1 => Charset::Digits,
            4 | 5 => Charset::Segment,
            _ => Charset::Full,
        }),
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
pub const BACKSPACE: &str = "\u{232b}";

/// One tappable key: rectangle, action, label, pressed-layer state.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyCell {
    pub rect: Rect,
    pub action: NetAction,
    pub label: String,
    pub active: bool,
}

/// SHOW/HIDE pill in the keyboard header (MQTT password only).
pub fn kb_show_rect(g: &NetGeom) -> Rect {
    Rect::new(g.kb_area.x + g.kb_area.w - 100, g.kb_area.y + 2, 92, 28)
}

fn editing_password(s: &m::SystemState, ui: &NetUi) -> bool {
    editing_editor(s, ui) == Some(Editor::Mqtt) && s.mqtt.field == 3
}

/// All keyboard cells for the current editor state. Empty when no
/// editor is open. Rows are weighted (control keys wider); the grid
/// fills the overlay below its header, keys capped in height so the
/// numeric pads do not stretch absurdly.
pub fn keyboard_cells(s: &m::SystemState, ui: &NetUi, g: &NetGeom) -> Vec<KeyCell> {
    let Some(charset) = charset_of(s, ui) else {
        return Vec::new();
    };
    let (shift, symbols) = if s.mqtt.editing {
        (s.mqtt.shift, s.mqtt.symbols)
    } else {
        (false, false)
    };
    // (label, action, weight, active)
    type Cell = (String, NetAction, i32, bool);
    let ch = |k: &'static str| -> Cell { (k.to_string(), NetAction::Key(k), 2, false) };
    let back: Cell = ("<-".to_string(), NetAction::Key(BACKSPACE), 2, false);
    let mut rows: Vec<Vec<Cell>> = Vec::new();
    match charset {
        Charset::Digits => {
            let mut r: Vec<Cell> = DIGITS.iter().map(|k| ch(k)).collect();
            r.push(back.clone());
            rows.push(r);
        }
        Charset::Ip => {
            rows.push(DIGITS.iter().map(|k| ch(k)).collect());
            rows.push(vec![
                (".".to_string(), NetAction::Key("."), 6, false),
                ("<-".to_string(), NetAction::Key(BACKSPACE), 6, false),
            ]);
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
    let mut control: Vec<Cell> = Vec::new();
    if charset == Charset::Full {
        control.push(("SHIFT".into(), NetAction::KeyShift, 3, shift));
        control.push((
            // SYM on the narrow panels: SYMBOLS at wireframe scale 3
            // would not fit its key (and scale 2 is banned there).
            if symbols {
                "ABC".into()
            } else if g.kb_area.w < 900 {
                "SYM".into()
            } else {
                "SYMBOLS".into()
            },
            NetAction::KeySymbols,
            3,
            symbols,
        ));
        control.push(("SPACE".into(), NetAction::Key(" "), 6, false));
    }
    control.push(("CANCEL".into(), NetAction::KeyCancel, 4, false));
    control.push(("NEXT".into(), NetAction::KeyNext, 4, false));
    control.push(("DONE".into(), NetAction::KeyDone, 4, false));
    rows.push(control);

    // Lay the rows out in the overlay below the header.
    let area = g.kb_area;
    let margin = if area.w < 900 { 8 } else { 12 };
    let gap = if area.w < 900 { 4 } else { 6 };
    let rows_top = area.y + g.kb_header_h;
    let rows_h = area.y + area.h - 8 - rows_top;
    let n = rows.len() as i32;
    let key_h = ((rows_h - gap * (n - 1)) / n).min(g.key_h_cap);
    let total_h = key_h * n + gap * (n - 1);
    let mut y = area.y + area.h - 8 - total_h;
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
pub fn keyboard_hit(
    s: &m::SystemState,
    ui: &NetUi,
    g: &NetGeom,
    x: i32,
    y: i32,
) -> Option<NetAction> {
    if editing_editor(s, ui).is_none() || !g.kb_area.contains(x, y) {
        return None;
    }
    if editing_password(s, ui) && kb_show_rect(g).contains(x, y) {
        return Some(NetAction::ToggleShowPass);
    }
    for cell in keyboard_cells(s, ui, g) {
        if cell.rect.contains(x, y) {
            return Some(cell.action);
        }
    }
    Some(NetAction::Key("")) // swallowed: no editor accepts the empty key
}

/// Network-screen hit test (tabs + the visible tab's rows/buttons).
/// The keyboard overlay is checked by the caller first.
pub fn network_hit(
    s: &m::SystemState,
    ui: &NetUi,
    g: &NetGeom,
    x: i32,
    y: i32,
) -> Option<NetAction> {
    for (i, r) in g.tabs.iter().enumerate() {
        if r.contains(x, y) {
            return Some(NetAction::Tab(i as u8));
        }
    }
    match ui.tab {
        0 => {
            if g.eth_toggle.contains(x, y) {
                return Some(NetAction::DhcpToggle);
            }
            for (i, r) in g.eth_fields.iter().enumerate() {
                if r.contains(x, y) {
                    return Some(NetAction::EthField(i as u8));
                }
            }
            None
        }
        1 => {
            if g.mqtt_toggle.contains(x, y) {
                return Some(NetAction::MqttToggle);
            }
            if !s.mqtt.password.is_empty() && g.mqtt_show.contains(x, y) {
                return Some(NetAction::ToggleShowPass);
            }
            for (i, r) in g.mqtt_fields.iter().enumerate() {
                if r.contains(x, y) {
                    return Some(NetAction::MqttField(i as u8));
                }
            }
            None
        }
        _ => {
            if g.ota_host.contains(x, y) {
                return Some(NetAction::OtaHostField);
            }
            if g.ota_check.contains(x, y) {
                return Some(NetAction::OtaCheck);
            }
            if g.ota_install.contains(x, y) {
                return Some(NetAction::OtaInstall);
            }
            None
        }
    }
}

// ---------------------------------------------------------------------------
// Rendering (one content path, two skins)
// ---------------------------------------------------------------------------

/// Semantic colour roles; each skin resolves them to RGB565.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Col {
    Ink,
    Muted,
    Accent,
    OnAccent,
    Panel,
    Soft,
    Line,
    Warn,
}

/// Drawing surface for one skin. Coordinates/scales are the skin's.
trait Canvas {
    fn fill(&mut self, r: Rect, c: Col);
    fn outline(&mut self, r: Rect, c: Col, dashed: bool);
    fn hline(&mut self, x0: i32, x1: i32, y: i32, c: Col);
    fn text(&mut self, x: i32, y: i32, s: &str, scale: u8, c: Col);
    fn text_center(&mut self, cx: i32, y: i32, s: &str, scale: u8, c: Col);
    fn measure(&self, s: &str, scale: u8) -> i32;
    /// Whether dashed outlines are needed to show "locked" (E-ink,
    /// where muted is still black).
    fn dashed_locked(&self) -> bool;
    /// Wireframe skin shouts its status lines (all-caps UI); field
    /// values and edit buffers always keep their real case.
    fn shout_status(&self) -> bool {
        false
    }
}

struct CrowCanvas<'a, 'b> {
    fb: &'b mut CrowFb<'a>,
    pal: &'b Palette,
}

impl CrowCanvas<'_, '_> {
    fn col(&self, c: Col) -> u16 {
        match c {
            Col::Ink => self.pal.ink,
            Col::Muted => self.pal.muted,
            Col::Accent => self.pal.accent,
            Col::OnAccent => self.pal.bg,
            Col::Panel => self.pal.panel,
            Col::Soft => self.pal.soft,
            Col::Line => self.pal.line,
            Col::Warn => self.pal.warn,
        }
    }
}

impl Canvas for CrowCanvas<'_, '_> {
    fn fill(&mut self, r: Rect, c: Col) {
        let c = self.col(c);
        self.fb.fill_rect(r.x, r.y, r.w, r.h, c);
    }
    fn outline(&mut self, r: Rect, c: Col, dashed: bool) {
        let c = self.col(c);
        if dashed && self.pal.outline_w > 1 {
            self.fb.rect_dashed(r.x, r.y, r.w, r.h, c, 6);
        } else {
            self.fb
                .rect_thick(r.x, r.y, r.w, r.h, c, self.pal.outline_w);
        }
    }
    fn hline(&mut self, x0: i32, x1: i32, y: i32, c: Col) {
        let c = self.col(c);
        self.fb.hline(x0, x1, y, c);
        if self.pal.outline_w > 1 {
            self.fb.hline(x0, x1, y + 1, c);
            self.fb.hline(x0, x1, y + 2, c);
        }
    }
    fn text(&mut self, x: i32, y: i32, s: &str, scale: u8, c: Col) {
        let c = self.col(c);
        self.fb.text(x, y, s, scale, c);
    }
    fn text_center(&mut self, cx: i32, y: i32, s: &str, scale: u8, c: Col) {
        let c = self.col(c);
        self.fb.text_center(cx, y, s, scale, c);
    }
    fn measure(&self, s: &str, scale: u8) -> i32 {
        self.fb.text_width(s, scale)
    }
    fn dashed_locked(&self) -> bool {
        self.pal.outline_w > 1
    }
}

/// Wireframe skin: phosphor green on black, 5x7 bitmap font, thin
/// outlines, no fills except pressed/DONE keys (inverted green).
struct WireCanvas<'a> {
    fb: &'a mut Fb,
}

impl WireCanvas<'_> {
    fn col(&self, c: Col) -> u16 {
        match c {
            Col::Ink | Col::Accent | Col::Line => GREEN,
            Col::Muted | Col::Warn => DIM,
            Col::OnAccent => 0x0000,
            Col::Panel | Col::Soft => 0x0000,
        }
    }
}

impl Canvas for WireCanvas<'_> {
    fn fill(&mut self, r: Rect, c: Col) {
        // Only inverted (pressed/DONE) keys fill; panels stay black.
        if c == Col::Accent {
            self.fb.fill_rect(r.x, r.y, r.w, r.h, GREEN);
        } else if c == Col::Panel {
            self.fb.fill_rect(r.x, r.y, r.w, r.h, 0x0000);
        }
    }
    fn outline(&mut self, r: Rect, c: Col, dashed: bool) {
        let c = self.col(c);
        if dashed {
            self.fb.rect_dashed(r.x, r.y, r.w, r.h, c, 6);
        } else {
            self.fb.rect(r.x, r.y, r.w, r.h, c);
        }
    }
    fn hline(&mut self, x0: i32, x1: i32, y: i32, c: Col) {
        let c = self.col(c);
        self.fb.hline(x0, x1, y, c);
    }
    fn text(&mut self, x: i32, y: i32, s: &str, scale: u8, c: Col) {
        let c = self.col(c);
        self.fb.text(x, y, s, scale, c);
    }
    fn text_center(&mut self, cx: i32, y: i32, s: &str, scale: u8, c: Col) {
        let c = self.col(c);
        self.fb.text_center(cx, y, s, scale, c);
    }
    fn measure(&self, s: &str, scale: u8) -> i32 {
        BitmapFont.text_width(s, scale) as i32
    }
    fn dashed_locked(&self) -> bool {
        true
    }
    fn shout_status(&self) -> bool {
        true
    }
}

/// The atlas/bitmap subsets have no ellipsis glyph; model status
/// strings use one. Render it as three dots instead of dropping it.
fn clean(s: &str) -> String {
    s.replace('\u{2026}', "...")
}

/// Truncate `s` to fit `max_w`, keeping the head — marked "..".
fn fit_head(cv: &dyn Canvas, s: &str, max_w: i32, scale: u8) -> String {
    if cv.measure(s, scale) <= max_w {
        return s.to_string();
    }
    let mut out = String::new();
    for c in s.chars() {
        let trial = format!("{out}{c}..");
        if cv.measure(&trial, scale) > max_w {
            break;
        }
        out.push(c);
    }
    format!("{out}..")
}

/// Truncate keeping the tail (edit buffer: the cursor end matters).
fn fit_tail(cv: &dyn Canvas, s: &str, max_w: i32, scale: u8) -> String {
    if cv.measure(s, scale) <= max_w {
        return s.to_string();
    }
    let mut start = s.len();
    for (i, _) in s.char_indices() {
        let trial = format!("..{}", &s[i..]);
        if cv.measure(&trial, scale) <= max_w {
            start = i;
            break;
        }
    }
    format!("..{}", &s[start..])
}

fn wrap(cv: &dyn Canvas, s: &str, max_w: i32, scale: u8) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in s.split(' ') {
        let trial = if cur.is_empty() {
            word.to_string()
        } else {
            format!("{cur} {word}")
        };
        if cv.measure(&trial, scale) <= max_w {
            cur = trial;
        } else {
            if !cur.is_empty() {
                lines.push(cur);
            }
            cur = word.to_string();
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

/// Cap height approx for centring (both fonts: 7 px * scale).
fn cap_h(scale: u8) -> i32 {
    7 * scale as i32
}

fn pill(cv: &mut dyn Canvas, r: Rect, label: &str, pressed: bool, enabled: bool, scale: u8) {
    let y = r.y + (r.h - cap_h(scale)) / 2;
    if pressed && enabled {
        cv.fill(r, Col::Accent);
        cv.text_center(r.cx(), y, label, scale, Col::OnAccent);
    } else {
        cv.outline(r, if enabled { Col::Line } else { Col::Muted }, !enabled);
        cv.text_center(
            r.cx(),
            y,
            label,
            scale,
            if enabled { Col::Ink } else { Col::Muted },
        );
    }
}

fn toggle_row(cv: &mut dyn Canvas, r: Rect, label: &str, on: bool, g: &NetGeom) {
    cv.fill(r, Col::Panel);
    cv.outline(r, Col::Line, false);
    let scale = g.value_scale;
    cv.text(
        r.x + 12,
        r.y + (r.h - cap_h(scale)) / 2,
        label,
        scale,
        Col::Ink,
    );
    let pill_w = if g.content_w > 900 { 140 } else { 100 };
    let pr = Rect::new(r.x + r.w - pill_w - 8, r.y + 5, pill_w, r.h - 10);
    pill(
        cv,
        pr,
        if on { "ON" } else { "OFF" },
        on,
        true,
        g.label_scale.max(2),
    );
}

/// One labelled field row. `dim` = locked (DHCP on / toggle off):
/// muted text, dashed outline where muted alone would not read.
fn field_row(cv: &mut dyn Canvas, r: Rect, label: &str, value: &str, dim: bool, g: &NetGeom) {
    cv.fill(r, Col::Panel);
    cv.outline(r, Col::Line, dim && cv.dashed_locked());
    let label_y = r.y + 6;
    cv.text(r.x + 10, label_y, label, g.label_scale, Col::Muted);
    // Value sits low in taller fields (no dead space at the bottom).
    let vy = (label_y + cap_h(g.label_scale) + 5).max(r.y + r.h - cap_h(g.value_scale) - 8);
    let shown = fit_head(cv, value, r.w - 20, g.value_scale);
    cv.text(
        r.x + 10,
        vy,
        &shown,
        g.value_scale,
        if dim { Col::Muted } else { Col::Ink },
    );
}

fn status_lines(cv: &mut dyn Canvas, g: &NetGeom, y: i32, lines: &[String]) {
    let mut yy = y;
    for line in lines {
        let line = if cv.shout_status() {
            clean(line).to_uppercase()
        } else {
            clean(line)
        };
        for wrapped in wrap(cv, &line, g.content_w, g.status_scale) {
            cv.text(g.content_x, yy, &wrapped, g.status_scale, Col::Muted);
            yy += g.status_pitch;
        }
    }
}

fn render_tabs(cv: &mut dyn Canvas, s: &m::SystemState, ui: &NetUi, g: &NetGeom) {
    if let Some((tx, ty)) = g.title {
        cv.text(tx, ty, "NETWORK", g.title_scale, Col::Ink);
    }
    for (i, label) in ["ETHERNET", "MQTT", "UPDATE"].iter().enumerate() {
        pill(
            cv,
            g.tabs[i],
            label,
            ui.tab as usize == i,
            true,
            g.label_scale.max(2),
        );
    }
    match ui.tab {
        0 => render_eth(cv, s, g),
        1 => render_mqtt(cv, s, g),
        _ => render_update(cv, s, g),
    }
}

fn render_eth(cv: &mut dyn Canvas, s: &m::SystemState, g: &NetGeom) {
    toggle_row(cv, g.eth_toggle, "DHCP", s.net.dhcp, g);
    let dim = s.net.dhcp;
    let values = [
        m::fmt_ip(s.net.ip),
        m::fmt_ip(s.net.mask),
        m::fmt_ip(s.net.gateway),
        m::fmt_ip(s.net.dns),
    ];
    for i in 0..4 {
        field_row(cv, g.eth_fields[i], ETH_FIELD_LABELS[i], &values[i], dim, g);
    }
    let link = match (s.link_up, s.current_ip) {
        (true, Some(ip)) => format!("LINK UP - IP {}", m::fmt_ip(ip)),
        (true, None) => "LINK UP - NO IP YET".to_string(),
        _ => "LINK DOWN".to_string(),
    };
    let mode = if s.net.dhcp {
        "DHCP ON - STATIC FIELDS LOCKED"
    } else {
        "STATIC IP - TAP A FIELD TO EDIT"
    };
    status_lines(
        cv,
        g,
        g.eth_status_y,
        &[
            link,
            mode.to_string(),
            "ETHERNET ONLY (NO WI-FI) - CHANGES APPLY ON REBOOT".to_string(),
        ],
    );
}

fn render_mqtt(cv: &mut dyn Canvas, s: &m::SystemState, g: &NetGeom) {
    toggle_row(cv, g.mqtt_toggle, "PUBLISH TELEMETRY", s.mqtt.enabled, g);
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
            cv,
            g.mqtt_fields[i],
            m::MqttPanelSettings::FIELD_LABELS[i],
            &values[i],
            dim,
            g,
        );
    }
    if !s.mqtt.password.is_empty() {
        pill(
            cv,
            g.mqtt_show,
            if s.mqtt.show_password { "HIDE" } else { "SHOW" },
            s.mqtt.show_password,
            !dim,
            g.label_scale.max(2),
        );
    }
    let mut lines = vec![s.mqtt.status_text()];
    if !s.link_up {
        lines.push("NO ETHERNET LINK".to_string());
    }
    status_lines(cv, g, g.mqtt_status_y, &lines);
}

fn render_update(cv: &mut dyn Canvas, s: &m::SystemState, g: &NetGeom) {
    let mut version = format!("FIRMWARE {FIRMWARE_VERSION}");
    if let Some(v) = s.ota.available_version {
        version.push_str(&format!(" - {v} AVAILABLE"));
    }
    cv.text(
        g.content_x,
        g.ota_version_y,
        &version,
        g.status_scale,
        Col::Muted,
    );
    let host = if s.ota.host.is_empty() {
        "Not set"
    } else {
        &s.ota.host
    };
    field_row(cv, g.ota_host, "DAEMON HOST (PI ADDRESS)", host, false, g);
    // CHECK runs whenever the OTA thread is idle; INSTALL only for a
    // verified newer version (model rule, mirrors slint/CrowPanel).
    let busy = s.ota.status.is_busy();
    pill(
        cv,
        g.ota_check,
        "CHECK FOR UPDATE",
        false,
        !busy,
        g.label_scale.max(2),
    );
    pill(
        cv,
        g.ota_install,
        "INSTALL",
        s.ota.status.can_install(),
        s.ota.status.can_install(),
        g.label_scale.max(2),
    );
    let running = open_solar_esp32_common::ota::running_version();
    status_lines(
        cv,
        g,
        g.ota_status_y,
        &[s.ota.status.status_text(running, s.ota.available_version)],
    );
}

fn render_keyboard(cv: &mut dyn Canvas, s: &m::SystemState, ui: &NetUi, g: &NetGeom) {
    let area = g.kb_area;
    cv.fill(area, Col::Panel);
    cv.hline(area.x, area.x + area.w - 1, area.y, Col::Line);
    // Header: field label, edit buffer (masked for the password
    // unless shown), validation error.
    let (label, buffer, error, show) = match editing_editor(s, ui) {
        Some(Editor::Eth) => {
            let f = (s.keypad_field as usize).min(3);
            (
                ETH_FIELD_LABELS[f].to_string(),
                s.net_edit[f].clone(),
                ui.eth_error.to_string(),
                false,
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
    let margin = if area.w < 900 { 8 } else { 12 };
    cv.text(
        area.x + margin,
        area.y + 4,
        &label,
        g.label_scale,
        Col::Muted,
    );
    if editing_password(s, ui) {
        pill(
            cv,
            kb_show_rect(g),
            if show { "HIDE" } else { "SHOW" },
            show,
            true,
            g.label_scale.max(2),
        );
    }
    let box_y = area.y + 4 + cap_h(g.label_scale) + 4;
    let box_h = g.kb_header_h - (box_y - area.y) - 18;
    let box_r = Rect::new(area.x + margin, box_y, area.w - 2 * margin, box_h);
    cv.fill(box_r, Col::Soft);
    cv.outline(
        box_r,
        if error.is_empty() {
            Col::Line
        } else {
            Col::Warn
        },
        false,
    );
    let shown = fit_tail(cv, &format!("{buffer}|"), box_r.w - 20, g.value_scale);
    cv.text(
        box_r.x + 10,
        box_r.y + (box_h - cap_h(g.value_scale)) / 2,
        &shown,
        g.value_scale,
        Col::Ink,
    );
    if !error.is_empty() {
        let err = fit_head(cv, &clean(&error), area.w - 2 * margin, g.status_scale);
        cv.text(
            area.x + margin,
            area.y + g.kb_header_h - cap_h(g.status_scale) - 2,
            &err,
            g.status_scale,
            Col::Warn,
        );
    }
    for cell in keyboard_cells(s, ui, g) {
        let r = cell.rect;
        let done = cell.action == NetAction::KeyDone;
        // Long control labels drop a scale if they would not fit.
        let mut scale = g.key_scale;
        while scale > 2 && cv.measure(&cell.label, scale) > r.w - 6 {
            scale -= 1;
        }
        let y = r.y + (r.h - cap_h(scale)) / 2;
        if done || cell.active {
            cv.fill(r, Col::Accent);
            cv.text_center(r.cx(), y, &cell.label, scale, Col::OnAccent);
        } else {
            cv.fill(r, Col::Soft);
            cv.outline(r, Col::Line, false);
            cv.text_center(r.cx(), y, &cell.label, scale, Col::Ink);
        }
    }
}

/// Crow skin: tabs + visible tab. Keyboard is drawn separately,
/// after the strip/drawer, so it covers them while editing.
pub fn render_crow(fb: &mut CrowFb, s: &m::SystemState, ui: &NetUi, g: &NetGeom, pal: &Palette) {
    let mut cv = CrowCanvas { fb, pal };
    render_tabs(&mut cv, s, ui, g);
}

pub fn render_crow_keyboard(
    fb: &mut CrowFb,
    s: &m::SystemState,
    ui: &NetUi,
    g: &NetGeom,
    pal: &Palette,
) {
    if editing_editor(s, ui).is_some() {
        let mut cv = CrowCanvas { fb, pal };
        render_keyboard(&mut cv, s, ui, g);
    }
}

/// Wireframe skin: tabs + visible tab (title/back are the caller's
/// sub-header), then the keyboard overlay while editing.
pub fn render_wire(fb: &mut Fb, s: &m::SystemState, ui: &NetUi, g: &NetGeom) {
    let mut cv = WireCanvas { fb };
    render_tabs(&mut cv, s, ui, g);
    if editing_editor(s, ui).is_some() {
        render_keyboard(&mut cv, s, ui, g);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crow_theme::Theme;

    fn state() -> m::SystemState {
        let mut s = m::sample_state();
        s.net.dhcp = false;
        s.net.ip = [192, 168, 1, 50];
        s.net_edit = [
            "192.168.1.50".into(),
            "255.255.255.0".into(),
            "192.168.1.1".into(),
            "192.168.1.1".into(),
        ];
        s
    }

    fn geoms() -> [NetGeom; 4] {
        [
            NetGeom::crow_800x480(),
            NetGeom::crow_1280x800(),
            NetGeom::wire_800x480(),
            NetGeom::wire_1280x800(),
        ]
    }

    #[test]
    fn drawer_label_reflects_link_state() {
        let mut s = state();
        assert_eq!(drawer_network_label(&s), "NETWORK: 192.168.1.142");
        s.current_ip = None;
        assert_eq!(drawer_network_label(&s), "NETWORK: LINK UP");
        s.link_up = false;
        assert_eq!(drawer_network_label(&s), "NETWORK: NO LINK");
    }

    #[test]
    fn dhcp_locks_static_fields_and_toggle_saves() {
        let mut s = state();
        s.net.dhcp = true;
        let mut ui = NetUi::default();
        let out = apply_net_action(NetAction::EthField(0), &mut s, &mut ui);
        assert!(!out.changed && !ui.eth_editing);
        let out = apply_net_action(NetAction::DhcpToggle, &mut s, &mut ui);
        assert!(out.save_eth && !s.net.dhcp);
        let out = apply_net_action(NetAction::EthField(0), &mut s, &mut ui);
        assert!(out.changed && ui.eth_editing && s.keypad_field == 0);
        // Toggling DHCP back on cancels the editor and saves.
        let out = apply_net_action(NetAction::DhcpToggle, &mut s, &mut ui);
        assert!(out.save_eth && s.net.dhcp && !ui.eth_editing);
    }

    #[test]
    fn eth_editor_done_validates_and_cancel_restores() {
        let mut s = state();
        let mut ui = NetUi::default();
        apply_net_action(NetAction::EthField(0), &mut s, &mut ui);
        for _ in 0..15 {
            apply_net_action(NetAction::Key(BACKSPACE), &mut s, &mut ui);
        }
        for k in ["1", "0", ".", "0", ".", "0", ".", "5", "0"] {
            apply_net_action(NetAction::Key(k), &mut s, &mut ui);
        }
        // Letters are not on the IP pad and are rejected if sent.
        apply_net_action(NetAction::Key("a"), &mut s, &mut ui);
        assert_eq!(s.net_edit[0], "10.0.0.50");
        let out = apply_net_action(NetAction::KeyCancel, &mut s, &mut ui);
        assert!(!out.save_eth && !ui.eth_editing);
        assert_eq!(s.net.ip, [192, 168, 1, 50]);
        assert_eq!(s.net_edit[0], "192.168.1.50");
        // NEXT walks the fields; past DNS it commits + saves.
        apply_net_action(NetAction::EthField(0), &mut s, &mut ui);
        for want in 1..=3u8 {
            let out = apply_net_action(NetAction::KeyNext, &mut s, &mut ui);
            assert!(!out.save_eth && s.keypad_field == want && ui.eth_editing);
        }
        let out = apply_net_action(NetAction::KeyNext, &mut s, &mut ui);
        assert!(out.save_eth && !ui.eth_editing);
    }

    #[test]
    fn eth_invalid_done_stays_editing_and_does_not_save() {
        let mut s = state();
        let mut ui = NetUi::default();
        apply_net_action(NetAction::EthField(1), &mut s, &mut ui);
        s.net_edit[1] = "255.0.255.0".into(); // non-contiguous mask
        let out = apply_net_action(NetAction::KeyDone, &mut s, &mut ui);
        assert!(!out.save_eth && ui.eth_editing && s.keypad_field == 1);
        assert!(!ui.eth_error.is_empty());
        s.net_edit[1] = "255.255.255.0".into();
        s.net_edit[0] = "192.168.1".into(); // not a quad
        let out = apply_net_action(NetAction::KeyDone, &mut s, &mut ui);
        assert!(!out.save_eth && ui.eth_editing && s.keypad_field == 0);
        s.net_edit[0] = "0.0.0.0".into();
        let out = apply_net_action(NetAction::KeyDone, &mut s, &mut ui);
        assert!(!out.save_eth && ui.eth_editing && s.keypad_field == 0);
        s.net_edit[0] = "192.168.1.50".into();
        let out = apply_net_action(NetAction::KeyDone, &mut s, &mut ui);
        assert!(out.save_eth && !ui.eth_editing);
    }

    #[test]
    fn mqtt_and_ota_routing_and_tab_cancel() {
        let mut s = state();
        let mut ui = NetUi {
            tab: 1,
            ..Default::default()
        };
        apply_net_action(NetAction::MqttField(3), &mut s, &mut ui);
        apply_net_action(NetAction::KeyShift, &mut s, &mut ui);
        assert!(s.mqtt.shift);
        apply_net_action(NetAction::KeySymbols, &mut s, &mut ui);
        assert!(s.mqtt.symbols && !s.mqtt.shift);
        // Tab switch cancels the editor without saving.
        let out = apply_net_action(NetAction::Tab(2), &mut s, &mut ui);
        assert!(out.changed && !s.mqtt.editing && ui.tab == 2);
        // OTA host: NEXT commits and flags the handle reset.
        apply_net_action(NetAction::OtaHostField, &mut s, &mut ui);
        assert!(s.ota.editing);
        let out = apply_net_action(NetAction::KeyNext, &mut s, &mut ui);
        assert!(out.save_ota && out.ota_host_changed && !s.ota.editing);
        assert!(apply_net_action(NetAction::OtaCheck, &mut s, &mut ui).ota_check);
        assert!(apply_net_action(NetAction::OtaInstall, &mut s, &mut ui).ota_install);
        // MQTT toggle locks fields when off.
        ui.tab = 1;
        let out = apply_net_action(NetAction::MqttToggle, &mut s, &mut ui);
        assert!(out.save_mqtt && !s.mqtt.enabled);
        let out = apply_net_action(NetAction::MqttField(0), &mut s, &mut ui);
        assert!(!out.changed && !s.mqtt.editing);
    }

    #[test]
    fn keyboard_offers_layers_only_where_charset_needs_them() {
        let g = NetGeom::crow_800x480();
        let mut s = state();
        let mut ui = NetUi::default();
        // Static IP: digits + dot + backspace + control only.
        apply_net_action(NetAction::EthField(0), &mut s, &mut ui);
        let cells = keyboard_cells(&s, &ui, &g);
        assert!(cells.iter().any(|c| c.action == NetAction::Key(".")));
        assert!(cells.iter().all(|c| !matches!(c.action, NetAction::Key(k) if k.len() == 1 && !(k.as_bytes()[0].is_ascii_digit() || k == "."))));
        assert!(!cells.iter().any(|c| c.action == NetAction::KeyShift));
        // MQTT password: full layers + space; symbols replaces letters.
        cancel_editors(&mut s, &mut ui);
        apply_net_action(NetAction::MqttField(3), &mut s, &mut ui);
        let cells = keyboard_cells(&s, &ui, &g);
        assert!(cells.iter().any(|c| c.action == NetAction::KeyShift));
        assert!(cells.iter().any(|c| c.action == NetAction::Key(" ")));
        apply_net_action(NetAction::KeySymbols, &mut s, &mut ui);
        let cells = keyboard_cells(&s, &ui, &g);
        assert!(cells.iter().any(|c| c.action == NetAction::Key("@")));
        assert!(!cells.iter().any(|c| c.action == NetAction::Key("q")));
        // OTA host: lowercase/digits/.- only, no layers, no space.
        cancel_editors(&mut s, &mut ui);
        apply_net_action(NetAction::OtaHostField, &mut s, &mut ui);
        let cells = keyboard_cells(&s, &ui, &g);
        assert!(!cells.iter().any(|c| c.action == NetAction::KeyShift));
        assert!(!cells.iter().any(|c| c.action == NetAction::Key(" ")));
        assert!(cells.iter().any(|c| c.action == NetAction::Key(".")));
        // MQTT port: digits + control only.
        cancel_editors(&mut s, &mut ui);
        apply_net_action(NetAction::MqttField(1), &mut s, &mut ui);
        let cells = keyboard_cells(&s, &ui, &g);
        assert!(cells.iter().all(|c| !matches!(c.action, NetAction::Key(k) if k.len() == 1 && !k.as_bytes()[0].is_ascii_digit())));
    }

    #[test]
    fn keyboard_cells_stay_inside_overlay_all_geoms() {
        for g in geoms() {
            let mut s = state();
            let mut ui = NetUi::default();
            for field in [
                NetAction::EthField(0),
                NetAction::MqttField(3),
                NetAction::MqttField(1),
                NetAction::OtaHostField,
            ] {
                cancel_editors(&mut s, &mut ui);
                apply_net_action(field, &mut s, &mut ui);
                for cell in keyboard_cells(&s, &ui, &g) {
                    assert!(cell.rect.x >= g.kb_area.x && cell.rect.y >= g.kb_area.y);
                    assert!(cell.rect.x + cell.rect.w <= g.kb_area.x + g.kb_area.w);
                    assert!(cell.rect.y + cell.rect.h <= g.kb_area.y + g.kb_area.h);
                    assert!(
                        cell.rect.w >= 36 && cell.rect.h >= 30,
                        "key too small: {:?}",
                        cell.rect
                    );
                }
            }
        }
    }

    #[test]
    fn network_and_keyboard_hits() {
        for g in geoms() {
            let mut s = state();
            let mut ui = NetUi::default();
            assert_eq!(
                network_hit(&s, &ui, &g, g.tabs[1].cx(), g.tabs[1].cy()),
                Some(NetAction::Tab(1))
            );
            assert_eq!(
                network_hit(&s, &ui, &g, g.eth_toggle.cx(), g.eth_toggle.cy()),
                Some(NetAction::DhcpToggle)
            );
            assert_eq!(
                network_hit(&s, &ui, &g, g.eth_fields[2].cx(), g.eth_fields[2].cy()),
                Some(NetAction::EthField(2))
            );
            ui.tab = 1;
            assert_eq!(
                network_hit(&s, &ui, &g, g.mqtt_show.cx(), g.mqtt_show.cy()),
                Some(NetAction::ToggleShowPass)
            );
            ui.tab = 2;
            assert_eq!(
                network_hit(&s, &ui, &g, g.ota_check.cx(), g.ota_check.cy()),
                Some(NetAction::OtaCheck)
            );
            assert_eq!(
                network_hit(&s, &ui, &g, g.ota_install.cx(), g.ota_install.cy()),
                Some(NetAction::OtaInstall)
            );
            // Keyboard: DONE/backspace hit; above the overlay misses.
            ui.tab = 0;
            apply_net_action(NetAction::EthField(0), &mut s, &mut ui);
            let cells = keyboard_cells(&s, &ui, &g);
            let done = cells
                .iter()
                .find(|c| c.action == NetAction::KeyDone)
                .unwrap();
            assert_eq!(
                keyboard_hit(&s, &ui, &g, done.rect.cx(), done.rect.cy()),
                Some(NetAction::KeyDone)
            );
            let back = cells
                .iter()
                .find(|c| c.action == NetAction::Key(BACKSPACE))
                .unwrap();
            assert_eq!(
                keyboard_hit(&s, &ui, &g, back.rect.cx(), back.rect.cy()),
                Some(NetAction::Key(BACKSPACE))
            );
            assert_eq!(keyboard_hit(&s, &ui, &g, g.kb_area.w / 2, 10), None);
        }
    }

    #[test]
    fn renders_no_clip_both_skins_sizes_themes_and_keyboard() {
        // Wireframe skin at both sizes: every tab, DHCP on/off,
        // keyboard open (IP pad + full QWERTY + symbols).
        for (w, h, g) in [
            (800usize, 480usize, NetGeom::wire_800x480()),
            (1280, 800, NetGeom::wire_1280x800()),
        ] {
            for tab in 0..3u8 {
                for dhcp in [true, false] {
                    let mut s = state();
                    s.net.dhcp = dhcp;
                    let ui = NetUi {
                        tab,
                        ..Default::default()
                    };
                    let mut fb = Fb::new_sized(w, h);
                    render_wire(&mut fb, &s, &ui, &g);
                    assert!(!fb.clipped, "wire tab {tab} dhcp {dhcp} clipped at {w}x{h}");
                }
            }
            for field in [NetAction::EthField(0), NetAction::MqttField(3)] {
                let mut s = state();
                let mut ui = NetUi::default();
                apply_net_action(field, &mut s, &mut ui);
                apply_net_action(NetAction::KeySymbols, &mut s, &mut ui);
                let mut fb = Fb::new_sized(w, h);
                render_wire(&mut fb, &s, &ui, &g);
                assert!(!fb.clipped, "wire keyboard {field:?} clipped at {w}x{h}");
            }
        }
        // Crow skin at both sizes in every theme.
        for (w, h, g) in [
            (800usize, 480usize, NetGeom::crow_800x480()),
            (1280, 800, NetGeom::crow_1280x800()),
        ] {
            for theme in [Theme::Light, Theme::Dark, Theme::EInk] {
                let pal = theme.palette();
                for tab in 0..3u8 {
                    let s = state();
                    let ui = NetUi {
                        tab,
                        ..Default::default()
                    };
                    let mut fb = Fb::new_sized(w, h);
                    fb.set_mono(theme == Theme::EInk);
                    {
                        let mut cfb = CrowFb::new(
                            &mut fb,
                            crate::crow_screens::CrowScale {
                                kx: 1.0,
                                ky: 1.0,
                                ox: 0,
                                oy: 0,
                            },
                        );
                        render_crow(&mut cfb, &s, &ui, &g, &pal);
                    }
                    assert!(!fb.clipped, "crow tab {tab} {theme:?} clipped at {w}x{h}");
                }
                // Keyboard open: MQTT password, symbols layer.
                let mut s = state();
                let mut ui = NetUi {
                    tab: 1,
                    ..Default::default()
                };
                apply_net_action(NetAction::MqttField(3), &mut s, &mut ui);
                apply_net_action(NetAction::KeySymbols, &mut s, &mut ui);
                let mut fb = Fb::new_sized(w, h);
                fb.set_mono(theme == Theme::EInk);
                {
                    let mut cfb = CrowFb::new(
                        &mut fb,
                        crate::crow_screens::CrowScale {
                            kx: 1.0,
                            ky: 1.0,
                            ox: 0,
                            oy: 0,
                        },
                    );
                    render_crow(&mut cfb, &s, &ui, &g, &pal);
                    render_crow_keyboard(&mut cfb, &s, &ui, &g, &pal);
                }
                assert!(!fb.clipped, "crow keyboard {theme:?} clipped at {w}x{h}");
            }
        }
    }
}
