//! OpenSolarPi native app in Rust + egui — full-featured companion to the
//! Slint native app (`pi-native`), built alongside it, not replacing it.
//!
//! - Power-flow LCARS main screen drawn to match the LCARS Website
//!   Template Classic theme (thelcars.com main screen) and Kiel's warp
//!   reference photo (USS SEKVAL NCC-1923): left pill-button column,
//!   elbow-framed battery rack at centre, inverter row to its right,
//!   PV string input far right, animated flow between them.
//! - Energy, Devices, Controls (safety-gated writes), Alerts, Settings
//!   (all 14 sections, incl. TOTP with a scannable QR).
//!
//! Thin client only: all data comes from the edge daemon's HTTP API and
//! every write goes through its admin-authenticated endpoints. It never
//! reimplements Modbus, drivers, or storage. Read-only telemetry
//! (/api/v1/metrics etc.) works without a token; writes and settings need
//! an Edge Admin sign-in (token in ~/.config/opensolarpi-egui/token, 0600).

mod api;
mod auth;
mod daemon;
mod settings;
mod warp;

use api::Api;
use daemon::{DaemonHandle, DaemonState};
use chrono::{Datelike, Local, Timelike};
use egui::{Color32, RichText};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    WarpCore,
    Energy,
    Devices,
    Controls,
    Alerts,
    Settings,
}

impl View {
    fn label(self) -> &'static str {
        match self {
            View::WarpCore => "Power Flow",
            View::Energy => "Energy",
            View::Devices => "Devices",
            View::Controls => "Controls",
            View::Alerts => "Alerts",
            View::Settings => "Settings",
        }
    }
}

/// One battery pack (RX-LFP48100 battery module) as the BMS reports it.
/// The power-flow view draws one rack pod per pack; with no per-pack
/// data the bank-level values stand in.
#[derive(Clone, Default)]
pub struct Pack {
    pub voltage_v: f64,
    pub soc_pct: f64,
    pub current_a: f64,
    pub soh_pct: f64,
    pub online: bool,
    pub alarms: bool,
}

