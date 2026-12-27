//! Shared system model for the OpenSolarPi ESP32 light monitor.
//!
//! Dependency-free (`core` only) so the firmware, the desktop simulator and
//! tests all share one definition of the system state, the sample data and
//! the chart paths. The UI (`.slint`) only ever displays what this model
//! hands it; the firmware fills it from Modbus, the simulator from
//! `sample_state()`.
//!
//! Staleness rule (PLAN.md §4): every reading domain carries the monotonic
//! timestamp (ms since boot) of its last valid Modbus poll. A reading is
//! stale when its domain has never polled or its last poll is older than
//! `STALE_AFTER_MS`; the UI must show "—", never a frozen number presented
//! as live. `demo_mode` is the only exception: it shows sample data, and
//! the UI labels the whole screen "SAMPLE DATA" — the simulator and the
//! firmware's first-flash demo keep the timestamps fresh on purpose, so
//! the demo never goes stale.

pub mod ota;
pub mod safety;

pub const SCREEN_W_LARGE: u16 = 1280;
pub const SCREEN_H_LARGE: u16 = 800;
pub const SCREEN_W_SMALL: u16 = 640;
pub const SCREEN_H_SMALL: u16 = 480;
/// Mid tier (800x600): compact title bar + compact settings card.
pub const SCREEN_W_MID: u16 = 800;
pub const SCREEN_H_MID: u16 = 600;

pub const PACK_COUNT: usize = 10;
pub const STRING_COUNT: usize = 4;

/// Nominal bank voltage (V) — the rack caption beside the SOC %.
pub const NOMINAL_V: f32 = 51.2;
/// Centre of the pack-mini deviation tracks (V). The minis are centred on
/// the typical pack voltage, 53.0 V — NOT the 51.2 V rack nominal. A pack
/// exactly at 53.0 V sits on nominal; 0.1 V of deviation fills 10% of the
/// track (preview: 0.4 V under -> 40% bar from 10% to centre).
pub const PACK_MINI_CENTRE_V: f32 = 53.0;
/// |deviation| below this (V) counts as on nominal in the minis.
pub const PACK_MINI_NOMINAL_TOL_V: f32 = 0.1;
/// Bank capacity (kWh): 10 × RX-LFP48100 × 5.12 kWh.
pub const BANK_KWH: f32 = 51.2;
// Inverter rating (kW) lives in the brand module now:
// `open_solar_esp32_common::inverters::ruixu::RATING_KW`.
// (The model crate stays dependency-free, so it cannot own it.)

/// How far a pack voltage may sit from the mini-track centre before it is
/// flagged under (yellow, left) or over (red, right). Kept for reference;
/// the minis use PACK_MINI_NOMINAL_TOL_V (0.1 V) around 53.0 V.
pub const PACK_NOMINAL_TOL_V: f32 = 0.3;

/// Staleness threshold (PLAN.md §4): a reading domain is stale when its
/// last valid poll is older than this (5 s for a 1 s Modbus poll loop).
pub const STALE_AFTER_MS: u64 = 5_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    PowerFlow,
    Battery,
    Solar,
    Generator,
    HomeLoad,
    Settings,
}

impl Screen {
    pub fn index(self) -> i32 {
        match self {
            Screen::PowerFlow => 0,
            Screen::Battery => 1,
            Screen::Solar => 2,
            Screen::Generator => 3,
            Screen::HomeLoad => 4,
            Screen::Settings => 5,
        }
    }
    pub fn from_index(i: i32) -> Screen {
        match i {
            1 => Screen::Battery,
            2 => Screen::Solar,
            3 => Screen::Generator,
            4 => Screen::HomeLoad,
            5 => Screen::Settings,
            _ => Screen::PowerFlow,
        }
    }
}

/// Clean-room UI screens (the Crow UI, default UI of the Slint port).
/// Navigation is hamburger-drawer only — no bottom tab bar on
/// embedded panels (Kiel, Dec 11/12; the bottom bar is mobile-web
/// only). Charging is also reached from the Flow battery card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrowScreen {
    Flow,
    Charging,
    Battery,
    History,
    Generator,
    /// Inverter detail: every decoded register as a labelled row
    /// (readings + read-only settings), paged. Drawer-only.
    Inverter,
}

