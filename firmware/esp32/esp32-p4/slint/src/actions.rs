//! Panel action transitions: the pure state changes behind every
//! `UiActions` callback, shared by the firmware (`src/main.rs`) and
//! the headless simulator (`simulator/src/main.rs`).
//!
//! Before this module the two `UiActions` impls each carried their own
//! copy of this logic and they had already drifted (the simulator
//! never committed the static-IP field on NEXT, and never cancelled
//! the OTA host edit on a settings-tab switch). The firmware's
//! behaviour is canonical here; the simulator now follows it.
//!
//! Each function takes the system state plus [`PanelFlags`] — the
//! side-effect requests the caller services outside the state lock
//! (chirp, NVS save, generator request, OTA CHECK/INSTALL taps).
//! Nothing here touches NVS, Modbus, the network or Slint, so the
//! whole module runs in host unit tests — the harness this variant
//! was missing (crowpanel/agc/common/model all had one; slint had a
//! single simulator test, and its settings/OTA/MQTT/brand logic only
//! ever compiled in the ESP target build).

use open_solar_esp32_common::demo;
use open_solar_esp32_common::netsettings;
use open_solar_esp32_common::selection::BrandSelection;
use open_solar_esp32_model as m;

/// Side-effect requests raised by a UI action, serviced by the
/// caller's main loop (firmware) or ignored/mirrored (simulator).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PanelFlags {
    /// Classic-UI menu overlay open (session-only, not persisted).
    pub menu_open: bool,
    /// A settings change needs an NVS write.
    pub settings_dirty: bool,
    /// A tap happened — play the chirp once (if sound is on).
    pub chirp: bool,
    /// Generator start/stop requested from the UI. Honoured only
    /// through the safety gate (`model::safety`) in the main loop —
    /// setting these flags never starts anything by itself.
    pub gen_start: bool,
    pub gen_stop: bool,
    /// OTA taps for the main loop to hand to the OTA thread handle
    /// (explicit CHECK / INSTALL only — nothing runs on its own).
    pub ota_check: bool,
    pub ota_install: bool,
    /// Daemon host was edited: prior check results no longer apply.
    pub ota_host_changed: bool,
}

type S = m::SystemState;
type F = PanelFlags;

fn tap(flags: &mut F) {
    flags.chirp = true;
}

/// A settings mutation: mark for NVS save.
fn dirty(flags: &mut F) {
    flags.settings_dirty = true;
}

pub fn navigate(s: &mut S, flags: &mut F, screen: i32) {
    tap(flags);
    s.screen = m::Screen::from_index(screen);
    flags.menu_open = false;
}

pub fn toggle_theme(s: &mut S, flags: &mut F) {
    tap(flags);
    s.light_theme = !s.light_theme;
    s.eink_theme = false;
    dirty(flags);
}

pub fn toggle_sound(s: &mut S, flags: &mut F) {
    tap(flags);
    s.sound_on = !s.sound_on;
    dirty(flags);
}

pub fn toggle_menu(_s: &mut S, flags: &mut F) {
    tap(flags);
    flags.menu_open = !flags.menu_open;
}

pub fn toggle_dhcp(s: &mut S, flags: &mut F) {
    tap(flags);
    s.net.dhcp = !s.net.dhcp;
    // Either way the edit buffers restart from the saved values:
    // turning DHCP off starts editing from them, turning it back on
    // discards the in-progress edit.
    s.net_edit = [
        m::fmt_ip(s.net.ip),
        m::fmt_ip(s.net.mask),
        m::fmt_ip(s.net.gateway),
        m::fmt_ip(s.net.dns),
    ];
    dirty(flags);
}

pub fn cycle_inverter_brand(s: &mut S, flags: &mut F) {
    tap(flags);
    let mut sel = BrandSelection::from_keys(Some(&s.inverter_brand), Some(&s.battery_brand));
    sel.cycle_inverter(1);
    s.inverter_brand = sel.inverter.to_string();
    // Demo mode follows the pick (Dec 13): data, strings and detail
    // rows re-shape to the selected inverter. Live state is untouched
    // here — the poll thread reselects the gateway instead.
    if s.demo_mode {
        demo::apply_demo_selection(s, &sel);
    }
    dirty(flags);
}