#[derive(Clone, Default)]
pub struct Sample {
    pub pv_w: f64,
    pub load_w: f64,
    pub batt_w: f64,
    pub grid_w: f64,
    pub soc: f64,
    pub batt_v: f64,
    pub pv_today_kwh: Option<f64>,
    pub load_today_kwh: Option<f64>,
    pub strings: Vec<(String, f64, f64)>, // (label, power_w, voltage_v)
    pub inv_name: String,
    pub mode: String,
    pub dc_bus_v: Option<f64>,
    pub inv_temp_c: Option<f64>,
    pub load_pct: f64,
    pub batt_remaining_kwh: Option<f64>,
    pub batt_full_kwh: Option<f64>,
    pub batt_packs: usize,
    pub grid_present: Option<bool>,
    pub fault: bool,
    pub live: bool,
    pub site_name: String,
    pub generator_w: f64,
    pub packs: Vec<Pack>,
    pub inv_online: bool,
    pub grid_l1_w: f64,
    pub grid_l2_w: f64,
    pub load_l1_w: f64,
    pub load_l2_w: f64,
    pub grid_freq_hz: f64,
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn fmt_w(w: f64) -> String {
    let a = w.abs();
    let sign = if w < -0.5 { "−" } else { "" };
    if a >= 1000.0 {
        format!("{}{:.2} kW", sign, a / 1000.0)
    } else {
        format!("{}{:.0} W", sign, a)
    }
}

/// Parse a live snapshot (`/api/v1/metrics`) into a Sample.
/// Same field mapping as the Slint app (`pi-native/src/main.rs`).
fn sample_from_snapshot(snap: &Value) -> Option<Sample> {
    let t = snap.get("totals")?;
    let f = |k: &str| t.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
    let inv = snap
        .get("inverters")
        .and_then(|v| v.as_array())
        .and_then(|invs| {
            invs.iter()
                .find(|i| {
                    i.get("model")
                        .and_then(|m| m.as_str())
                        .map(|m| m.contains("RX-12K"))
                        .unwrap_or(false)
                })
                .or_else(|| invs.first())
        });
    let strings: Vec<(String, f64, f64)> = inv
        .and_then(|i| i.get("mppts"))
        .and_then(|v| v.as_array())
        .map(|mppts| {
            mppts
                .iter()
                .enumerate()
                .map(|(idx, m)| {
                    (
                        format!("STR-0{}", idx + 1),
                        m.get("power_w").and_then(|v| v.as_f64()).unwrap_or(0.0),
                        m.get("voltage_v").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let bank = snap.get("battery_bank");
    // Per-pack data (battery_bank.packs) — one pod per pack on the
    // power-flow view; the count comes from the BMS, never hardcoded.
    let packs: Vec<Pack> = bank
        .and_then(|b| b.get("packs"))
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .map(|p| Pack {
                    voltage_v: p.get("voltage_v").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    soc_pct: p.get("soc_pct").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    current_a: p.get("current_a").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    soh_pct: p.get("soh_pct").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    online: p.get("online").and_then(|v| v.as_bool()).unwrap_or(true),
                    alarms: p
                        .get("alarms")
                        .and_then(|v| v.as_array())
                        .map(|a| !a.is_empty())
                        .unwrap_or(false),
                })
                .collect()
        })
        .unwrap_or_default();
    Some(Sample {
        pv_w: f("pv_power_w"),
        load_w: f("load_power_w"),
        batt_w: f("battery_power_w"),
        grid_w: f("grid_power_w"),
        soc: f("battery_soc_pct"),
        batt_v: f("battery_voltage_v"),
        pv_today_kwh: t.get("pv_energy_today_kwh").and_then(|v| v.as_f64()),
        load_today_kwh: t.get("load_energy_today_kwh").and_then(|v| v.as_f64()),
        strings,
        inv_name: inv
            .and_then(|i| i.get("model"))
            .and_then(|v| v.as_str())
            .unwrap_or("RX-12K")
            .to_string(),
        mode: inv
            .and_then(|i| i.get("device_mode"))
            .and_then(|v| v.as_str())
            .unwrap_or("—")
            .to_string(),
        dc_bus_v: inv
            .and_then(|i| i.get("dc_bus_voltage_v"))
            .and_then(|v| v.as_f64()),
        inv_temp_c: inv
            .and_then(|i| i.get("inverter_temp_c"))
            .and_then(|v| v.as_f64()),
        load_pct: inv
            .and_then(|i| i.get("load_percentage"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0),
        batt_remaining_kwh: bank
            .and_then(|b| b.get("remaining_kwh"))
            .and_then(|v| v.as_f64()),
        batt_full_kwh: bank
            .and_then(|b| b.get("full_capacity_kwh"))
            .and_then(|v| v.as_f64()),
        batt_packs: bank
            .and_then(|b| b.get("packs"))
            .and_then(|v| v.as_array())
            .map(|p| p.len())
            .unwrap_or(0),
        grid_present: inv
            .and_then(|i| i.get("grid_present"))
            .and_then(|v| v.as_bool()),
        fault: inv
            .and_then(|i| i.get("fault_codes"))
            .and_then(|v| v.as_array())
            .map(|a| !a.is_empty())
            .unwrap_or(false),
        live: true,
        site_name: snap
            .get("site_name")
            .and_then(|v| v.as_str())
            .unwrap_or("Home Solar")
            .to_string(),
        generator_w: f("generator_power_w"),
        packs,
        inv_online: inv
            .and_then(|i| i.get("online"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        grid_l1_w: inv
            .and_then(|i| i.get("grid_power_l1_w"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0),
        grid_l2_w: inv
            .and_then(|i| i.get("grid_power_l2_w"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0),
        load_l1_w: inv
            .and_then(|i| i.get("load_power_l1_w"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0),
        load_l2_w: inv
            .and_then(|i| i.get("load_power_l2_w"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0),
        grid_freq_hz: inv
            .and_then(|i| i.get("grid_frequency_hz"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0),
    })
}

fn fetch_sample(api: &Api) -> Option<(Sample, Value)> {
    let snap = api.metrics()?;
    let s = sample_from_snapshot(&snap)?;
    Some((s, snap))
}

fn stardate() -> String {
    // Pseudo-stardate in the photo's range: 67300 + day-of-year + fraction.
    let now = Local::now();
    let doy = now.ordinal0() as f64;
    let frac = (now.hour() as f64 * 3600.0 + now.minute() as f64 * 60.0 + now.second() as f64)
        / 86400.0;
    format!("{:.2}", 67300.0 + doy + frac)
}

fn clock() -> String {
    Local::now().format("%I:%M %p").to_string()
}

enum Msg {
    Sample(Sample, Value),
    Auth(bool),
    Daemon(DaemonState),
}

struct App {
    api: Api,
    daemon: DaemonHandle,
    daemon_state: DaemonState,
    /// Base text styles captured at startup (unscaled); the sub-views
    /// scale them by `scale` each frame, so scaling never compounds.
    base_text: Vec<(egui::TextStyle, egui::FontId)>,
    /// Window scale factor s = min(width/1024, height/600); every
    /// sub-view derives its sizes from this, the way the power-flow
    /// view already did.
    scale: f32,
    view: View,
    sample: Sample,
    snapshot: Option<Value>,
    rx: Receiver<Msg>,
    authed: bool,
    show_login: bool,
    login_password: String,
    login_totp: String,
    login_msg: String,
    // Energy
    history: Option<Value>,
    history_at: Option<Instant>,
    totals: Option<Value>,
    forecast: Option<Value>,
    // Alerts
    alerts: Option<Value>,
    alerts_msg: String,
    acked: std::collections::HashSet<String>,
    test_kind: String,
    test_endpoint: String,
    test_msg: String,
    dispatch_channel: String,
    dispatch_severity: String,
    dispatch_text: String,
    dispatch_result: String,
    // Controls
    read_only: Option<bool>,
    ctl_msg: String,
    ags_armed: Option<String>,
    ags_fuel: String,
    ev_amps: String,
    ws_device: String,
    ws_key: String,
    ws_value: String,
    ws_dry_run: bool,
    offgrid_status: Option<Value>,
    // Settings
    settings_section: usize,
    config: Option<Value>,
    offgrid_cfg: Option<Value>,
    plugins_cfg: Option<Value>,
    drafts: HashMap<String, String>,
    settings_msg: String,
    settings_loaded: bool,
    profiles: Option<Value>,
    custom_profiles: Option<Value>,
    profile_yaml: String,
    profile_msg: String,
    theme_id: String,
    // TOTP
    totp_secret: Option<String>,
    totp_uri: Option<String>,
    totp_code: String,
    totp_msg: String,
    totp_tex: Option<egui::TextureHandle>,
    totp_tex_uri: String,
    // Devices (add-device form)
    dev_name: String,
    dev_transport: String,
    dev_host: String,
    dev_port: String,
    dev_unit: String,
    dev_msg: String,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, base: String) -> Self {
        let token = api::load_token();
        let api = Api::new(base.clone(), token);
        let (tx, rx): (Sender<Msg>, Receiver<Msg>) = std::sync::mpsc::channel();
        // Auth check (one-shot, background).
        {
            let api2 = api.clone();
            let tx2 = tx.clone();
            std::thread::spawn(move || {
                let ok = api2
                    .auth_status()
                    .map(|v| v.get("authenticated").and_then(|b| b.as_bool()).unwrap_or(false))
                    .unwrap_or(false);
                let _ = tx2.send(Msg::Auth(ok));
            });
        }
        // Telemetry poll thread: live snapshot every 3 s.
        {
            let api3 = api.clone();
            let tx3 = tx.clone();
            std::thread::spawn(move || loop {
                if let Some((s, snap)) = fetch_sample(&api3) {
                    if tx3.send(Msg::Sample(s, snap)).is_err() {
                        return;
                    }
                }
                std::thread::sleep(Duration::from_secs(3));
            });
        }
        // Sidecar daemon: if nothing answers on the configured URL and
        // a daemon binary sits next to this executable, start it in
        // demo mode. Never spawns a second daemon when one is already
        // running (e.g. the laptop's warp-core daemon on 8080).
        let daemon = daemon::manage(base.clone(), api.clone(), tx.clone());
        let theme_id = api::load_theme().unwrap_or_else(|| "lcars".to_string());
        let mut app = App {
            api,
            daemon,
            daemon_state: DaemonState::Starting,
            base_text: Vec::new(), // captured lazily on the first frame
            scale: 1.0,
            view: View::WarpCore,
            sample: Sample::default(),
            snapshot: None,
            rx,
            authed: false,
            show_login: false,
            login_password: String::new(),
            login_totp: String::new(),
            login_msg: String::new(),
            history: None,
            history_at: None,
            totals: None,
            forecast: None,
            alerts: None,
            alerts_msg: String::new(),
            acked: Default::default(),
            test_kind: "ntfy".to_string(),
            test_endpoint: String::new(),
            test_msg: String::new(),
            dispatch_channel: "cabin_beacon".to_string(),
            dispatch_severity: "warning".to_string(),
            dispatch_text: String::new(),
            dispatch_result: String::new(),
            read_only: None,
            ctl_msg: String::new(),
            ags_armed: None,
            ags_fuel: String::new(),
            ev_amps: "16".to_string(),
            ws_device: String::new(),
            ws_key: String::new(),
            ws_value: String::new(),
            ws_dry_run: true,
            offgrid_status: None,
            settings_section: 0,
            config: None,
            offgrid_cfg: None,
            plugins_cfg: None,
            drafts: HashMap::new(),
            settings_msg: String::new(),
            settings_loaded: false,
            profiles: None,
            custom_profiles: None,
            profile_yaml: String::new(),
            profile_msg: String::new(),
            theme_id,
            totp_secret: None,
            totp_uri: None,
            totp_code: String::new(),
            totp_msg: String::new(),
            totp_tex: None,
            totp_tex_uri: String::new(),
            dev_name: String::new(),
            dev_transport: "modbus_tcp".to_string(),
            dev_host: String::new(),
            dev_port: "502".to_string(),
            dev_unit: "1".to_string(),
            dev_msg: String::new(),
        };
        app.apply_theme(&cc.egui_ctx);
        // Kick off a first history/totals fetch lazily on the Energy view.
        app
    }

    fn apply_theme(&mut self, ctx: &egui::Context) {
        // LCARS is the flagship look: black background, orange accents.
        // Other themes shift the accent; the warp view is always LCARS.
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = Color32::from_rgb(0x0A, 0x0A, 0x0A);
        visuals.window_fill = Color32::from_rgb(0x12, 0x12, 0x12);
        visuals.extreme_bg_color = Color32::BLACK;
        visuals.override_text_color = Some(Color32::from_rgb(0xFF, 0xCC, 0x99));
        ctx.set_visuals(visuals);
    }

    fn refresh_settings(&mut self) {
        self.config = self.api.config().ok();
        self.offgrid_cfg = self.api.offgrid_config().ok();
        self.plugins_cfg = self.api.get("/api/v1/plugins/config").ok();
        self.settings_loaded = true;
        self.drafts.clear();
        if self.config.is_none() {
            self.settings_msg = "Could not load settings — sign in as Edge Admin first.".to_string();
        } else {
            self.settings_msg = String::new();
        }
    }

    fn settings_source(&mut self, section: usize) -> Option<Value> {
        match section {
            3 | 4 | 5 | 7 => self.offgrid_cfg.clone(),
            6 => self.config.clone(), // channels live in config; local alerts in offgrid
            9 => self.plugins_cfg.clone(),
            _ => self.config.clone(),
        }
    }

    fn save_settings_section(&mut self, section: usize) {
        let Some(mut src) = self.settings_source(section) else {
            self.settings_msg = "Nothing loaded to save — sign in first.".to_string();
            return;
        };
        for def in settings::section_fields(section) {
            let key = format!("{section}:{}", def.path);
            if let Some(text) = self.drafts.get(&key) {
                let val = settings::parse_value(&def, text);
                settings::json_set(&mut src, def.path, val);
            }
        }
        let res = match section {
            3 | 4 | 5 | 7 => self.api.save_offgrid_config(&src),
            9 => self.api.save_plugins(&src),
            _ => self.api.save_config(&src),
        };
        match res {
            Ok(_) => {
                self.settings_msg = format!("{} saved.", settings::SECTION_TITLES[section]);
                self.refresh_settings();
            }
            Err(e) => self.settings_msg = format!("Save failed: {e}"),
        }
    }

    fn field_value(&self, section: usize, path: &str, kind: &str) -> String {
        let key = format!("{section}:{path}");
        if let Some(d) = self.drafts.get(&key) {
            return d.clone();
        }
        let src = match section {
            3 | 4 | 5 | 7 => self.offgrid_cfg.as_ref(),
            9 => self.plugins_cfg.as_ref(),
            _ => self.config.as_ref(),
        };
        let v = src.and_then(|s| settings::json_get(s, path));
        settings::fmt_value(v, kind)
    }
}

fn pill_button(ui: &mut egui::Ui, label: &str, color: Color32, active: bool, s: f32) -> bool {
    let mut btn = egui::Button::new(RichText::new(label).color(Color32::BLACK).strong())
        .fill(color)
        .corner_radius(egui::CornerRadius::same((12.0 * s) as u8));
    if active {
        btn = btn.stroke(egui::Stroke::new(2.0 * s, Color32::WHITE));
    }
    ui.add_sized([ui.available_width(), 34.0 * s], btn).clicked()
}

fn stat_card(ui: &mut egui::Ui, label: &str, value: &str, sub: &str, color: Color32, s: f32) {
    egui::Frame::new()
        .fill(Color32::from_rgb(0x16, 0x16, 0x16))
        .stroke(egui::Stroke::new(1.0 * s, color))
        .corner_radius(egui::CornerRadius::same((10.0 * s) as u8))
        .inner_margin(egui::Margin::same((10.0 * s) as i8))
        .show(ui, |ui| {
            ui.label(RichText::new(label).small().color(Color32::from_rgb(0xCC, 0x99, 0xCC)));
            ui.label(
                RichText::new(value)
                    .font(egui::FontId::monospace(26.0 * s))
                    .color(color),
            );
            ui.label(RichText::new(sub).small().color(Color32::from_rgb(0x99, 0x99, 0x99)));
        });
}

impl eframe::App for App {
    fn on_exit(&mut self) {
        // If this app started its own daemon, stop it. A daemon it merely
        // connected to is left alone.
        self.daemon.kill();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // Drain poll/auth messages.
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Sample(s, snap) => {
                    self.sample = s;
                    self.snapshot = Some(snap);
                }
                Msg::Auth(ok) => self.authed = ok,
                Msg::Daemon(s) => self.daemon_state = s,
            }
        }
        // Scale factor, shared with the power-flow view's drawing:
        // s = min(width/1024, height/600). The warp view repaints at
        // ~10 Hz for its animated flow lines; the sub-views only need
        // 1 Hz, and their text styles are re-derived from the startup
        // base sizes each frame so the scaling never compounds.
        let s = {
            let r = ui.ctx().content_rect();
            (r.width() / 1024.0).min(r.height() / 600.0).clamp(0.5, 3.0)
        };
        self.scale = s;
        if self.view == View::WarpCore {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        } else {
            // Capture the unscaled base styles on the first frame, then
            // re-derive the scaled style from them each frame.
            if self.base_text.is_empty() {
                self.base_text = ui
                    .style()
                    .text_styles
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
            }
            let mut style = (**ui.style()).clone();
            for (k, base) in &self.base_text {
                style
                    .text_styles
                    .insert(k.clone(), egui::FontId::new(base.size * s, base.family.clone()));
            }
            let sp = style.spacing.item_spacing;
            style.spacing.item_spacing = egui::Vec2::new(sp.x * s, sp.y * s);
            let bp = style.spacing.button_padding;
            style.spacing.button_padding = egui::Vec2::new(bp.x * s, bp.y * s);
            ui.set_style(std::sync::Arc::new(style));
        }

        if self.view == View::WarpCore {
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(Color32::BLACK).inner_margin(0.0))
                .show(ui, |ui| {
                    let alert_green = !self.sample.fault && self.sample.grid_present != Some(false);
                    if let Some(v) = warp::draw_warp_core(
                        ui,
                        &self.sample,
                        &self.sample.site_name,
                        &clock(),
                        &stardate(),
                        alert_green,
                        self.daemon_state.label(),
                    ) {
                        self.view = v;
                        if v == View::Settings && !self.settings_loaded {
                            self.refresh_settings();
                        }
                    }
                });
            return;
        }

        // ---- Non-warp views: top bar + left nav ----
        egui::Panel::top("topbar").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(RichText::new("OPEN SOLAR PI").color(warp::LCARS_ORANGE).strong());
                ui.label(RichText::new(self.view.label()).color(warp::LCARS_PEACH));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.authed {
                        if ui.button("Sign out").clicked() {
                            let _ = self.api.logout();
                            api::clear_token();
                            self.api.token = None;
                            self.authed = false;
                        }
                    } else if ui.button("Sign in").clicked() {
                        self.show_login = !self.show_login;
                    }
                    let status = if self.sample.live { "● Live" } else { "○ Waiting" };
                    ui.label(RichText::new(status).color(if self.sample.live {
                        Color32::from_rgb(0x40, 0xD0, 0x80)
                    } else {
                        Color32::from_rgb(0xCC, 0x66, 0x66)
                    }));
                    ui.label(RichText::new(self.daemon_state.describe()).small().color(warp::LCARS_PEACH));
                    ui.label(RichText::new(clock()).monospace());
                });
            });
            if self.show_login && !self.authed {
                ui.horizontal(|ui| {
                    ui.label("Edge Admin password:");
                    let pw = ui.add(
                        egui::TextEdit::singleline(&mut self.login_password)
                            .password(true)
                            .desired_width(160.0 * s),
                    );
                    ui.label("TOTP (if enabled):");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.login_totp).desired_width(90.0 * s),
                    );
                    if ui.button("Log in").clicked() || (pw.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                        let code = if self.login_totp.trim().is_empty() {
                            None
                        } else {
                            Some(self.login_totp.trim())
                        };
                        match self.api.login(&self.login_password.clone(), code) {
                            Ok(v) => {
                                if let Some(tok) = v.get("token").and_then(|t| t.as_str()) {
                                    api::save_token(tok);
                                    self.api.token = Some(tok.to_string());
                                    self.authed = true;
                                    self.login_msg = "Signed in.".to_string();
                                    self.show_login = false;
                                } else {
                                    self.login_msg = "Login answered without a token.".to_string();
                                }
                            }
                            Err(e) => self.login_msg = format!("Login failed: {e}"),
                        }
                        self.login_password.clear();
                        self.login_totp.clear();
                    }
                    if !self.login_msg.is_empty() {
                        ui.label(RichText::new(&self.login_msg).color(warp::LCARS_PINK));
                    }
                });
            }
        });

        egui::Panel::left("nav")
            .resizable(false)
            .default_size(150.0 * s)
            .show(ui, |ui| {
                ui.add_space(8.0 * s);
                for v in [
                    View::WarpCore,
                    View::Energy,
                    View::Devices,
                    View::Controls,
                    View::Alerts,
                    View::Settings,
                ] {
                    let color = match v {
                        View::WarpCore => warp::LCARS_PINK,
                        View::Energy => warp::LCARS_ORANGE,
                        View::Devices => warp::LCARS_BLUE,
                        View::Controls => warp::LCARS_ORANGE,
                        View::Alerts => warp::LCARS_PINK,
                        View::Settings => warp::LCARS_BLUE,
                    };
                    if pill_button(ui, v.label(), color, self.view == v, s) {
                        self.view = v;
                        if v == View::Settings && !self.settings_loaded {
                            self.refresh_settings();
                        }
                        if v == View::Alerts && self.alerts.is_none() {
                            self.load_alerts();
                        }
                        if v == View::Controls && self.read_only.is_none() {
                            self.load_control_state();
                        }
                    }
                    ui.add_space(6.0 * s);
                }
                ui.add_space(16.0 * s);
                ui.label(RichText::new(format!("PV {}", fmt_w(self.sample.pv_w))).monospace().small());
                ui.label(RichText::new(format!("Load {}", fmt_w(self.sample.load_w))).monospace().small());
                ui.label(RichText::new(format!("Batt {:.0}%", self.sample.soc)).monospace().small());
                ui.add_space(16.0 * s);
                if ui.button("Quit").clicked() {
                    std::process::exit(0);
                }
            });

        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| match self.view {
                View::WarpCore => {}
                View::Energy => self.energy_view(ui),
                View::Devices => self.devices_view(ui),
                View::Controls => self.controls_view(ui),
                View::Alerts => self.alerts_view(ui),
                View::Settings => self.settings_view(ui),
            });
        });
    }
}