impl CrowScreen {
    pub fn index(self) -> i32 {
        match self {
            CrowScreen::Flow => 0,
            CrowScreen::Charging => 1,
            CrowScreen::Battery => 2,
            CrowScreen::History => 3,
            CrowScreen::Generator => 4,
            CrowScreen::Inverter => 5,
        }
    }
    pub fn from_index(i: i32) -> CrowScreen {
        match i {
            1 => CrowScreen::Charging,
            2 => CrowScreen::Battery,
            3 => CrowScreen::History,
            4 => CrowScreen::Generator,
            5 => CrowScreen::Inverter,
            _ => CrowScreen::Flow,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pack {
    pub soc: f32,    // percent
    pub volts: f32,  // V
    pub temp_c: f32, // °C
    pub cycles: u32,
}

impl Pack {
    /// Volts off the mini-track centre (53.0 V), clamped to the half-track.
    pub fn deviation_v(self) -> f32 {
        (self.volts - PACK_MINI_CENTRE_V).clamp(-0.5, 0.5)
    }
    /// -1 under nominal, 0 nominal, +1 over nominal (mini-track sense).
    pub fn deviation(self) -> i8 {
        let d = self.deviation_v();
        if d < -PACK_MINI_NOMINAL_TOL_V {
            -1
        } else if d > PACK_MINI_NOMINAL_TOL_V {
            1
        } else {
            0
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PvString {
    pub kw: f32,
    pub volts: f32,
    pub amps: f32,
    pub mppt: u8, // 1 or 2
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NetworkSettings {
    pub dhcp: bool,
    pub ip: [u8; 4],
    pub mask: [u8; 4],
    pub gateway: [u8; 4],
    pub dns: [u8; 4],
}

impl Default for NetworkSettings {
    fn default() -> Self {
        Self {
            dhcp: true,
            ip: [192, 168, 1, 50],
            mask: [255, 255, 255, 0],
            gateway: [192, 168, 1, 1],
            dns: [192, 168, 1, 1],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GeneratorSettings {
    pub auto_start: bool,
    pub start_soc: u8, // 10..=50, default 30
    pub stop_soc: u8,  // 60..=100, default 90
    pub min_run_h: u8, // 1..=4 whole hours, default 1
}

impl Default for GeneratorSettings {
    fn default() -> Self {
        Self {
            auto_start: true,
            start_soc: 30,
            stop_soc: 90,
            min_run_h: 1,
        }
    }
}

impl GeneratorSettings {
    /// Keep at least a 20% gap between start and stop (preview behaviour).
    pub fn clamp(&mut self) {
        self.start_soc = self.start_soc.clamp(10, 50);
        self.stop_soc = self.stop_soc.clamp(60, 100);
        if self.stop_soc - self.start_soc < 20 {
            if self.start_soc + 20 <= 100 {
                self.stop_soc = self.start_soc + 20;
            } else {
                self.start_soc = self.stop_soc - 20;
            }
        }
        self.min_run_h = self.min_run_h.clamp(1, 4);
    }
}

/// Topic-safe MQTT segment: lowercase letters, digits, `-`, `_`, 1-32
/// chars. Shared by the settings UI validation here and the client
/// validation in `common::mqtt` (wildcards/`/` would corrupt topics).
pub fn valid_mqtt_segment(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

/// MQTT settings as the settings screen edits them (firmware persists
/// these to NVS: mqtt_en/host/port/user/pass/id/pfx). Saved values and
/// the on-screen edit buffers are separate, like `net`/`net_edit`:
/// typing changes `edit`, DONE validates and commits, CANCEL restores.
/// `status`/`daemon` mirror the client thread's atomics (0 off/unknown,
/// 1 connecting/online, 2 connected/offline — see common::mqtt).
#[derive(Clone, Debug, PartialEq)]
pub struct MqttPanelSettings {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub panel_id: String,
    pub prefix: String,
    /// Edit buffers: 0 host, 1 port, 2 user, 3 pass, 4 id, 5 prefix.
    pub edit: [String; 6],
    pub editing: bool,
    pub field: u8,
    pub show_password: bool,
    /// Keyboard layers for user/pass: shift = uppercase, symbols =
    /// punctuation. Other fields stay on their restricted charset.
    pub shift: bool,
    pub symbols: bool,
    /// Validation message shown in the edit card; empty = none.
    pub error: String,
    pub status: u8,
    pub daemon: u8,
}

impl Default for MqttPanelSettings {
    fn default() -> Self {
        let mut m = Self {
            enabled: false,
            host: String::new(),
            port: 1883,
            username: String::new(),
            password: String::new(),
            panel_id: "panel".to_string(),
            prefix: "opensolar".to_string(),
            edit: Default::default(),
            editing: false,
            field: 0,
            show_password: false,
            shift: false,
            symbols: false,
            error: String::new(),
            status: 0,
            daemon: 0,
        };
        m.sync_edit();
        m
    }
}

impl MqttPanelSettings {
    pub const FIELD_LABELS: [&'static str; 6] = [
        "BROKER HOST",
        "PORT",
        "USERNAME",
        "PASSWORD",
        "PANEL ID",
        "TOPIC PREFIX",
    ];

    /// Edit buffers mirror the saved values.
    pub fn sync_edit(&mut self) {
        self.edit = [
            self.host.clone(),
            self.port.to_string(),
            self.username.clone(),
            self.password.clone(),
            self.panel_id.clone(),
            self.prefix.clone(),
        ];
    }

    pub fn begin_edit(&mut self, field: u8) {
        if !self.enabled {
            return;
        }
        self.sync_edit();
        self.field = field.min(5);
        self.editing = true;
        self.shift = false;
        self.symbols = false;
        self.error.clear();
    }

    pub fn cancel_edit(&mut self) {
        self.sync_edit();
        self.editing = false;
        self.show_password = false;
        self.error.clear();
    }

    /// One keyboard tap. Charset is per-field: host lowercase/digits/
    /// `.-`, port digits, id/prefix `[a-z0-9_-]`, user/pass any
    /// printable ASCII the layers offer. Length caps match the NVS
    /// read buffers (63) and the topic-segment limit (32).
    pub fn key_press(&mut self, key: &str) {
        if !self.editing {
            return;
        }
        let field = self.field as usize;
        if key == "\u{232b}" {
            self.edit[field].pop();
            return;
        }
        let mut chars = key.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return;
        };
        let cap = match field {
            1 => 5,
            4 | 5 => 32,
            _ => 63,
        };
        if self.edit[field].len() >= cap {
            return;
        }
        let ok = match field {
            0 => c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-',
            1 => c.is_ascii_digit(),
            4 | 5 => c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_',
            // Space included (like Wi-Fi): MQTT passwords may contain it,
            // and every panel keyboard offers a SPACE key.
            _ => c.is_ascii_graphic() || c == ' ',
        };
        if ok {
            self.edit[field].push(c);
            self.error.clear();
        }
    }

    /// Validate the edit buffers as a whole. On success returns the
    /// port (empty port = the 1883 default). Host is required only
    /// while publishing is on, so a half-configured panel can still
    /// save with the toggle off.
    fn validate_edit(&self) -> Result<u16, (u8, &'static str)> {
        let host = self.edit[0].trim();
        if self.enabled && host.is_empty() {
            return Err((0, "Broker host is required while publishing is on."));
        }
        if host.len() > 63
            || !host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
            || host.starts_with(['.', '-'])
            || host.ends_with(['.', '-'])
            || host.contains("..")
        {
            return Err((0, "Host must be an IP address or hostname."));
        }
        let port = if self.edit[1].is_empty() {
            1883
        } else {
            match self.edit[1].parse::<u32>() {
                Ok(p) if (1..=65535).contains(&p) => p as u16,
                _ => return Err((1, "Port must be 1-65535 (1883 is the default).")),
            }
        };
        if !valid_mqtt_segment(&self.edit[4]) {
            return Err((4, "Panel ID must be lowercase letters, digits, - or _."));
        }
        if !valid_mqtt_segment(&self.edit[5]) {
            return Err((5, "Topic prefix must be lowercase letters, digits, - or _."));
        }
        Ok(port)
    }

    /// DONE: validate everything, commit, leave the editor. Invalid
    /// input stays in the editor on the offending field with `error`
    /// set — nothing is saved.
    pub fn commit_edit(&mut self) -> bool {
        match self.validate_edit() {
            Ok(port) => {
                self.host = self.edit[0].trim().to_string();
                self.port = port;
                self.username = self.edit[2].clone();
                self.password = self.edit[3].clone();
                self.panel_id = self.edit[4].clone();
                self.prefix = self.edit[5].clone();
                self.sync_edit();
                self.editing = false;
                self.show_password = false;
                self.error.clear();
                true
            }
            Err((field, msg)) => {
                self.field = field;
                self.error = msg.to_string();
                false
            }
        }
    }

    /// NEXT FIELD: advance, wrapping past the last field into DONE.
    pub fn next_field(&mut self) {
        if self.field >= 5 {
            self.commit_edit();
        } else {
            self.field += 1;
            self.shift = false;
            self.symbols = false;
            self.error.clear();
        }
    }

    /// Masked password for display: fixed width, never leaks length.
    pub fn password_display(&self) -> String {
        if self.password.is_empty() {
            String::new()
        } else if self.show_password {
            self.password.clone()
        } else {
            "********".to_string()
        }
    }

    /// Status-pill text: connection state, plus daemon availability
    /// when known.
    pub fn status_text(&self) -> String {
        if !self.enabled {
            return "Off".to_string();
        }
        let base = match self.status {
            2 => "Connected",
            1 => "Connecting",
            _ => "Not started",
        };
        match self.daemon {
            1 => format!("{base} \u{b7} daemon online"),
            2 => format!("{base} \u{b7} daemon offline"),
            _ => base.to_string(),
        }
    }
}

/// Wi-Fi station settings as the settings screen edits them (firmware
/// persists these to NVS: wifi_en/ssid/pass). Station only — there is
/// deliberately no access-point mode anywhere in the panels (the P4
/// variants are Ethernet-only and never show this editor; the S3
/// CrowPanel joins the house network as a client). Saved values and
/// the on-screen edit buffers are separate, like `mqtt`: typing
/// changes `edit`, DONE validates and commits, CANCEL restores.
/// `status` mirrors the Wi-Fi thread's atomic (0 off, 1 connecting,
/// 2 connected — see common::wifi).
#[derive(Clone, Debug, PartialEq)]
pub struct WifiPanelSettings {
    pub enabled: bool,
    pub ssid: String,
    pub password: String,
    /// Edit buffers: 0 ssid, 1 password.
    pub edit: [String; 2],
    pub editing: bool,
    pub field: u8,
    pub show_password: bool,
    /// Keyboard layers: shift = uppercase, symbols = punctuation.
    pub shift: bool,
    pub symbols: bool,
    /// Validation message shown in the edit card; empty = none.
    pub error: String,
    pub status: u8,
}

impl Default for WifiPanelSettings {
    fn default() -> Self {
        let mut w = Self {
            enabled: false,
            ssid: String::new(),
            password: String::new(),
            edit: Default::default(),
            editing: false,
            field: 0,
            show_password: false,
            shift: false,
            symbols: false,
            error: String::new(),
            status: 0,
        };
        w.sync_edit();
        w
    }
}

impl WifiPanelSettings {
    pub const FIELD_LABELS: [&'static str; 2] = ["NETWORK (SSID)", "PASSWORD"];

    /// Edit buffers mirror the saved values.
    pub fn sync_edit(&mut self) {
        self.edit = [self.ssid.clone(), self.password.clone()];
    }

    pub fn begin_edit(&mut self, field: u8) {
        if !self.enabled {
            return;
        }
        self.sync_edit();
        self.field = field.min(1);
        self.editing = true;
        self.shift = false;
        self.symbols = false;
        self.error.clear();
    }

    pub fn cancel_edit(&mut self) {
        self.sync_edit();
        self.editing = false;
        self.show_password = false;
        self.error.clear();
    }

    /// One keyboard tap. Both fields take printable ASCII (space
    /// included — SSIDs and passphrases may contain it); caps are the
    /// 802.11 limits: SSID 32, WPA passphrase 63.
    pub fn key_press(&mut self, key: &str) {
        if !self.editing {
            return;
        }
        let field = self.field as usize;
        if key == "\u{232b}" {
            self.edit[field].pop();
            return;
        }
        let mut chars = key.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return;
        };
        let cap = if field == 0 { 32 } else { 63 };
        if self.edit[field].len() >= cap {
            return;
        }
        if c.is_ascii_graphic() || c == ' ' {
            self.edit[field].push(c);
            self.error.clear();
        }
    }

    /// Validate the edit buffers as a whole. The SSID is required
    /// only while Wi-Fi is on, so a half-configured panel can still
    /// save with the toggle off; its format (<= 32 printable ASCII)
    /// is always checked. An empty password means an open network;
    /// a non-empty one must be a valid WPA passphrase (8-63
    /// printable ASCII). SSID/password are never trimmed — spaces
    /// can be significant in both.
    fn validate_edit(&self) -> Result<(), (u8, &'static str)> {
        let ssid = &self.edit[0];
        if self.enabled && ssid.is_empty() {
            return Err((0, "Network name (SSID) is required while Wi-Fi is on."));
        }
        if ssid.len() > 32 || !ssid.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
            return Err((0, "SSID must be at most 32 printable characters."));
        }
        let password = &self.edit[1];
        if !password.is_empty()
            && (!(8..=63).contains(&password.len())
                || !password.bytes().all(|b| (0x20..=0x7e).contains(&b)))
        {
            return Err((
                1,
                "Password must be 8-63 characters, or empty for an open network.",
            ));
        }
        Ok(())
    }

    /// DONE: validate everything, commit, leave the editor. Invalid
    /// input stays in the editor on the offending field with `error`
    /// set — nothing is saved.
    pub fn commit_edit(&mut self) -> bool {
        match self.validate_edit() {
            Ok(()) => {
                self.ssid = self.edit[0].clone();
                self.password = self.edit[1].clone();
                self.sync_edit();
                self.editing = false;
                self.show_password = false;
                self.error.clear();
                true
            }
            Err((field, msg)) => {
                self.field = field;
                self.error = msg.to_string();
                false
            }
        }
    }

    /// NEXT FIELD: advance, wrapping past the last field into DONE.
    pub fn next_field(&mut self) {
        if self.field >= 1 {
            self.commit_edit();
        } else {
            self.field += 1;
            self.shift = false;
            self.symbols = false;
            self.error.clear();
        }
    }

    /// Masked password for display: fixed width, never leaks length.
    /// Empty (open network) displays as empty.
    pub fn password_display(&self) -> String {
        if self.password.is_empty() {
            String::new()
        } else if self.show_password {
            self.password.clone()
        } else {
            "********".to_string()
        }
    }

    /// Status-pill text.
    pub fn status_text(&self) -> String {
        if !self.enabled {
            return "Off".to_string();
        }
        match self.status {
            2 => "Connected".to_string(),
            1 => "Connecting".to_string(),
            _ => "Not started".to_string(),
        }
    }
}

/// The whole system, as the UI sees it.
/// `PartialEq` lets the firmware push to the UI only when something
/// visible changed (change-driven `push_state` in `main.rs`); all fields
/// are plain comparable values, and a NaN reading would simply compare
/// unequal and push every time — safe, never stale.
/// One labelled detail reading for the Inverter detail screen:
/// register name + formatted value with unit, or "—" when the
/// register has not answered. Built by the gateway from the brand's
/// generated register table, so every polled reading/setting has a
/// display slot without hand-placing each one.
#[derive(Clone, Debug, PartialEq)]
pub struct DetailRow {
    pub label: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SystemState {
    pub screen: Screen,
    /// Clean-room UI (the default UI of the Slint port): navigation
    /// state for the Crow screens. Session-only like `screen` — the
    /// port boots into the Crow UI (crow_mode = true) every time.
    pub crow_mode: bool,
    pub crow_screen: CrowScreen,
    pub crow_drawer_open: bool,
    /// Battery detail page: 0 = packs 1-5, 1 = packs 6-10.
    pub crow_battery_page: u8,
    /// E-ink theme (the third Crow theme). Crow theme = E-ink when
    /// this is set, else Light/Dark from `light_theme`. Persisted
    /// to NVS alongside `light_theme` by the firmware.
    pub eink_theme: bool,
    /// true at 640x480 (essentials-only layout, charts dropped).
    pub small_layout: bool,
    /// true at 800x600 (mid tier: compact title bar + settings).
    pub compact_layout: bool,
    /// Settings section tab: 0 devices, 1 network, 2 MQTT, 3 update.
    pub settings_tab: u8,
    /// MQTT broker settings + editor state (settings screen).
    pub mqtt: MqttPanelSettings,
    /// Wi-Fi station settings + editor state (settings screen).
    /// Only the S3 CrowPanel has a radio; the P4 variants leave this
    /// at its default and never display it (Ethernet-only).
    pub wifi: WifiPanelSettings,
    /// OTA update settings + status (settings screen, OTA.md).
    pub ota: ota::OtaPanelSettings,
    /// Sample data on screen, labelled "SAMPLE DATA". True in the simulator
    /// and on first flash (Phase 2); false once live Modbus data flows.
    pub demo_mode: bool,
    pub light_theme: bool,
    pub sound_on: bool,
    /// 24-hour clock, "HH:MM".
    pub clock_hhmm: String,
    pub cpu_pct: u8,
    /// ESP32-P4 die temperature, °C (internal temp sensor). Used by the
    /// AGC title-bar readout; slint does not display it (Dec 8, 2026).
    pub cpu_temp_c: Option<f32>,
    /// Grid pylon status only (never a toggle): true = grid voltage present.
    pub grid_on: bool,

    // --- readings: None = stale, UI shows "—" ---
    pub solar_kw: Option<f32>,
    pub solar_today_kwh: Option<f32>,
    pub strings: [Option<PvString>; STRING_COUNT],
    pub batt_soc: Option<f32>, // percent
    pub batt_v: Option<f32>,   // live bus voltage, V
    pub batt_kw: Option<f32>,  // + charging / - discharging, kW
    pub batt_kwh: Option<f32>, // stored energy, kWh
    pub packs: [Option<Pack>; PACK_COUNT],
    pub load_kw: Option<f32>,
    pub load_today_kwh: Option<f32>,
    pub load_peak_kw: Option<f32>,
    pub load_avg_kw: Option<f32>,
    pub load_curve: Option<Vec<f32>>, // 288 samples, one per 5 min, kW
    pub gen_kw: Option<f32>,
    pub gen_v: Option<f32>,
    pub gen_runtime_h: u32,
    pub gen_starts: u32,
    pub gen_last_run: String, // e.g. "6 days ago"
    pub gen_last_run_h: u32,  // duration of last run, minutes
    pub ac_v: Option<f32>,
    pub ac_hz: Option<f32>,
    pub inv_temp_c: Option<f32>,
    /// Grid power, kW (+ importing / - exporting).
    pub grid_kw: Option<f32>,
    /// Inverter fault code (0 = none), where the map reports one.
    pub fault_code: Option<u32>,
    /// Every decoded inverter register, labelled (detail screen).
    pub detail_rows: Vec<DetailRow>,
    /// Detail screen page (paging, not shrink-to-fit).
    pub detail_page: u8,

    // --- generator control (PLAN.md §7) ---
    /// true until a live Modbus scan verifies the link AND the register
    /// mapping is recorded in the repo and put into firmware. While locked,
    /// Start/Stop are disabled and auto-start stays a display-only setting.
    /// Recomputed by housekeeping from `safety::evaluate_gen_lock` — never
    /// set directly by the UI.
    pub gen_locked: bool,
    pub gen: GeneratorSettings,

    // --- staleness (PLAN.md §4) ---
    /// Monotonic ms since boot. Housekeeping refreshes this every second;
    /// the simulator sets it per render.
    pub now_ms: u64,
    /// Monotonic ms of the last valid inverter-channel (RX-12K) poll.
    /// `None` = never received. Inverter-domain readings (solar, strings,
    /// load, generator, AC) are stale past `STALE_AFTER_MS`.
    pub inverter_ts_ms: Option<u64>,
    /// Monotonic ms of the last valid pack-bus poll. `None` = never
    /// received. Pack-domain readings (bank, packs) are stale past
    /// `STALE_AFTER_MS`.
    pub packs_ts_ms: Option<u64>,
    /// True while an RS485 channel is actively communicating without
    /// errors. Drives the fail-safe generator re-lock (PLAN.md §7).
    pub modbus_link_live: bool,

    // --- brand selection (settings picker) ---
    /// Selected inverter brand registry key (e.g. "ruixu"). The
    /// common crate's `selection` module owns validation/cycling;
    /// the model just carries the keys so every renderer can show
    /// the pick. Persisted to NVS by the firmware.
    pub inverter_brand: String,
    /// Selected battery brand registry key (e.g. "ruixu").
    pub battery_brand: String,

    // --- network ---
    pub net: NetworkSettings,
    /// On-screen keypad edit buffers for the static fields (display only).
    /// Mirror the saved values while DHCP is on; hold the in-progress edit
    /// while it is off. Parsed back into `net` on save.
    pub net_edit: [String; 4],
    /// Which static field the keypad is editing (0 ip, 1 mask, 2 gateway, 3 dns).
    pub keypad_field: u8,
    pub current_ip: Option<[u8; 4]>,
    pub link_up: bool,
}

impl SystemState {
    /// Generator status line: "Running" while it produces power, else "Standby".
    pub fn gen_status(&self) -> String {
        match self.gen_kw {
            Some(kw) if kw > 0.05 => "Running".to_string(),
            _ => "Standby".to_string(),
        }
    }
    /// Last-run duration as "1 h 24 min".
    pub fn gen_last_run_h_text(&self) -> String {
        fmt_h_min(self.gen_last_run_h)
    }

    /// True when the inverter-domain readings are missing or older than
    /// `STALE_AFTER_MS` (PLAN.md §4). Callers must render "—" for them.
    pub fn inverter_is_stale(&self) -> bool {
        match self.inverter_ts_ms {
            None => true,
            Some(ts) => self.now_ms.saturating_sub(ts) > STALE_AFTER_MS,
        }
    }

    /// True when the pack-domain readings are missing or older than
    /// `STALE_AFTER_MS`.
    pub fn packs_is_stale(&self) -> bool {
        match self.packs_ts_ms {
            None => true,
            Some(ts) => self.now_ms.saturating_sub(ts) > STALE_AFTER_MS,
        }
    }

    /// True when any live reading domain is stale.
    pub fn any_stale(&self) -> bool {
        self.inverter_is_stale() || self.packs_is_stale()
    }

    /// A copy with every stale reading domain nulled out (PLAN.md §4):
    /// inverter-domain readings when the inverter poll is stale, pack-
    /// domain readings when the pack poll is stale. Renderers show
    /// "—" / "--" for the nulled values instead of a frozen number
    /// presented as live. Fresh domains pass through untouched, and
    /// demo data is never stale (the demo keeps its timestamps fresh),
    /// so this is a no-op for the simulator. Settings, navigation,
    /// counters, clock and CPU are not live readings and are never
    /// nulled. The gateway's `apply_to_state` is the only writer of
    /// live readings in firmware; this is the readers' side of the
    /// same rule.
    pub fn gated_for_display(&self) -> Self {
        let mut g = self.clone();
        if self.inverter_is_stale() {
            g.solar_kw = None;
            g.solar_today_kwh = None;
            g.strings = [None; STRING_COUNT];
            g.load_kw = None;
            g.load_today_kwh = None;
            g.load_peak_kw = None;
            g.load_avg_kw = None;
            g.load_curve = None;
            g.gen_kw = None;
            g.gen_v = None;
            g.ac_v = None;
            g.ac_hz = None;
            g.inv_temp_c = None;
            g.grid_kw = None;
            g.fault_code = None;
            for row in &mut g.detail_rows {
                row.value = "—".to_string();
            }
            g.grid_on = false;
        }
        if self.packs_is_stale() {
            g.batt_soc = None;
            g.batt_v = None;
            g.batt_kw = None;
            g.batt_kwh = None;
            g.packs = [None; PACK_COUNT];
        }
        g
    }

    /// Record a valid inverter-channel poll at `now_ms`.
    pub fn mark_inverter_live(&mut self) {
        self.inverter_ts_ms = Some(self.now_ms);
    }

    /// Record a valid pack-bus poll at `now_ms`.
    pub fn mark_packs_live(&mut self) {
        self.packs_ts_ms = Some(self.now_ms);
    }

    /// Record a valid poll on both channels at `now_ms`. The simulator
    /// and the firmware's first-flash demo call this so sample data never
    /// goes stale; the live Modbus tasks call the per-channel versions.
    pub fn mark_all_live(&mut self) {
        self.mark_inverter_live();
        self.mark_packs_live();
    }
}

impl SystemState {
    pub fn empty() -> Self {
        Self {
            screen: Screen::PowerFlow,
            crow_mode: true,
            crow_screen: CrowScreen::Flow,
            crow_drawer_open: false,
            crow_battery_page: 0,
            eink_theme: false,
            small_layout: false,
            compact_layout: false,
            settings_tab: 0,
            mqtt: MqttPanelSettings::default(),
            wifi: WifiPanelSettings::default(),
            ota: ota::OtaPanelSettings::default(),
            demo_mode: false,
            light_theme: false,
            sound_on: true,
            clock_hhmm: "--:--".to_string(),
            cpu_pct: 0,
            cpu_temp_c: None,
            grid_on: false,
            solar_kw: None,
            solar_today_kwh: None,
            strings: [None; STRING_COUNT],
            batt_soc: None,
            batt_v: None,
            batt_kw: None,
            batt_kwh: None,
            packs: [None; PACK_COUNT],
            load_kw: None,
            load_today_kwh: None,
            load_peak_kw: None,
            load_avg_kw: None,
            load_curve: None,
            gen_kw: None,
            gen_v: None,
            gen_runtime_h: 0,
            gen_starts: 0,
            gen_last_run: "—".to_string(),
            gen_last_run_h: 0,
            ac_v: None,
            ac_hz: None,
            inv_temp_c: None,
            grid_kw: None,
            fault_code: None,
            detail_rows: Vec::new(),
            detail_page: 0,
            gen_locked: true,
            gen: GeneratorSettings::default(),
            inverter_brand: "ruixu".to_string(),
            battery_brand: "ruixu".to_string(),
            now_ms: 0,
            inverter_ts_ms: None,
            packs_ts_ms: None,
            modbus_link_live: false,
            net: NetworkSettings::default(),
            net_edit: [
                "192.168.1.50".to_string(),
                "255.255.255.0".to_string(),
                "192.168.1.1".to_string(),
                "192.168.1.1".to_string(),
            ],
            keypad_field: 0,
            current_ip: None,
            link_up: false,
        }
    }
}

/// The exact sample values from `reference/gui-preview.html`.
/// Used by the simulator and by first-flash demo mode.
pub fn sample_state() -> SystemState {
    let mut s = SystemState::empty();
    s.demo_mode = true;
    s.clock_hhmm = "14:32".to_string();
    s.cpu_pct = 24;
    s.cpu_temp_c = Some(42.0);
    s.grid_on = false;
    s.solar_kw = Some(6.42);
    s.solar_today_kwh = Some(31.8);
    s.strings = [
        Some(PvString {
            kw: 1.72,
            volts: 342.0,
            amps: 5.0,
            mppt: 1,
        }),
        Some(PvString {
            kw: 1.68,
            volts: 338.0,
            amps: 5.0,
            mppt: 1,
        }),
        Some(PvString {
            kw: 1.55,
            volts: 345.0,
            amps: 4.5,
            mppt: 2,
        }),
        Some(PvString {
            kw: 1.47,
            volts: 336.0,
            amps: 4.4,
            mppt: 2,
        }),
    ];
    s.batt_soc = Some(78.0);
    s.batt_v = Some(53.1);
    s.batt_kw = Some(3.18);
    s.batt_kwh = Some(39.9);
    let socs = [79.0, 78.0, 78.0, 77.0, 79.0, 78.0, 76.0, 78.0, 79.0, 77.0];
    for (i, p) in s.packs.iter_mut().enumerate() {
        *p = Some(Pack {
            soc: socs[i],
            volts: 52.6 + (i % 5) as f32 * 0.2,
            temp_c: (21 + (i % 4)) as f32,
            cycles: (212 + i * 3) as u32,
        });
    }
    s.load_kw = Some(3.24);
    s.load_today_kwh = Some(18.6);
    s.load_peak_kw = Some(7.9);
    s.load_avg_kw = Some(0.78);
    s.load_curve = Some(load_curve_sample());
    s.gen_kw = Some(0.0);
    s.gen_v = Some(0.0);
    s.gen_runtime_h = 142;
    s.gen_starts = 38;
    s.gen_last_run = "6 days ago".to_string();
    s.gen_last_run_h = 84;
    s.ac_v = Some(120.4);
    s.ac_hz = Some(60.0);
    s.inv_temp_c = Some(41.0);
    s.gen_locked = true;
    s.current_ip = Some([192, 168, 1, 142]);
    s.link_up = true;
    // MQTT settings sample (the approved preview values).
    s.mqtt.enabled = true;
    s.mqtt.host = "192.168.1.10".to_string();
    s.mqtt.username = "panel".to_string();
    s.mqtt.password = "panelpass".to_string();
    s.mqtt.status = 2;
    s.mqtt.daemon = 1;
    s.mqtt.sync_edit();
    // Wi-Fi settings sample (CrowPanel preview values; the P4
    // variants never display these — Ethernet-only).
    s.wifi.enabled = true;
    s.wifi.ssid = "HomeWiFi".to_string();
    s.wifi.password = "wifipass123".to_string();
    s.wifi.status = 2;
    s.wifi.sync_edit();
    // OTA settings sample: daemon on the same Pi as the broker, idle.
    s.ota.host = "192.168.1.10".to_string();
    s.ota.edit = s.ota.host.clone();
    s.ota.status = ota::OtaState::Idle;
    // Sample data is "fresh" at boot; the simulator and the firmware demo
    // keep it fresh via mark_all_live() so it never goes stale on screen.
    s.now_ms = 0;
    s.inverter_ts_ms = Some(0);
    s.packs_ts_ms = Some(0);
    s.modbus_link_live = false;
    s
}

// ---------------------------------------------------------------------------
// Charts
// ---------------------------------------------------------------------------

/// The 24-hour home-load profile from the preview (polyline points in a
/// 100 x 32 viewBox, y down). One point per hour, plus the closing point.
pub const LOAD_CURVE_VIEWBOX: (f32, f32) = (100.0, 32.0);
pub const LOAD_CURVE_POINTS: [(f32, f32); 26] = [
    (0.0, 27.0),
    (4.0, 27.0),
    (8.0, 27.0),
    (12.0, 27.0),
    (16.0, 25.0),
    (20.0, 27.0),
    (24.0, 26.0),
    (28.0, 24.0),
    (32.0, 24.0),
    (36.0, 20.0),
    (40.0, 16.0),
    (44.0, 13.0),
    (48.0, 15.0),
    (52.0, 17.0),
    (56.0, 19.0),
    (60.0, 18.0),
    (64.0, 16.0),
    (68.0, 14.0),
    (72.0, 11.0),
    (76.0, 13.0),
    (80.0, 16.0),
    (84.0, 18.0),
    (88.0, 20.0),
    (92.0, 23.0),
    (96.0, 25.0),
    (100.0, 26.0),
];

/// The generator last-run mini graph from the preview (100 x 28 viewBox).
pub const GEN_CURVE_VIEWBOX: (f32, f32) = (100.0, 28.0);
pub const GEN_CURVE_POINTS: [(f32, f32); 14] = [
    (0.0, 25.0),
    (8.0, 25.0),
    (16.0, 25.0),
    (24.0, 24.0),
    (32.0, 20.0),
    (40.0, 17.0),
    (48.0, 15.0),
    (56.0, 15.0),
    (64.0, 17.0),
    (72.0, 20.0),
    (80.0, 23.0),
    (88.0, 25.0),
    (96.0, 25.0),
    (100.0, 25.0),
];

/// Sample 24 h load curve (288 samples, one per 5 min) reconstructed from
/// the preview's hourly polyline by linear interpolation.
pub fn load_curve_sample() -> Vec<f32> {
    let mut out = Vec::with_capacity(288);
    for i in 0..288 {
        let t = i as f32 / 287.0 * 100.0; // viewBox x
                                          // find the segment
        let mut y = LOAD_CURVE_POINTS[25].1;
        for w in LOAD_CURVE_POINTS.windows(2) {
            let (x0, y0) = w[0];
            let (x1, y1) = w[1];
            if t >= x0 && t <= x1 {
                let f = if x1 > x0 { (t - x0) / (x1 - x0) } else { 0.0 };
                y = y0 + (y1 - y0) * f;
                break;
            }
        }
        // viewBox y 0..32 maps to 0..8 kW (y=0 is 8 kW, y=32 is 0 kW)
        out.push(((32.0 - y) / 32.0 * 8.0).max(0.0));
    }
    out
}

/// Build an SVG path `commands` string for a polyline in a viewBox of
/// `w` x `h`. Points are (x, y) in viewBox units, y down.
pub fn line_path(points: &[(f32, f32)]) -> String {
    let mut s = String::new();
    for (i, (x, y)) in points.iter().enumerate() {
        if i == 0 {
            s.push_str(&format!("M {:.1} {:.1}", x, y));
        } else {
            s.push_str(&format!(" L {:.1} {:.1}", x, y));
        }
    }
    s
}

/// Same polyline, closed down to the bottom edge for an area fill.
pub fn area_path(points: &[(f32, f32)], h: f32) -> String {
    let mut s = line_path(points);
    if let (Some(first), Some(last)) = (points.first(), points.last()) {
        s.push_str(&format!(
            " L {:.1} {:.1} L {:.1} {:.1} Z",
            last.0, h, first.0, h
        ));
    }
    s
}

/// Downsample a 288-sample load curve to viewBox points (max 8 kW scale)
/// for the 24 h chart. Returns (line, area) path strings.
pub fn load_curve_paths(samples: &[f32]) -> (String, String) {
    const MAX_KW: f32 = 8.0;
    const W: f32 = 100.0;
    const H: f32 = 32.0;
    let step = (samples.len() as f32 / 25.0).max(1.0);
    let mut pts: Vec<(f32, f32)> = Vec::with_capacity(26);
    let mut i = 0.0f32;
    while (i as usize) < samples.len() {
        let idx = i as usize;
        let v = samples[idx].clamp(0.0, MAX_KW);
        let x = idx as f32 / (samples.len() - 1).max(1) as f32 * W;
        let y = H - v / MAX_KW * H;
        pts.push((x, y));
        i += step;
    }
    if let Some(&last) = samples.last() {
        let v = last.clamp(0.0, MAX_KW);
        pts.push((W, H - v / MAX_KW * H));
    }
    (line_path(&pts), area_path(&pts, H))
}

// ---------------------------------------------------------------------------
// Display formatting (one place, so firmware and simulator agree)
// ---------------------------------------------------------------------------

pub fn fmt_kw(v: f32) -> String {
    format!("{:.2}", v)
}
pub fn fmt_kw1(v: f32) -> String {
    format!("{:.1}", v)
}
pub fn fmt_v1(v: f32) -> String {
    format!("{:.1}", v)
}
pub fn fmt_v0(v: f32) -> String {
    format!("{:.0}", v)
}
pub fn fmt_pct(v: f32) -> String {
    format!("{:.0}", v)
}
pub fn fmt_ip(ip: [u8; 4]) -> String {
    format!("{}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3])
}
pub fn fmt_h_min(minutes: u32) -> String {
    format!("{} h {} min", minutes / 60, minutes % 60)
}
/// "—" for stale readings, otherwise the formatted value.
pub fn opt_or_dash(v: Option<f32>, f: impl Fn(f32) -> String) -> String {
    match v {
        Some(x) => f(x),
        None => "—".to_string(),
    }
}

/// Modbus CRC-16 (poly 0xA001, init 0xFFFF). Lives here (not in the
/// firmware's `modbus.rs`) so the shared test suite covers it.
/// Table-driven: one lookup per byte instead of eight shifts. The table
/// is generated at compile time from the same polynomial, so there is no
/// data to keep in sync.
pub fn crc16_modbus(data: &[u8]) -> u16 {
    const fn table_entry(i: u16) -> u16 {
        let mut crc = i;
        let mut n = 0;
        while n < 8 {
            let lsb = crc & 1;
            crc >>= 1;
            if lsb != 0 {
                crc ^= 0xA001;
            }
            n += 1;
        }
        crc
    }
    const fn build_table() -> [u16; 256] {
        let mut t = [0u16; 256];
        let mut i = 0;
        while i < 256 {
            t[i] = table_entry(i as u16);
            i += 1;
        }
        t
    }
    static TABLE: [u16; 256] = build_table();

    let mut crc: u16 = 0xFFFF;
    for &b in data {
        let idx = (crc ^ b as u16) & 0xFF;
        crc = (crc >> 8) ^ TABLE[idx as usize];
    }
    crc
}

/// A pointer event the UI should dispatch for one touch poll result.
/// Pure logic (no Slint types) so it is unit-testable on the host.
/// The caller owns the lock discipline: snapshot the press state, drop
/// the lock, dispatch, re-lock — dispatch runs the tapped callback
/// synchronously and the callback locks the same shared state, so
/// holding the lock across the dispatch deadlocks (Dec 8, 2026 tap
/// test: I2C stops, frames stop, watchdog fires).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TouchEvent {
    Pressed { x: f32, y: f32 },
    Moved { x: f32, y: f32 },
    Released { x: f32, y: f32 },
}

/// Given the previous press state and one `Touch::poll()` result, decide
/// which pointer event to dispatch (if any) and the new press state.
/// `None` (no poll result) means nothing changed.
pub fn touch_transition(
    prev_pressed: bool,
    poll: Option<(f32, f32, bool)>,
) -> (Option<TouchEvent>, bool) {
    match poll {
        None => (None, prev_pressed),
        Some((x, y, true)) => {
            if prev_pressed {
                (Some(TouchEvent::Moved { x, y }), true)
            } else {
                (Some(TouchEvent::Pressed { x, y }), true)
            }
        }
        Some((x, y, false)) => {
            if prev_pressed {
                (Some(TouchEvent::Released { x, y }), false)
            } else {
                (None, false)
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)] // test setup mutates Default values
mod tests {
    use super::*;

    #[test]
    fn crc16_known_vector() {
        // Modbus RTU example: slave 1, read holding 0x0000 x1.
        // Frame 01 03 00 00 00 01 -> CRC 84 0A.
        assert_eq!(crc16_modbus(&[0x01, 0x03, 0x00, 0x00, 0x00, 0x01]), 0x0A84);
        // Empty frame: CRC of nothing is the init value.
        assert_eq!(crc16_modbus(&[]), 0xFFFF);
    }

    #[test]
    fn crc16_table_matches_bitwise() {
        /// Bit-by-bit reference (the pre-Dec-2026 implementation), kept only
        /// for the test: the table must agree with it on every input.
        fn crc16_bitwise(data: &[u8]) -> u16 {
            let mut crc: u16 = 0xFFFF;
            for &b in data {
                crc ^= b as u16;
                for _ in 0..8 {
                    let lsb = crc & 1;
                    crc >>= 1;
                    if lsb != 0 {
                        crc ^= 0xA001;
                    }
                }
            }
            crc
        }
        let frames: &[&[u8]] = &[
            &[],
            &[0x01],
            &[0x01, 0x03, 0x00, 0x00, 0x00, 0x01],
            &[0x01, 0x04, 0x00, 0x10, 0x00, 0x0A],
            &[0x02, 0x03, 0x00, 0x64, 0x00, 0x08],
            &[0x11, 0x06, 0x00, 0x01, 0x00, 0x03],
            &[0xFF; 32],
            &[
                0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B,
            ],
        ];
        for f in frames {
            assert_eq!(crc16_modbus(f), crc16_bitwise(f), "frame {f:02x?}");
        }
    }

    #[test]
    fn staleness_watchdog_detects_missing_and_expired_readings() {
        let mut s = SystemState::empty();
        // Never polled: both domains stale from the start.
        assert!(s.inverter_is_stale());
        assert!(s.packs_is_stale());
        assert!(s.any_stale());

        // A poll at t=10_000 keeps readings live up to the threshold.
        s.now_ms = 10_000;
        s.mark_all_live();
        assert!(!s.inverter_is_stale());
        assert!(!s.packs_is_stale());
        assert!(!s.any_stale());

        // Exactly at the threshold: still live (stale only past it).
        s.now_ms = 10_000 + STALE_AFTER_MS;
        assert!(!s.inverter_is_stale());
        assert!(!s.packs_is_stale());

        // One millisecond past: stale on both domains.
        s.now_ms = 10_000 + STALE_AFTER_MS + 1;
        assert!(s.inverter_is_stale());
        assert!(s.packs_is_stale());
        assert!(s.any_stale());

        // Domains age independently: a fresh inverter poll does not
        // rescue stale pack readings.
        s.mark_inverter_live();
        assert!(!s.inverter_is_stale());
        assert!(s.packs_is_stale());
        assert!(s.any_stale());
        s.mark_packs_live();
        assert!(!s.any_stale());
    }

    #[test]
    fn generator_sliders_enforce_bounds_and_20_pct_gap() {
        let mut g = GeneratorSettings::default();
        assert_eq!((g.start_soc, g.stop_soc, g.min_run_h), (30, 90, 1));

        // Start 50 with stop 60 pushes stop up to 70 (gap preserved).
        g.start_soc = 50;
        g.stop_soc = 60;
        g.clamp();
        assert_eq!(g.start_soc, 50);
        assert_eq!(g.stop_soc, 70);

        // Stop 60 with start 50: stop is pushed up, start stays.
        g.start_soc = 45;
        g.stop_soc = 60;
        g.clamp();
        assert_eq!(g.stop_soc, 65);

        // Out-of-range inputs clamp to the slider limits. (With start at
        // 50, stop=0 first clamps to its 60 floor, then the 20% gap rule
        // lifts it to 70 — the gap rule runs after the range clamp.)
        g.start_soc = 0;
        g.clamp();
        assert_eq!(g.start_soc, 10);
        g.start_soc = 99;
        g.clamp();
        assert_eq!(g.start_soc, 50);
        g.stop_soc = 0;
        g.clamp();
        assert_eq!(g.stop_soc, 70);
        // With start low, stop clamps to its floor and stays there.
        g.start_soc = 30;
        g.stop_soc = 0;
        g.clamp();
        assert_eq!(g.stop_soc, 60);
        g.stop_soc = 200;
        g.clamp();
        assert_eq!(g.stop_soc, 100);

        // Min run is whole hours only, 1..=4.
        g.min_run_h = 0;
        g.clamp();
        assert_eq!(g.min_run_h, 1);
        g.min_run_h = 12;
        g.clamp();
        assert_eq!(g.min_run_h, 4);
    }

    #[test]
    fn pack_deviation_flags_under_and_over_nominal() {
        let on = Pack {
            soc: 78.0,
            volts: 53.0,
            temp_c: 21.0,
            cycles: 212,
        };
        assert_eq!(on.deviation(), 0);
        let under = Pack {
            soc: 78.0,
            volts: 52.6,
            temp_c: 21.0,
            cycles: 212,
        };
        assert_eq!(under.deviation(), -1);
        let over = Pack {
            soc: 78.0,
            volts: 53.4,
            temp_c: 21.0,
            cycles: 212,
        };
        assert_eq!(over.deviation(), 1);
        // Inside the 0.1 V tolerance counts as nominal.
        let edge = Pack {
            soc: 78.0,
            volts: 53.05,
            temp_c: 21.0,
            cycles: 212,
        };
        assert_eq!(edge.deviation(), 0);
    }

    #[test]
    fn sample_state_is_fresh_and_locked() {
        let s = sample_state();
        assert!(s.demo_mode);
        assert!(!s.any_stale());
        assert!(s.gen_locked);
        assert_eq!(s.packs.iter().filter(|p| p.is_some()).count(), 10);
        assert_eq!(s.strings.iter().filter(|p| p.is_some()).count(), 4);
    }

    #[test]
    fn gated_for_display_nulls_only_the_stale_domain() {
        let mut s = sample_state();
        // Demo data is fresh: gating is a no-op.
        assert_eq!(s.gated_for_display(), s);

        // Age the pack domain past the threshold: only pack readings go.
        s.now_ms = 10_000;
        s.inverter_ts_ms = Some(10_000);
        s.packs_ts_ms = Some(10_000 - STALE_AFTER_MS - 1);
        let g = s.gated_for_display();
        assert_eq!(g.solar_kw, s.solar_kw);
        assert_eq!(g.gen_kw, s.gen_kw);
        assert_eq!(g.grid_on, s.grid_on);
        assert_eq!(g.batt_soc, None);
        assert_eq!(g.batt_v, None);
        assert_eq!(g.batt_kw, None);
        assert_eq!(g.batt_kwh, None);
        assert!(g.packs.iter().all(|p| p.is_none()));
        // Settings, counters and navigation survive the gating.
        assert_eq!(g.gen.start_soc, s.gen.start_soc);
        assert_eq!(g.gen_runtime_h, s.gen_runtime_h);
        assert_eq!(g.screen, s.screen);

        // Age the inverter domain too: everything live goes, and the
        // grid pylon goes grey with it.
        s.inverter_ts_ms = Some(10_000 - STALE_AFTER_MS - 1);
        let g = s.gated_for_display();
        assert_eq!(g.solar_kw, None);
        assert_eq!(g.strings, [None; STRING_COUNT]);
        assert_eq!(g.load_curve, None);
        assert_eq!(g.gen_kw, None);
        assert_eq!(g.ac_v, None);
        assert!(!g.grid_on);
        // An empty live state gates to itself (nothing to null).
        let e = SystemState::empty();
        assert_eq!(e.gated_for_display(), e);
    }

    #[test]
    fn touch_transition_press_move_release() {
        // Finger down: press event, now pressed.
        let (ev, pressed) = touch_transition(false, Some((100.0, 200.0, true)));
        assert_eq!(ev, Some(TouchEvent::Pressed { x: 100.0, y: 200.0 }));
        assert!(pressed);
        // Finger moves while down: move event, stays pressed.
        let (ev, pressed) = touch_transition(pressed, Some((110.0, 210.0, true)));
        assert_eq!(ev, Some(TouchEvent::Moved { x: 110.0, y: 210.0 }));
        assert!(pressed);
        // Finger up: release event at the last position, no longer pressed.
        let (ev, pressed) = touch_transition(pressed, Some((110.0, 210.0, false)));
        assert_eq!(ev, Some(TouchEvent::Released { x: 110.0, y: 210.0 }));
        assert!(!pressed);
    }

    #[test]
    fn touch_transition_no_change_is_silent() {
        // No poll result: nothing to dispatch, state unchanged either way.
        assert_eq!(touch_transition(false, None), (None, false));
        assert_eq!(touch_transition(true, None), (None, true));
        // A "not pressed" poll while already up: no release event.
        assert_eq!(
            touch_transition(false, Some((0.0, 0.0, false))),
            (None, false)
        );
    }

    #[test]
    fn mqtt_editor_commit_cancel_and_validation() {
        let mut m = MqttPanelSettings::default();
        assert!(!m.enabled);
        m.begin_edit(0);
        assert!(!m.editing, "fields stay locked while publishing is off");
        m.enabled = true;
        m.begin_edit(0);
        for k in ["1", "9", "2", ".", "1", "6", "8", ".", "1", ".", "1", "0"] {
            m.key_press(k);
        }
        m.key_press("A"); // host charset is lowercase/digits/.- only
        assert_eq!(m.edit[0], "192.168.1.10");
        m.next_field();
        assert_eq!(m.field, 1);
        m.edit[1] = "99999".to_string();
        assert!(!m.commit_edit(), "port out of range must not save");
        assert_eq!(m.field, 1);
        assert!(!m.error.is_empty());
        assert_eq!(m.port, 1883, "saved values untouched on invalid DONE");
        m.edit[1].clear(); // empty port = default
        assert!(m.commit_edit());
        assert_eq!(m.host, "192.168.1.10");
        assert_eq!(m.port, 1883);
        assert!(!m.editing);
        // Cancel restores the saved values.
        m.begin_edit(4);
        m.key_press("x");
        m.cancel_edit();
        assert_eq!(m.panel_id, "panel");
        assert_eq!(m.edit[4], "panel");
    }

    #[test]
    fn mqtt_editor_password_charset_and_mask() {
        let mut m = MqttPanelSettings::default();
        m.enabled = true;
        m.host = "pi.local".to_string();
        m.sync_edit();
        m.begin_edit(3);
        for k in ["P", "a", "!", "#", "9"] {
            m.key_press(k);
        }
        assert!(m.commit_edit());
        assert_eq!(m.password, "Pa!#9");
        assert_eq!(m.password_display(), "********");
        m.show_password = true;
        assert_eq!(m.password_display(), "Pa!#9");
        // Panel id rejects uppercase/symbols at the keyboard.
        m.begin_edit(4);
        m.key_press("A");
        m.key_press("/");
        assert_eq!(m.edit[4], "panel");
    }

    #[test]
    fn mqtt_status_text_states() {
        let mut m = MqttPanelSettings::default();
        assert_eq!(m.status_text(), "Off");
        m.enabled = true;
        assert_eq!(m.status_text(), "Not started");
        m.status = 1;
        assert_eq!(m.status_text(), "Connecting");
        m.status = 2;
        m.daemon = 1;
        assert_eq!(m.status_text(), "Connected \u{b7} daemon online");
        m.daemon = 2;
        assert_eq!(m.status_text(), "Connected \u{b7} daemon offline");
    }

    #[test]
    fn wifi_editor_commit_cancel_and_validation() {
        let mut w = WifiPanelSettings::default();
        assert!(!w.enabled);
        w.begin_edit(0);
        assert!(!w.editing, "fields stay locked while Wi-Fi is off");
        w.enabled = true;
        w.begin_edit(0);
        // SSID required while Wi-Fi is on.
        assert!(!w.commit_edit());
        assert_eq!(w.field, 0);
        assert!(!w.error.is_empty());
        assert!(w.ssid.is_empty(), "saved values untouched on invalid DONE");
        for k in ["H", "o", "m", "e", " ", "W", "i", "F", "i"] {
            w.key_press(k);
        }
        assert_eq!(w.edit[0], "Home WiFi");
        w.next_field();
        assert_eq!(w.field, 1);
        // Too-short password must not save (empty = open is the only
        // short option).
        for k in ["s", "h", "o", "r", "t"] {
            w.key_press(k);
        }
        assert!(!w.commit_edit());
        assert_eq!(w.field, 1);
        assert!(w.password.is_empty());
        for _ in 0..5 {
            w.key_press("\u{232b}");
        }
        assert!(w.edit[1].is_empty());
        assert!(w.commit_edit(), "empty password = open network");
        assert_eq!(w.ssid, "Home WiFi");
        assert!(w.password.is_empty());
        assert!(!w.editing);
        // Cancel restores the saved values.
        w.begin_edit(0);
        w.key_press("x");
        w.cancel_edit();
        assert_eq!(w.ssid, "Home WiFi");
        assert_eq!(w.edit[0], "Home WiFi");
    }

    #[test]
    fn wifi_editor_caps_charset_and_password_rules() {
        let mut w = WifiPanelSettings {
            enabled: true,
            ..Default::default()
        };
        w.begin_edit(0);
        // Non-printable / non-ASCII taps are ignored.
        w.key_press("\u{e9}");
        w.key_press("\t");
        w.key_press("ab");
        assert!(w.edit[0].is_empty());
        // SSID cap is 32.
        for _ in 0..40 {
            w.key_press("a");
        }
        assert_eq!(w.edit[0].len(), 32);
        w.next_field();
        // Password cap is 63; 63 is a valid passphrase length.
        for _ in 0..70 {
            w.key_press("p");
        }
        assert_eq!(w.edit[1].len(), 63);
        assert!(w.commit_edit());
        assert_eq!(w.password.len(), 63);
        // Over-long values smuggled past the keyboard still fail DONE.
        w.begin_edit(0);
        w.edit[0] = "x".repeat(33);
        assert!(!w.commit_edit());
        assert_eq!(w.field, 0);
        w.edit[0] = "ok".to_string();
        w.edit[1] = "y".repeat(64);
        assert!(!w.commit_edit());
        assert_eq!(w.field, 1);
        w.edit[1] = "1234567".to_string(); // 7: too short for WPA
        assert!(!w.commit_edit());
        w.edit[1] = "12345678".to_string(); // 8: minimum
        assert!(w.commit_edit());
        assert_eq!(w.ssid, "ok");
    }

    #[test]
    fn wifi_editor_disabled_saves_half_configured() {
        // Like the MQTT editor: with the toggle off, an empty SSID
        // still commits (the format rules still apply).
        // begin_edit is locked while off; force editing for the test.
        let mut w = WifiPanelSettings {
            editing: true,
            ..Default::default()
        };
        assert!(w.commit_edit());
        assert!(w.ssid.is_empty());
    }

    #[test]
    fn wifi_password_display_and_status_text() {
        let mut w = WifiPanelSettings::default();
        assert_eq!(w.password_display(), "");
        assert_eq!(w.status_text(), "Off");
        w.enabled = true;
        assert_eq!(w.status_text(), "Not started");
        w.status = 1;
        assert_eq!(w.status_text(), "Connecting");
        w.status = 2;
        assert_eq!(w.status_text(), "Connected");
        w.password = "correct horse".to_string();
        assert_eq!(w.password_display(), "********");
        w.show_password = true;
        assert_eq!(w.password_display(), "correct horse");
    }
}