pub fn cycle_battery_brand(s: &mut S, flags: &mut F) {
    tap(flags);
    let mut sel = BrandSelection::from_keys(Some(&s.inverter_brand), Some(&s.battery_brand));
    sel.cycle_battery(1);
    s.battery_brand = sel.battery.to_string();
    if s.demo_mode {
        demo::apply_demo_selection(s, &sel);
    }
    dirty(flags);
}

/// Static-IP keypad: digits, one dot per octet boundary, backspace.
/// Anything else is ignored; the buffer caps at 15 chars
/// ("255.255.255.255").
pub fn keypad_press(s: &mut S, flags: &mut F, key: &str) {
    tap(flags);
    let field = s.keypad_field as usize;
    let cur = &mut s.net_edit[field];
    match key {
        "⌫" => {
            cur.pop();
        }
        "." => {
            if cur.len() < 15 && !cur.ends_with('.') && cur.matches('.').count() < 3 {
                cur.push('.');
            }
        }
        d if d.len() == 1 && d.chars().all(|c| c.is_ascii_digit()) && cur.len() < 15 => {
            cur.push_str(d);
        }
        _ => {}
    }
    dirty(flags);
}

/// Parse the active field's edit buffer back into the saved settings.
/// Invalid input is ignored (the edit buffer keeps showing it).
pub fn commit_field(s: &mut S, flags: &mut F) {
    let field = s.keypad_field as usize;
    let text = s.net_edit[field].clone();
    if let Some(ip) = netsettings::parse_ipv4(&text) {
        match field {
            0 => s.net.ip = ip,
            1 => s.net.mask = ip,
            2 => s.net.gateway = ip,
            _ => s.net.dns = ip,
        }
        dirty(flags);
    }
}

pub fn next_field(s: &mut S, flags: &mut F) {
    tap(flags);
    commit_field(s, flags);
    s.keypad_field = (s.keypad_field + 1) % 4;
}

pub fn select_field(s: &mut S, flags: &mut F, field: i32) {
    tap(flags);
    commit_field(s, flags);
    s.keypad_field = field.clamp(0, 3) as u8;
}

pub fn set_start_soc(s: &mut S, flags: &mut F, v: i32) {
    s.gen.start_soc = v.clamp(10, 50) as u8;
    s.gen.clamp();
    dirty(flags);
}

pub fn set_stop_soc(s: &mut S, flags: &mut F, v: i32) {
    s.gen.stop_soc = v.clamp(60, 100) as u8;
    s.gen.clamp();
    dirty(flags);
}

pub fn set_min_run(s: &mut S, flags: &mut F, v: i32) {
    s.gen.min_run_h = v.clamp(1, 4) as u8;
    dirty(flags);
}

/// Generator taps only raise a request flag. The main loop runs it
/// through `safety::authorize_gen_command`, which refuses while the
/// link is unverified — there is no write path from here.
pub fn gen_start(_s: &mut S, flags: &mut F) {
    tap(flags);
    flags.gen_start = true;
}

pub fn gen_stop(_s: &mut S, flags: &mut F) {
    tap(flags);
    flags.gen_stop = true;
}

// --- clean-room (Crow) UI: hamburger drawer only, no bottom tab bar
// --- on embedded panels (Kiel, Dec 11/12).

pub fn crow_navigate(s: &mut S, flags: &mut F, screen: i32) {
    tap(flags);
    s.crow_screen = m::CrowScreen::from_index(screen);
    s.crow_drawer_open = false;
}

pub fn crow_toggle_drawer(s: &mut S, flags: &mut F) {
    tap(flags);
    s.crow_drawer_open = !s.crow_drawer_open;
}