impl App {
    fn load_alerts(&mut self) {
        match self.api.alert_events() {
            Ok(v) => {
                self.alerts = Some(v);
                self.alerts_msg.clear();
            }
            Err(e) => self.alerts_msg = format!("Could not load alerts: {e}"),
        }
    }

    fn load_control_state(&mut self) {
        if let Ok(cfg) = self.api.config() {
            self.read_only = cfg
                .get("control")
                .and_then(|c| c.get("read_only_mode"))
                .and_then(|v| v.as_bool());
        }
        self.offgrid_status = self.api.offgrid_status().ok();
    }

    fn need_auth_note(&self, ui: &mut egui::Ui) -> bool {
        if !self.authed {
            ui.label(
                RichText::new(
                    "Not signed in as Edge Admin — reads work, writes and settings need a sign-in (top bar).",
                )
                .color(warp::LCARS_PINK),
            );
            return true;
        }
        false
    }

    fn energy_view(&mut self, ui: &mut egui::Ui) {
        ui.heading("Energy");
        let s = self.sample.clone();
        ui.horizontal(|ui| {
            stat_card(ui, "SOLAR", &fmt_w(s.pv_w), &format!("{:.1} kWh today", s.pv_today_kwh.unwrap_or(0.0)), warp::LCARS_ORANGE, self.scale);
            stat_card(ui, "LOAD", &fmt_w(s.load_w), &format!("{:.1} kWh today", s.load_today_kwh.unwrap_or(0.0)), warp::LCARS_PEACH, self.scale);
            stat_card(ui, "BATTERY", &format!("{:.0}%", s.soc), &format!("{} · {:.1} V", fmt_w(s.batt_w), s.batt_v), warp::LCARS_LAVENDER, self.scale);
            stat_card(ui, "GRID", &fmt_w(s.grid_w), if s.grid_w > 20.0 { "Importing" } else if s.grid_w < -20.0 { "Exporting" } else { "Idle" }, warp::LCARS_BLUE, self.scale);
        });
        ui.add_space(10.0 * self.scale);
        // SOC bar.
        ui.label("Battery state of charge");
        let soc_bar = egui::ProgressBar::new((s.soc / 100.0).clamp(0.0, 1.0) as f32)
            .text(format!("{:.0}%  •  {:.1} / {:.1} kWh", s.soc, s.batt_remaining_kwh.unwrap_or(0.0), s.batt_full_kwh.unwrap_or(0.0)))
            .fill(warp::LCARS_LAVENDER);
        ui.add_sized([ui.available_width(), 22.0 * self.scale], soc_bar);
        ui.add_space(10.0 * self.scale);
        // Per-string solar (RX-12K has 4 MPPTs).
        ui.heading("Solar strings");
        if s.strings.is_empty() {
            ui.label("No per-string data — live snapshot only.");
        }
        for (label, pw, v) in &s.strings {
            ui.horizontal(|ui| {
                ui.label(RichText::new(label).monospace());
                let frac = (*pw / 3000.0).clamp(0.0, 1.0) as f32;
                ui.add(egui::ProgressBar::new(frac).fill(warp::LCARS_ORANGE).desired_width(260.0 * self.scale));
                ui.label(RichText::new(format!("{} · {:.0} V", fmt_w(*pw), v)).monospace());
            });
        }
        ui.add_space(10.0 * self.scale);
        // 24 h history chart.
        ui.horizontal(|ui| {
            ui.heading("Last 24 h");
            if ui.button("Refresh").clicked() {
                self.history = None;
            }
        });
        if self.history.is_none() {
            if let Ok(h) = self.api.history(24, 300) {
                self.history = Some(h);
            }
            self.totals = self.api.totals().ok();
            self.forecast = self.api.forecast().ok();
        }
        if let Some(h) = self.history.clone() {
            self.history_chart(ui, &h);
        } else {
            ui.label("History unavailable.");
        }
        if let Some(f) = &self.forecast {
            if let Some(pv) = f.get("tomorrow_pv_kwh").and_then(|v| v.as_f64()) {
                ui.label(format!("Forecast: tomorrow ≈ {:.1} kWh solar.", pv));
            }
        }
        if let Some(t) = &self.totals {
            if let Some(days) = t.get("days").and_then(|d| d.as_array()).and_then(|d| d.last()) {
                ui.label(format!(
                    "Today: PV {:.1} kWh · Load {:.1} kWh · Grid import {:.1} kWh · Grid export {:.1} kWh",
                    days.get("pv_kwh").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    days.get("load_kwh").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    days.get("grid_import_kwh").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    days.get("grid_export_kwh").and_then(|v| v.as_f64()).unwrap_or(0.0),
                ));
            }
        }
    }

    fn history_chart(&self, ui: &mut egui::Ui, h: &Value) {
        let pts: Vec<(f64, f64, f64, f64)> = h
            .get("points")
            .and_then(|p| p.as_array())
            .map(|arr| {
                arr.iter()
                    .map(|p| {
                        (
                            p.get("ts").and_then(|v| v.as_f64()).unwrap_or(0.0),
                            p.get("pv_w").and_then(|v| v.as_f64()).unwrap_or(0.0),
                            p.get("load_w").and_then(|v| v.as_f64()).unwrap_or(0.0),
                            p.get("battery_w").and_then(|v| v.as_f64()).unwrap_or(0.0),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        if pts.len() < 2 {
            ui.label("Not enough history points yet.");
            return;
        }
        let (resp, painter) = ui.allocate_painter(
            egui::Vec2::new(ui.available_width(), 180.0 * self.scale),
            egui::Sense::hover(),
        );
        let rect = resp.rect;
        let max_w = pts
            .iter()
            .map(|(_, pv, ld, _)| pv.max(*ld))
            .fold(1000.0f64, f64::max);
        let t0 = pts.first().map(|p| p.0).unwrap_or(0.0);
        let t1 = pts.last().map(|p| p.0).unwrap_or(1.0);
        let map = |t: f64, w: f64| -> egui::Pos2 {
            let x = rect.min.x + ((t - t0) / (t1 - t0).max(1.0)) as f32 * rect.width();
            let y = rect.max.y - (w / max_w) as f32 * rect.height();
            egui::Pos2::new(x, y)
        };
        painter.rect_filled(rect, 6.0, Color32::from_rgb(0x12, 0x12, 0x12));
        for (color, idx) in [(warp::LCARS_ORANGE, 1usize), (warp::LCARS_PEACH, 2), (warp::LCARS_LAVENDER, 3)] {
            let line: Vec<egui::Pos2> = pts
                .iter()
                .map(|p| {
                    let w = match idx {
                        1 => p.1,
                        2 => p.2,
                        _ => p.3,
                    };
                    map(p.0, w)
                })
                .collect();
            painter.add(egui::Shape::line(line, egui::Stroke::new(1.5 * self.scale, color)));
        }
        ui.label(RichText::new("— solar    — load    — battery").small().color(Color32::from_rgb(0x99, 0x99, 0x99)));
    }

    fn devices_view(&mut self, ui: &mut egui::Ui) {
        ui.heading("Devices");
        let Some(snap) = self.snapshot.clone() else {
            ui.label("Waiting for telemetry…");
            return;
        };
        if let Some(invs) = snap.get("inverters").and_then(|v| v.as_array()) {
            for inv in invs {
                let name = inv.get("name").and_then(|v| v.as_str()).unwrap_or("?");
                let model = inv.get("model").and_then(|v| v.as_str()).unwrap_or("?");
                let mode = inv.get("device_mode").and_then(|v| v.as_str()).unwrap_or("—");
                let online = inv.get("online").and_then(|v| v.as_bool()).unwrap_or(false);
                let temp = inv.get("inverter_temp_c").and_then(|v| v.as_f64());
                let load = inv.get("load_percentage").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let faults = inv.get("fault_codes").and_then(|v| v.as_array()).map(|a| a.len()).unwrap_or(0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(if online { "●" } else { "○" }).color(if online {
                        Color32::from_rgb(0x40, 0xD0, 0x80)
                    } else {
                        warp::LCARS_RED
                    }));
                    ui.label(RichText::new(format!("{name} — {model}")).strong());
                    ui.label(format!("mode {mode} · load {load:.0}%"));
                    if let Some(t) = temp {
                        ui.label(format!("{t:.1}°C"));
                    }
                    if faults > 0 {
                        ui.label(RichText::new(format!("{faults} fault(s)")).color(warp::LCARS_RED));
                    }
                });
            }
        }
        ui.add_space(8.0 * self.scale);
        ui.heading("Battery packs");
        if let Some(packs) = snap
            .get("battery_bank")
            .and_then(|b| b.get("packs"))
            .and_then(|p| p.as_array())
        {
            for (i, p) in packs.iter().enumerate() {
                ui.label(format!(
                    "Pack {}: SOC {:.0}% · SOH {:.0}% · {:.1} V · {:.1} A · {:.0} Ah remaining",
                    i + 1,
                    p.get("soc_pct").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    p.get("soh_pct").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    p.get("voltage_v").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    p.get("current_a").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    p.get("remaining_ah").and_then(|v| v.as_f64()).unwrap_or(0.0),
                ));
            }
        } else {
            ui.label("No per-pack data.");
        }
        ui.add_space(8.0 * self.scale);
        if let Ok(sys) = self.api.sys_status() {
            ui.label(format!(
                "System: {}",
                sys.get("hostname").and_then(|v| v.as_str()).unwrap_or("?")
            ));
        }
        if let Ok(profiles) = self.api.profiles() {
            if let Some(arr) = profiles.as_array() {
                ui.label(format!("{} inverter profiles shipped.", arr.len()));
            }
        }
    }
}

impl App {
    fn controls_view(&mut self, ui: &mut egui::Ui) {
        ui.heading("Controls");
        let ro = self.read_only.unwrap_or(true);
        if ro {
            ui.label(
                RichText::new("Read-only mode is ON — writes are blocked by the daemon. Turn it off in Settings → Write Safety (admin).")
                    .color(warp::LCARS_PINK),
            );
        }
        self.need_auth_note(ui);
        if ui.button("Reload control state").clicked() {
            self.load_control_state();
        }
        if !self.ctl_msg.is_empty() {
            ui.label(RichText::new(&self.ctl_msg).color(warp::LCARS_PEACH));
        }
        let enabled = self.authed && !ro;
        ui.add_space(8.0 * self.scale);
        ui.heading("Generator (AGS)");
        ui.horizontal(|ui| {
            for cmd in ["start", "stop", "exercise", "auto"] {
                let armed = self.ags_armed.as_deref() == Some(cmd);
                let label = if armed { format!("Confirm {cmd}?") } else { cmd.to_string() };
                if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                    if armed {
                        let fuel = self.ags_fuel.trim().parse::<f64>().ok();
                        match self.api.ags_command(cmd, fuel) {
                            Ok(v) => self.ctl_msg = v.get("message").and_then(|m| m.as_str()).unwrap_or("OK").to_string(),
                            Err(e) => self.ctl_msg = format!("AGS {cmd} failed: {e}"),
                        }
                        self.ags_armed = None;
                    } else {
                        self.ags_armed = Some(cmd.to_string());
                        self.ctl_msg = format!("{cmd} is armed — press again to confirm. Generator commands always ask twice.");
                    }
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label("Fuel added (units):");
            ui.add(egui::TextEdit::singleline(&mut self.ags_fuel).desired_width(60.0 * self.scale));
            if ui.add_enabled(enabled, egui::Button::new("Log fuel")).clicked() {
                let fuel = self.ags_fuel.trim().parse::<f64>().ok();
                match self.api.ags_command("log_fuel", fuel) {
                    Ok(v) => self.ctl_msg = v.get("message").and_then(|m| m.as_str()).unwrap_or("OK").to_string(),
                    Err(e) => self.ctl_msg = format!("Log fuel failed: {e}"),
                }
            }
        });
        ui.add_space(8.0 * self.scale);
        ui.heading("Load shedding");
        if let Some(st) = self.offgrid_status.clone() {
            let loads = st.get("loads").cloned().unwrap_or(Value::Null);
            for kind in ["shed", "dump"] {
                if let Some(arr) = loads.get(kind).and_then(|v| v.as_array()) {
                    for l in arr {
                        let id = l.get("id").and_then(|v| v.as_str()).unwrap_or("?");
                        let name = l.get("name").and_then(|v| v.as_str()).unwrap_or(id);
                        let state = l.get("state").and_then(|v| v.as_str()).unwrap_or("?");
                        ui.horizontal(|ui| {
                            ui.label(format!("{name} ({kind}): {state}"));
                            for mode in ["auto", "shed", "restore", "force_on", "force_off"] {
                                if ui.add_enabled(enabled, egui::Button::new(mode)).clicked() {
                                    match self.api.load_override(kind, id, mode) {
                                        Ok(v) => self.ctl_msg = v.get("message").and_then(|m| m.as_str()).unwrap_or("OK").to_string(),
                                        Err(e) => self.ctl_msg = format!("Load override failed: {e}"),
                                    }
                                    self.load_control_state();
                                }
                            }
                        });
                    }
                }
            }
        }
        ui.add_space(8.0 * self.scale);
        ui.heading("EV charger");
        if let Ok(ev) = self.api.ev_status() {
            ui.label(format!(
                "Mode: {} · {} A",
                ev.get("mode").and_then(|v| v.as_str()).unwrap_or("?"),
                ev.get("amps").and_then(|v| v.as_f64()).unwrap_or(0.0)
            ));
        }
        ui.horizontal(|ui| {
            ui.label("Amps:");
            ui.add(egui::TextEdit::singleline(&mut self.ev_amps).desired_width(50.0 * self.scale));
            for mode in ["auto_solar", "charge", "pause"] {
                if ui.add_enabled(enabled, egui::Button::new(mode)).clicked() {
                    let amps = self.ev_amps.trim().parse::<f64>().ok();
                    match self.api.ev_control(mode, amps) {
                        Ok(v) => self.ctl_msg = v.get("message").and_then(|m| m.as_str()).unwrap_or("OK").to_string(),
                        Err(e) => self.ctl_msg = format!("EV control failed: {e}"),
                    }
                }
            }
        });
        ui.add_space(8.0 * self.scale);
        ui.heading("Write a device setting");
        ui.label("Writes are capped by the daemon (daily cap, cooldown) and audited. Dry-run first is recommended.");
        ui.horizontal(|ui| {
            ui.label("Device:");
            ui.add(egui::TextEdit::singleline(&mut self.ws_device).desired_width(120.0 * self.scale).hint_text("e.g. rx-12k"));
            ui.label("Key:");
            ui.add(egui::TextEdit::singleline(&mut self.ws_key).desired_width(140.0 * self.scale));
            ui.label("Value:");
            ui.add(egui::TextEdit::singleline(&mut self.ws_value).desired_width(80.0 * self.scale));
            ui.checkbox(&mut self.ws_dry_run, "Dry run");
            if ui.add_enabled(enabled, egui::Button::new("Write")).clicked() {
                if let Ok(v) = self.ws_value.trim().parse::<f64>() {
                    match self.api.write_setting(&self.ws_device.clone(), &self.ws_key.clone(), v, self.ws_dry_run) {
                        Ok(r) => self.ctl_msg = format!("Write result: {}", r.get("status").and_then(|s| s.as_str()).unwrap_or("?")),
                        Err(e) => self.ctl_msg = format!("Write failed: {e}"),
                    }
                } else {
                    self.ctl_msg = "Value must be a number.".to_string();
                }
            }
        });
    }

    fn alerts_view(&mut self, ui: &mut egui::Ui) {
        ui.heading("Alerts");
        ui.horizontal(|ui| {
            if ui.button("Refresh").clicked() {
                self.load_alerts();
            }
            if !self.alerts_msg.is_empty() {
                ui.label(RichText::new(&self.alerts_msg).color(warp::LCARS_PINK));
            }
        });
        ui.label("Acknowledge is local-only here — the server never marks alerts resolved (no ack endpoint).");
        if let Some(a) = self.alerts.clone() {
            let events = a.as_array().cloned().unwrap_or_default();
            if events.is_empty() {
                ui.label("No alert events.");
            }
            for ev in events.iter().take(50) {
                let id = ev.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let sev = ev.get("severity").and_then(|v| v.as_str()).unwrap_or("info");
                let msg = ev.get("message").and_then(|v| v.as_str()).unwrap_or("?");
                let ts = ev.get("timestamp").and_then(|v| v.as_str()).unwrap_or("");
                let acked = self.acked.contains(&id);
                ui.horizontal(|ui| {
                    let color = match sev {
                        "critical" | "error" => warp::LCARS_RED,
                        "warning" => warp::LCARS_ORANGE,
                        _ => warp::LCARS_BLUE,
                    };
                    ui.label(RichText::new(format!("[{sev}]")).color(color).monospace());
                    ui.label(msg);
                    ui.label(RichText::new(ts).small().color(Color32::from_rgb(0x99, 0x99, 0x99)));
                    if acked {
                        ui.label(RichText::new("acked (local)").small().color(Color32::from_rgb(0x40, 0xD0, 0x80)));
                    } else if ui.small_button("Ack").clicked() {
                        self.acked.insert(id);
                    }
                });
            }
        } else {
            ui.label("Loading…");
        }
        ui.add_space(10.0 * self.scale);
        ui.heading("Test an alert channel");
        ui.horizontal(|ui| {
            ui.label("Kind:");
            egui::ComboBox::from_id_salt("test_kind")
                .selected_text(&self.test_kind)
                .show_ui(ui, |ui| {
                    for k in ["ntfy", "gotify", "telegram", "discord", "webhook"] {
                        ui.selectable_value(&mut self.test_kind, k.to_string(), k);
                    }
                });
            ui.label("Endpoint:");
            ui.add(egui::TextEdit::singleline(&mut self.test_endpoint).desired_width(260.0 * self.scale));
            if ui.button("Send test").clicked() {
                let ch = serde_json::json!({
                    "id": "test", "name": "test", "kind": self.test_kind,
                    "endpoint": self.test_endpoint, "enabled": true
                });
                match self.api.test_alert_channel(&ch) {
                    Ok(v) => self.test_msg = format!("Test: {}", v.get("ok").and_then(|o| o.as_bool()).map(|b| if b { "ok" } else { "failed" }).unwrap_or("?")),
                    Err(e) => self.test_msg = format!("Test failed: {e}"),
                }
            }
            if !self.test_msg.is_empty() {
                ui.label(&self.test_msg);
            }
        });
        ui.add_space(10.0 * self.scale);
        ui.heading("Local alert (no internet needed)");
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("dispatch_ch")
                .selected_text(&self.dispatch_channel)
                .show_ui(ui, |ui| {
                    for k in ["meshtastic_lora", "usb_gsm_sms", "cabin_beacon"] {
                        ui.selectable_value(&mut self.dispatch_channel, k.to_string(), k);
                    }
                });
            egui::ComboBox::from_id_salt("dispatch_sev")
                .selected_text(&self.dispatch_severity)
                .show_ui(ui, |ui| {
                    for k in ["info", "warning", "critical"] {
                        ui.selectable_value(&mut self.dispatch_severity, k.to_string(), k);
                    }
                });
            ui.add(egui::TextEdit::singleline(&mut self.dispatch_text).desired_width(220.0 * self.scale).hint_text("message"));
            if ui.button("Dispatch").clicked() {
                match self.api.dispatch_local_alert(&self.dispatch_channel.clone(), &self.dispatch_severity.clone(), &self.dispatch_text.clone()) {
                    Ok(_) => self.dispatch_result = "Dispatched.".to_string(),
                    Err(e) => self.dispatch_result = format!("Dispatch failed: {e}"),
                }
            }
            if ui.button("Silence beacon").clicked() {
                match self.api.silence_beacon() {
                    Ok(_) => self.dispatch_result = "Beacon silenced.".to_string(),
                    Err(e) => self.dispatch_result = format!("Silence failed: {e}"),
                }
            }
            if !self.dispatch_result.is_empty() {
                ui.label(&self.dispatch_result);
            }
        });
    }
}

impl App {
    fn settings_view(&mut self, ui: &mut egui::Ui) {
        ui.heading("Settings");
        self.need_auth_note(ui);
        if ui.button("Reload from daemon").clicked() {
            self.refresh_settings();
        }
        if !self.settings_msg.is_empty() {
            ui.label(RichText::new(&self.settings_msg).color(warp::LCARS_PEACH));
        }
        ui.horizontal(|ui| {
            // Section list.
            ui.vertical(|ui| {
                for (i, title) in settings::SECTION_TITLES.iter().enumerate() {
                    if ui.selectable_label(self.settings_section == i, *title).clicked() {
                        self.settings_section = i;
                    }
                }
            });
            ui.separator();
            ui.vertical(|ui| {
                let section = self.settings_section;
                ui.heading(settings::SECTION_TITLES[section]);
                ui.label(settings::section_note(section));
                ui.add_space(6.0 * self.scale);
                match section {
                    1 => self.settings_devices(ui),
                    11 => self.settings_profiles(ui),
                    12 => self.settings_appearance(ui),
                    13 => self.settings_security(ui),
                    _ => self.settings_generic(ui, section),
                }
            });
        });
    }

    fn settings_generic(&mut self, ui: &mut egui::Ui, section: usize) {
        let fields = settings::section_fields(section);
        for def in fields {
            let key = format!("{section}:{}", def.path);
            let mut text = self.field_value(section, def.path, def.kind);
            ui.horizontal(|ui| {
                ui.label(def.label);
                match def.kind {
                    "bool" => {
                        let mut on = text == "true";
                        if ui.checkbox(&mut on, "").changed() {
                            self.drafts.insert(key.clone(), on.to_string());
                        }
                    }
                    _ => {
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut text).desired_width(280.0 * self.scale),
                        );
                        if resp.changed() {
                            self.drafts.insert(key.clone(), text);
                        }
                        if !def.hint.is_empty() {
                            ui.label(RichText::new(def.hint).small().color(Color32::from_rgb(0x99, 0x99, 0x99)));
                        }
                    }
                }
            });
        }
        ui.add_space(8.0 * self.scale);
        if ui.button(format!("Save {}", settings::SECTION_TITLES[section])).clicked() {
            self.save_settings_section(section);
        }
    }