pub fn crow_set_theme(s: &mut S, flags: &mut F, theme: i32) {
    tap(flags);
    match theme {
        0 => {
            s.light_theme = true;
            s.eink_theme = false;
        }
        1 => {
            s.light_theme = false;
            s.eink_theme = false;
        }
        2 => s.eink_theme = true,
        _ => {}
    }
    dirty(flags);
}

pub fn crow_battery_page(s: &mut S, flags: &mut F, page: i32) {
    tap(flags);
    s.crow_battery_page = page.clamp(0, 1) as u8;
}

pub fn crow_detail_page(s: &mut S, flags: &mut F, delta: i32) {
    tap(flags);
    s.detail_page = (s.detail_page as i32 + delta).clamp(0, 20) as u8;
}

pub fn crow_set_mode(s: &mut S, flags: &mut F, crow: bool) {
    tap(flags);
    s.crow_mode = crow;
    s.crow_drawer_open = false;
}

/// Drawer -> classic MQTT settings tab (same screen, no duplicated
/// settings UI).
pub fn crow_open_mqtt(s: &mut S, flags: &mut F) {
    tap(flags);
    s.crow_mode = false;
    s.crow_drawer_open = false;
    s.screen = m::Screen::Settings;
    s.settings_tab = 2;
}

// --- settings tabs + MQTT editor ---

pub fn settings_tab_select(s: &mut S, flags: &mut F, tab: i32) {
    tap(flags);
    s.settings_tab = tab.clamp(0, 3) as u8;
    s.mqtt.cancel_edit();
    s.ota.cancel_edit();
}

pub fn mqtt_toggle(s: &mut S, flags: &mut F) {
    tap(flags);
    s.mqtt.enabled = !s.mqtt.enabled;
    if !s.mqtt.enabled {
        s.mqtt.cancel_edit();
    }
    dirty(flags);
}

pub fn mqtt_select_field(s: &mut S, flags: &mut F, field: i32) {
    tap(flags);
    s.mqtt.begin_edit(field.clamp(0, 5) as u8);
}

pub fn mqtt_key(s: &mut S, flags: &mut F, key: &str) {
    tap(flags);
    s.mqtt.key_press(key);
}

pub fn mqtt_next_field(s: &mut S, flags: &mut F) {
    tap(flags);
    s.mqtt.next_field();
    dirty(flags);
}

pub fn mqtt_done(s: &mut S, flags: &mut F) {
    tap(flags);
    s.mqtt.commit_edit();
    dirty(flags);
}

pub fn mqtt_cancel(s: &mut S, flags: &mut F) {
    tap(flags);
    s.mqtt.cancel_edit();
}

pub fn mqtt_toggle_show_pass(s: &mut S, flags: &mut F) {
    tap(flags);
    s.mqtt.show_password = !s.mqtt.show_password;
}

pub fn mqtt_toggle_shift(s: &mut S, flags: &mut F) {
    tap(flags);
    s.mqtt.shift = !s.mqtt.shift;
    if s.mqtt.shift {
        s.mqtt.symbols = false;
    }
}

pub fn mqtt_toggle_symbols(s: &mut S, flags: &mut F) {
    tap(flags);
    s.mqtt.symbols = !s.mqtt.symbols;
    if s.mqtt.symbols {
        s.mqtt.shift = false;
    }
}

// --- settings -> UPDATE (OTA): host editor + explicit CHECK/INSTALL ---

pub fn ota_select_host(s: &mut S, flags: &mut F) {
    tap(flags);
    s.ota.begin_edit();
}

pub fn ota_key(s: &mut S, flags: &mut F, key: &str) {
    tap(flags);
    s.ota.key_press(key);
}

pub fn ota_done(s: &mut S, flags: &mut F) {
    tap(flags);
    if s.ota.commit_edit() {
        dirty(flags);
        flags.ota_host_changed = true;
    }
}

pub fn ota_cancel(s: &mut S, flags: &mut F) {
    tap(flags);
    s.ota.cancel_edit();
}