    fn settings_devices(&mut self, ui: &mut egui::Ui) {
        ui.label("Devices from the daemon config. Add or edit a device, then press Save Devices.");
        if let Some(cfg) = self.config.clone() {
            if let Some(devs) = cfg.get("devices").and_then(|d| d.as_array()) {
                for d in devs {
                    ui.label(format!(
                        "{} — {} · {} · {}",
                        d.get("id").and_then(|v| v.as_str()).unwrap_or("?"),
                        d.get("name").and_then(|v| v.as_str()).unwrap_or("?"),
                        d.get("transport_type").and_then(|v| v.as_str()).unwrap_or("?"),
                        d.get("host").and_then(|v| v.as_str()).unwrap_or("")
                    ));
                }
            }
        }
        ui.add_space(8.0 * self.scale);
        ui.heading("Add device");
        ui.horizontal(|ui| {
            ui.label("ID:");
            ui.add(egui::TextEdit::singleline(&mut self.dev_name).desired_width(110.0 * self.scale).hint_text("rx-12k"));
            ui.label("Transport:");
            egui::ComboBox::from_id_salt("dev_transport")
                .selected_text(&self.dev_transport)
                .show_ui(ui, |ui| {
                    for t in ["modbus_tcp", "modbus_rtu"] {
                        ui.selectable_value(&mut self.dev_transport, t.to_string(), t);
                    }
                });
            ui.label("Host:");
            ui.add(egui::TextEdit::singleline(&mut self.dev_host).desired_width(120.0 * self.scale));
            ui.label("Port:");
            ui.add(egui::TextEdit::singleline(&mut self.dev_port).desired_width(50.0 * self.scale));
            ui.label("Unit:");
            ui.add(egui::TextEdit::singleline(&mut self.dev_unit).desired_width(40.0 * self.scale));
        });
        if ui.button("Add device").clicked() {
            let mut dev = serde_json::json!({
                "id": self.dev_name.trim(),
                "name": self.dev_name.trim(),
                "transport_type": self.dev_transport,
                "host": self.dev_host.trim(),
                "port": self.dev_port.trim().parse::<u16>().unwrap_or(502),
                "unit_id": self.dev_unit.trim().parse::<u8>().unwrap_or(1),
            });
            if self.dev_transport == "modbus_rtu" {
                dev["transport_type"] = serde_json::json!("modbus_rtu");
            }
            match settings::validate_device(&dev, true, &[]) {
                Ok(()) => {
                    if let Some(mut cfg) = self.config.clone() {
                        let arr = cfg.get_mut("devices").and_then(|d| d.as_array_mut());
                        if let Some(arr) = arr {
                            arr.push(dev);
                            match self.api.save_config(&cfg) {
                                Ok(_) => {
                                    self.dev_msg = "Device added.".to_string();
                                    self.refresh_settings();
                                }
                                Err(e) => self.dev_msg = format!("Save failed: {e}"),
                            }
                        } else {
                            self.dev_msg = "Config has no devices array.".to_string();
                        }
                    } else {
                        self.dev_msg = "Load the config first (Reload).".to_string();
                    }
                }
                Err(e) => self.dev_msg = format!("Invalid device: {e}"),
            }
        }
        if !self.dev_msg.is_empty() {
            ui.label(&self.dev_msg);
        }
    }

    fn settings_profiles(&mut self, ui: &mut egui::Ui) {
        ui.label("Shipped hardware profiles are read-only. Custom profiles can be added (YAML) or deleted.");
        if self.profiles.is_none() {
            self.profiles = self.api.profiles().ok();
            self.custom_profiles = self.api.custom_profiles().ok();
        }
        if let Some(p) = &self.profiles {
            if let Some(arr) = p.as_array() {
                ui.label(format!("{} shipped profiles (all register_map_verified: false until a live scan).", arr.len()));
            }
        }
        if let Some(cp) = self.custom_profiles.clone() {
            if let Some(arr) = cp.get("profiles").and_then(|v| v.as_array()) {
                for pr in arr {
                    let id = pr.get("id").and_then(|v| v.as_str()).unwrap_or("?");
                    ui.horizontal(|ui| {
                        ui.label(format!("Custom: {id}"));
                        if ui.button("Delete").clicked() {
                            match self.api.delete_custom_profile(id) {
                                Ok(_) => {
                                    self.profile_msg = format!("Deleted {id}.");
                                    self.custom_profiles = self.api.custom_profiles().ok();
                                }
                                Err(e) => self.profile_msg = format!("Delete failed: {e}"),
                            }
                        }
                    });
                }
            }
        }
        ui.add_space(6.0 * self.scale);
        ui.label("New custom profile (YAML):");
        ui.add(egui::TextEdit::multiline(&mut self.profile_yaml).desired_width(560.0 * self.scale).desired_rows(8));
        ui.horizontal(|ui| {
            if ui.button("Validate YAML").clicked() {
                match self.api.validate_profile_yaml(&self.profile_yaml.clone()) {
                    Ok(v) => self.profile_msg = format!("Validate: {}", v.get("message").and_then(|m| m.as_str()).unwrap_or("ok")),
                    Err(e) => self.profile_msg = format!("Validate failed: {e}"),
                }
            }
            if ui.button("Save custom profile").clicked() {
                match self.api.save_custom_profile_yaml(&self.profile_yaml.clone()) {
                    Ok(v) => {
                        self.profile_msg = format!("Saved: {}", v.get("message").and_then(|m| m.as_str()).unwrap_or("ok"));
                        self.custom_profiles = self.api.custom_profiles().ok();
                    }
                    Err(e) => self.profile_msg = format!("Save failed: {e}"),
                }
            }
            if !self.profile_msg.is_empty() {
                ui.label(&self.profile_msg);
            }
        });
    }