/// CHECK tap: close the host editor and raise the request. Whether a
/// check may run (host set, not busy) is decided by the OTA state
/// machine in the main loop — never silently, never on a timer.
pub fn ota_check(s: &mut S, flags: &mut F) {
    tap(flags);
    s.ota.cancel_edit();
    flags.ota_check = true;
}

/// INSTALL tap: raise the request only. Install proceeds solely from
/// a verified-newer state (`OtaState::can_install`); the flag alone
/// installs nothing.
pub fn ota_install(_s: &mut S, flags: &mut F) {
    tap(flags);
    flags.ota_install = true;
}

// --- stored settings (NVS load) ---

/// The panel-local settings as read from NVS (`None` = key absent).
/// Network groups (Ethernet/MQTT/OTA host) load through the shared
/// `netsettings` module instead; these are the slint-local keys.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StoredSettings {
    pub light: Option<u8>,
    pub eink: Option<u8>,
    pub sound: Option<u8>,
    pub start_soc: Option<u8>,
    pub stop_soc: Option<u8>,
    pub min_run: Option<u8>,
    pub inverter_brand: Option<String>,
    pub battery_brand: Option<String>,
}

/// Apply stored settings over the defaults. Corrupt values fail
/// safe: generator numbers are clamped into range and unknown brand
/// keys fall back to the reference brand (never an unpollable pick).
pub fn apply_stored_settings(s: &mut S, stored: &StoredSettings) {
    if let Some(v) = stored.light {
        s.light_theme = v != 0;
    }
    if let Some(v) = stored.eink {
        s.eink_theme = v != 0;
    }
    if let Some(v) = stored.sound {
        s.sound_on = v != 0;
    }
    if let Some(v) = stored.start_soc {
        s.gen.start_soc = v;
    }
    if let Some(v) = stored.stop_soc {
        s.gen.stop_soc = v;
    }
    if let Some(v) = stored.min_run {
        s.gen.min_run_h = v;
    }
    s.gen.clamp();
    let sel = BrandSelection::from_keys(
        stored.inverter_brand.as_deref(),
        stored.battery_brand.as_deref(),
    );
    s.inverter_brand = sel.inverter.to_string();
    s.battery_brand = sel.battery.to_string();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh() -> (S, F) {
        (m::sample_state(), F::default())
    }

    #[test]
    fn navigate_sets_screen_closes_menu_and_chirps() {
        let (mut s, mut f) = fresh();
        f.menu_open = true;
        navigate(&mut s, &mut f, 5);
        assert_eq!(s.screen, m::Screen::Settings);
        assert!(!f.menu_open);
        assert!(f.chirp);
        assert!(!f.settings_dirty, "navigation is not a settings change");
        // Out-of-range indices fall back to PowerFlow, never panic.
        navigate(&mut s, &mut f, 99);
        assert_eq!(s.screen, m::Screen::PowerFlow);
        navigate(&mut s, &mut f, -1);
        assert_eq!(s.screen, m::Screen::PowerFlow);
    }

    #[test]
    fn theme_and_sound_toggles_persist() {
        let (mut s, mut f) = fresh();
        s.light_theme = false;
        s.eink_theme = true;
        toggle_theme(&mut s, &mut f);
        assert!(s.light_theme && !s.eink_theme);
        assert!(f.settings_dirty);
        let sound = s.sound_on;
        toggle_sound(&mut s, &mut f);
        assert_eq!(s.sound_on, !sound);
    }

    #[test]
    fn dhcp_toggle_resets_edit_buffers_from_saved_values() {
        let (mut s, mut f) = fresh();
        s.net.dhcp = true;
        s.net.ip = [10, 0, 0, 7];
        s.net_edit[0] = "garbage".to_string();
        toggle_dhcp(&mut s, &mut f);
        assert!(!s.net.dhcp);
        assert_eq!(s.net_edit[0], "10.0.0.7");
        assert!(f.settings_dirty);
        // Back to DHCP discards an in-progress edit the same way.
        s.net_edit[0] = "10.0.0.99".to_string();
        toggle_dhcp(&mut s, &mut f);
        assert!(s.net.dhcp);
        assert_eq!(s.net_edit[0], "10.0.0.7");
    }

    #[test]
    fn brand_cycle_advances_and_recovers_from_corrupt_keys() {
        let (mut s, mut f) = fresh();
        let before = s.inverter_brand.clone();
        cycle_inverter_brand(&mut s, &mut f);
        assert_ne!(s.inverter_brand, before);
        assert!(f.settings_dirty);
        // Corrupt stored keys: cycling starts from the reference
        // brand instead of getting stuck on an unknown key.
        s.inverter_brand = "not-a-brand".to_string();
        s.battery_brand = "".to_string();
        cycle_inverter_brand(&mut s, &mut f);
        cycle_battery_brand(&mut s, &mut f);
        let sel = BrandSelection::from_keys(Some(&s.inverter_brand), Some(&s.battery_brand));
        assert_eq!(sel.inverter, s.inverter_brand);
        assert_eq!(sel.battery, s.battery_brand);
    }

    #[test]
    fn brand_cycle_in_demo_reshapes_data_live_untouched() {
        // Demo: cycling ruixu -> sunon12 re-shapes strings/detail rows.
        let (mut s, mut f) = fresh();
        assert!(s.demo_mode);
        demo::tick_demo(&mut s, 120.0);
        assert_eq!(s.strings.iter().flatten().count(), 4);
        cycle_inverter_brand(&mut s, &mut f);
        assert_eq!(s.inverter_brand, "sunon12");
        assert_eq!(s.strings.iter().flatten().count(), 2);
        assert!(s.detail_rows.iter().any(|r| r.label == "Load power"));
        assert!(!s.detail_rows.iter().any(|r| r.label == "Load L1 power"));
        assert!(s.gen_locked);
        // Live: cycling changes only the key; readings are the
        // gateway's to clear/reselect, never demo-shaped.
        let (mut s, mut f) = fresh();
        s.demo_mode = false;
        s.solar_kw = Some(1.23);
        cycle_inverter_brand(&mut s, &mut f);
        assert_eq!(s.inverter_brand, "sunon12");
        assert_eq!(s.solar_kw, Some(1.23));
        assert!(s.detail_rows.is_empty());
    }

    #[test]
    fn keypad_accepts_digits_and_dots_within_rules() {
        let (mut s, mut f) = fresh();
        s.keypad_field = 0;
        s.net_edit[0].clear();
        for k in ["1", "9", "2", ".", "1", "6", "8"] {
            keypad_press(&mut s, &mut f, k);
        }
        assert_eq!(s.net_edit[0], "192.168");
        keypad_press(&mut s, &mut f, "⌫");
        assert_eq!(s.net_edit[0], "192.16");
        // Letters and multi-char keys are ignored.
        keypad_press(&mut s, &mut f, "a");
        keypad_press(&mut s, &mut f, "12");
        assert_eq!(s.net_edit[0], "192.16");
        // No leading double dot, no fourth dot.
        s.net_edit[0] = "1.2.3.".to_string();
        keypad_press(&mut s, &mut f, ".");
        assert_eq!(s.net_edit[0], "1.2.3.");
        s.net_edit[0] = "1.2.3.4".to_string();
        keypad_press(&mut s, &mut f, ".");
        assert_eq!(s.net_edit[0], "1.2.3.4");
        // 15-char cap.
        s.net_edit[0] = "255.255.255.255".to_string();
        keypad_press(&mut s, &mut f, "9");
        assert_eq!(s.net_edit[0], "255.255.255.255");
        keypad_press(&mut s, &mut f, "⌫");
        keypad_press(&mut s, &mut f, "9");
        assert_eq!(s.net_edit[0], "255.255.255.259");
    }

    #[test]
    fn next_and_select_field_commit_valid_ip_only() {
        let (mut s, mut f) = fresh();
        s.keypad_field = 0;
        s.net_edit[0] = "10.1.2.3".to_string();
        next_field(&mut s, &mut f);
        assert_eq!(s.net.ip, [10, 1, 2, 3]);
        assert_eq!(s.keypad_field, 1);
        assert!(f.settings_dirty);
        // Invalid input is ignored, buffer keeps showing it.
        let mask = s.net.mask;
        s.net_edit[1] = "999.1.1.1".to_string();
        f.settings_dirty = false;
        select_field(&mut s, &mut f, 3);
        assert_eq!(s.net.mask, mask);
        assert_eq!(s.net_edit[1], "999.1.1.1");
        assert_eq!(s.keypad_field, 3);
        // Field index clamps; next wraps.
        select_field(&mut s, &mut f, 99);
        assert_eq!(s.keypad_field, 3);
        next_field(&mut s, &mut f);
        assert_eq!(s.keypad_field, 0);
    }

    #[test]
    fn generator_sliders_clamp_and_keep_gap() {
        let (mut s, mut f) = fresh();
        set_start_soc(&mut s, &mut f, 5);
        assert_eq!(s.gen.start_soc, 10);
        set_start_soc(&mut s, &mut f, 99);
        assert_eq!(s.gen.start_soc, 50);
        set_stop_soc(&mut s, &mut f, 10);
        assert!(s.gen.stop_soc >= 60);
        assert!(s.gen.stop_soc - s.gen.start_soc >= 20);
        set_stop_soc(&mut s, &mut f, 500);
        assert_eq!(s.gen.stop_soc, 100);
        set_min_run(&mut s, &mut f, 0);
        assert_eq!(s.gen.min_run_h, 1);
        set_min_run(&mut s, &mut f, 99);
        assert_eq!(s.gen.min_run_h, 4);
        assert!(f.settings_dirty);
        assert!(!f.chirp, "sliders do not chirp");
    }

    #[test]
    fn generator_taps_only_raise_request_flags() {
        let (mut s, mut f) = fresh();
        // Even with a live-looking link, the action itself has no
        // write path — it only flags a request for the safety gate.
        s.modbus_link_live = true;
        s.mark_all_live();
        gen_start(&mut s, &mut f);
        assert!(f.gen_start && !f.gen_stop);
        gen_stop(&mut s, &mut f);
        assert!(f.gen_stop);
        // And the gate itself still refuses while unverified.
        assert!(
            m::safety::authorize_gen_command(m::safety::GenCommand::Start, true, false).is_err()
        );
    }

    #[test]
    fn crow_drawer_reaches_every_screen_and_closes() {
        let (mut s, mut f) = fresh();
        for (idx, want) in [
            (0, m::CrowScreen::Flow),
            (1, m::CrowScreen::Charging),
            (2, m::CrowScreen::Battery),
            (3, m::CrowScreen::History),
            (4, m::CrowScreen::Generator),
            (5, m::CrowScreen::Inverter),
        ] {
            s.crow_drawer_open = true;
            crow_navigate(&mut s, &mut f, idx);
            assert_eq!(s.crow_screen, want);
            assert!(!s.crow_drawer_open, "drawer closes on navigate");
        }
        crow_navigate(&mut s, &mut f, 42);
        assert_eq!(s.crow_screen, m::CrowScreen::Flow);
        crow_toggle_drawer(&mut s, &mut f);
        assert!(s.crow_drawer_open);
        crow_toggle_drawer(&mut s, &mut f);
        assert!(!s.crow_drawer_open);
        assert!(!f.settings_dirty, "drawer navigation is not persisted");
    }

    #[test]
    fn crow_theme_page_and_mode() {
        let (mut s, mut f) = fresh();
        crow_set_theme(&mut s, &mut f, 0);
        assert!(s.light_theme && !s.eink_theme);
        crow_set_theme(&mut s, &mut f, 1);
        assert!(!s.light_theme && !s.eink_theme);
        crow_set_theme(&mut s, &mut f, 2);
        assert!(s.eink_theme);
        crow_set_theme(&mut s, &mut f, 9);
        assert!(s.eink_theme, "unknown theme index changes nothing");
        crow_battery_page(&mut s, &mut f, 7);
        assert_eq!(s.crow_battery_page, 1);
        crow_battery_page(&mut s, &mut f, -3);
        assert_eq!(s.crow_battery_page, 0);
        s.crow_drawer_open = true;
        crow_set_mode(&mut s, &mut f, false);
        assert!(!s.crow_mode && !s.crow_drawer_open);
    }

    #[test]
    fn crow_open_mqtt_lands_on_classic_mqtt_tab() {
        let (mut s, mut f) = fresh();
        s.crow_mode = true;
        s.crow_drawer_open = true;
        crow_open_mqtt(&mut s, &mut f);
        assert!(!s.crow_mode);
        assert!(!s.crow_drawer_open);
        assert_eq!(s.screen, m::Screen::Settings);
        assert_eq!(s.settings_tab, 2);
    }

    #[test]
    fn settings_tab_switch_cancels_both_editors() {
        let (mut s, mut f) = fresh();
        s.mqtt.enabled = true;
        s.mqtt.begin_edit(0);
        s.ota.begin_edit();
        assert!(s.mqtt.editing && s.ota.editing);
        settings_tab_select(&mut s, &mut f, 3);
        assert_eq!(s.settings_tab, 3);
        assert!(!s.mqtt.editing);
        assert!(!s.ota.editing);
        settings_tab_select(&mut s, &mut f, 99);
        assert_eq!(s.settings_tab, 3);
        settings_tab_select(&mut s, &mut f, -1);
        assert_eq!(s.settings_tab, 0);
    }

    #[test]
    fn mqtt_toggle_off_cancels_edit_and_persists() {
        let (mut s, mut f) = fresh();
        s.mqtt.enabled = true;
        s.mqtt.begin_edit(0);
        mqtt_toggle(&mut s, &mut f);
        assert!(!s.mqtt.enabled);
        assert!(!s.mqtt.editing);
        assert!(f.settings_dirty);
        mqtt_toggle(&mut s, &mut f);
        assert!(s.mqtt.enabled);
    }

    #[test]
    fn mqtt_edit_flow_commits_through_actions() {
        let (mut s, mut f) = fresh();
        s.mqtt.enabled = true;
        mqtt_select_field(&mut s, &mut f, 0);
        assert!(s.mqtt.editing);
        assert_eq!(s.mqtt.field, 0);
        s.mqtt.edit[0].clear();
        for k in ["p", "i", ".", "l", "a", "n"] {
            mqtt_key(&mut s, &mut f, k);
        }
        mqtt_done(&mut s, &mut f);
        assert_eq!(s.mqtt.host, "pi.lan");
        assert!(!s.mqtt.editing);
        assert!(f.settings_dirty);
        // Field index clamps into the six editor fields.
        mqtt_select_field(&mut s, &mut f, 99);
        assert_eq!(s.mqtt.field, 5);
        mqtt_cancel(&mut s, &mut f);
        assert!(!s.mqtt.editing);
    }

    #[test]
    fn mqtt_keyboard_layers_are_exclusive() {
        let (mut s, mut f) = fresh();
        mqtt_toggle_symbols(&mut s, &mut f);
        assert!(s.mqtt.symbols && !s.mqtt.shift);
        mqtt_toggle_shift(&mut s, &mut f);
        assert!(s.mqtt.shift && !s.mqtt.symbols);
        mqtt_toggle_shift(&mut s, &mut f);
        assert!(!s.mqtt.shift);
        let shown = s.mqtt.show_password;
        mqtt_toggle_show_pass(&mut s, &mut f);
        assert_eq!(s.mqtt.show_password, !shown);
    }

    #[test]
    fn ota_host_edit_commit_flags_change() {
        let (mut s, mut f) = fresh();
        s.ota.host = "old.lan".to_string();
        ota_select_host(&mut s, &mut f);
        assert!(s.ota.editing);
        s.ota.edit = "daemon.lan".to_string();
        ota_done(&mut s, &mut f);
        assert_eq!(s.ota.host, "daemon.lan");
        assert!(!s.ota.editing);
        assert!(f.settings_dirty);
        assert!(f.ota_host_changed, "prior check results are invalidated");
    }

    #[test]
    fn ota_host_edit_invalid_or_cancelled_changes_nothing() {
        let (mut s, mut f) = fresh();
        s.ota.host = "daemon.lan".to_string();
        ota_select_host(&mut s, &mut f);
        s.ota.edit = "not a host!".to_string();
        ota_done(&mut s, &mut f);
        assert_eq!(s.ota.host, "daemon.lan");
        assert!(s.ota.editing, "invalid host stays in the editor");
        assert!(!s.ota.error.is_empty());
        assert!(!f.ota_host_changed);
        assert!(!f.settings_dirty);
        ota_cancel(&mut s, &mut f);
        assert!(!s.ota.editing);
        assert_eq!(s.ota.edit, "daemon.lan");
    }

    #[test]
    fn ota_check_and_install_only_raise_flags() {
        let (mut s, mut f) = fresh();
        s.ota.begin_edit();
        ota_check(&mut s, &mut f);
        assert!(f.ota_check);
        assert!(!s.ota.editing, "CHECK closes the host editor first");
        // No state change: a check that may not run is refused by
        // the state machine, not by silently doing something here.
        let status = s.ota.status.clone();
        ota_install(&mut s, &mut f);
        assert!(f.ota_install);
        assert_eq!(s.ota.status, status);
        assert!(
            !s.ota.status.can_install() || status.can_install(),
            "INSTALL flag never makes an unverified state installable"
        );
    }

    #[test]
    fn stored_settings_apply_over_defaults() {
        let mut s = m::SystemState::empty();
        let stored = StoredSettings {
            light: Some(1),
            eink: Some(0),
            sound: Some(0),
            start_soc: Some(25),
            stop_soc: Some(85),
            min_run: Some(2),
            inverter_brand: Some("ruixu".to_string()),
            battery_brand: Some("ruixu".to_string()),
        };
        apply_stored_settings(&mut s, &stored);
        assert!(s.light_theme && !s.eink_theme && !s.sound_on);
        assert_eq!(s.gen.start_soc, 25);
        assert_eq!(s.gen.stop_soc, 85);
        assert_eq!(s.gen.min_run_h, 2);
    }

    #[test]
    fn stored_settings_corrupt_values_fail_safe() {
        let mut s = m::SystemState::empty();
        let stored = StoredSettings {
            light: Some(255),
            eink: Some(255),
            sound: Some(255),
            start_soc: Some(255),
            stop_soc: Some(0),
            min_run: Some(255),
            inverter_brand: Some("\u{0}garbage".to_string()),
            battery_brand: Some("removed-brand".to_string()),
        };
        apply_stored_settings(&mut s, &stored);
        assert!((10..=50).contains(&s.gen.start_soc));
        assert!((60..=100).contains(&s.gen.stop_soc));
        assert!(s.gen.stop_soc - s.gen.start_soc >= 20);
        assert!((1..=4).contains(&s.gen.min_run_h));
        // Unknown brands fall back to the reference pick.
        assert_eq!(s.inverter_brand, "ruixu");
        assert_eq!(s.battery_brand, "ruixu");
        // Absent keys leave defaults untouched.
        let mut s2 = m::SystemState::empty();
        let before = (s2.light_theme, s2.gen.start_soc, s2.inverter_brand.clone());
        apply_stored_settings(&mut s2, &StoredSettings::default());
        assert_eq!(
            (s2.light_theme, s2.gen.start_soc, s2.inverter_brand.clone()),
            before
        );
    }
}