    fn settings_appearance(&mut self, ui: &mut egui::Ui) {
        ui.label("Display theme for this device (saved on this device only). The power-flow view is always LCARS.");
        for t in ["lcars", "dark", "light", "daylight", "mockup"] {
            if ui.selectable_label(self.theme_id == t, t).clicked() {
                self.theme_id = t.to_string();
                api::save_theme(t);
            }
        }
    }

    fn settings_security(&mut self, ui: &mut egui::Ui) {
        ui.label("Edge admin sign-in and two-factor sign-in. Read-only data stays public — only writes and settings need a sign-in.");
        ui.horizontal(|ui| {
            ui.label(if self.authed { "Signed in as Edge Admin." } else { "Not signed in." });
            if self.authed && ui.button("Sign out").clicked() {
                let _ = self.api.logout();
                api::clear_token();
                self.api.token = None;
                self.authed = false;
            }
        });
        ui.add_space(8.0 * self.scale);
        ui.heading("Two-factor (TOTP)");
        if !self.authed {
            ui.label("Sign in first (top bar).");
            return;
        }
        if self.totp_uri.is_none() {
            if ui.button("Set up TOTP (get secret + QR)").clicked() {
                match self.api.setup_totp() {
                    Ok(v) => {
                        self.totp_secret = v.get("secret").and_then(|s| s.as_str()).map(|s| s.to_string());
                        self.totp_uri = v.get("otpauth_uri").and_then(|s| s.as_str()).map(|s| s.to_string());
                        self.totp_msg = "Scan the QR with your authenticator app, then enter a code to enable.".to_string();
                    }
                    Err(e) => self.totp_msg = format!("TOTP setup failed: {e}"),
                }
            }
        }
        if let Some(uri) = self.totp_uri.clone() {
            if self.totp_tex.is_none() || self.totp_tex_uri != uri {
                if let Some(img) = auth::qr_image(&uri, 0) {
                    self.totp_tex = Some(ui.ctx().load_texture("totp-qr", img, egui::TextureOptions::NEAREST));
                    self.totp_tex_uri = uri.clone();
                }
            }
            if let Some(tex) = &self.totp_tex {
                ui.image((tex.id(), egui::Vec2::new(180.0 * self.scale, 180.0 * self.scale)));
            }
            if let Some(secret) = &self.totp_secret {
                ui.label(format!("Secret (type it in if you cannot scan): {secret}"));
            }
            ui.horizontal(|ui| {
                ui.label("Code:");
                ui.add(egui::TextEdit::singleline(&mut self.totp_code).desired_width(100.0 * self.scale));
                if ui.button("Enable TOTP").clicked() {
                    match self.api.enable_totp(&self.totp_code.clone()) {
                        Ok(_) => {
                            self.totp_msg = "TOTP enabled.".to_string();
                            self.totp_secret = None;
                            self.totp_uri = None;
                            self.totp_tex = None;
                        }
                        Err(e) => self.totp_msg = format!("Enable failed: {e}"),
                    }
                    self.totp_code.clear();
                }
            });
        }
        ui.horizontal(|ui| {
            if ui.button("Disable TOTP (needs password)").clicked() {
                // Password is entered in the login box; reuse it if present.
                let pw = self.login_password.clone();
                if pw.is_empty() {
                    self.totp_msg = "Enter your admin password in the top-bar sign-in box first, then press Disable.".to_string();
                } else {
                    match self.api.disable_totp(&pw) {
                        Ok(_) => self.totp_msg = "TOTP disabled.".to_string(),
                        Err(e) => self.totp_msg = format!("Disable failed: {e}"),
                    }
                }
            }
            if !self.totp_msg.is_empty() {
                ui.label(&self.totp_msg);
            }
        });
        ui.label("Note: there are no recovery codes yet — keep the authenticator secret safe.");
    }
}

fn main() -> eframe::Result<()> {
    let mut base = std::env::var("OPENSOLAR_URL").unwrap_or_else(|_| "http://127.0.0.1:8080".to_string());
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--url" => {
                if let Some(u) = args.next() {
                    base = u;
                }
            }
            _ => {}
        }
    }
    let base = base.trim_end_matches('/').to_string();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1024.0, 600.0])
            .with_title("OpenSolarPi"),
        ..Default::default()
    };
    eframe::run_native(
        "OpenSolarPi (egui)",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(cc, base)))),
    )
}
