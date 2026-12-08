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
mod chat;
mod daemon;
mod first_run;
mod layout;
mod layout_controls;
mod layout_render;
mod lcars;
mod mockup;
mod settings;
mod sound;
mod warp;

use api::{Api, GuiMode};
use chrono::Local;
use daemon::{DaemonHandle, DaemonState};
use egui::{Color32, FontFamily, FontId, RichText};
use lcars::{AlertMode, Palette};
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
        // Phase 4 #24: `live` was hardcoded `true` for any parsed
        // snapshot — a dead poller's frozen frame read as "● Live".
        // The daemon now marks staleness explicitly; honour it. No flag
        // (older daemon) keeps the previous behaviour.
        live: snap
            .get("stale")
            .and_then(|v| v.as_bool())
            .map(|stale| !stale)
            .unwrap_or(true),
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

fn clock() -> String {
    Local::now().format("%I:%M %p").to_string()
}

/// 24-hour clock with seconds, for layout status-strip clocks.
fn clock_hms() -> String {
    Local::now().format("%H:%M:%S").to_string()
}

enum Msg {
    Sample(Sample, Value),
    Auth(bool),
    Daemon(DaemonState),
    FirstRun(first_run::SetupPoll, first_run::TsPoll),
    /// Voice-bar answer from a worker thread (see chat.rs): the
    /// transcript (spoken words, or the typed question), the reply
    /// text, and an error string when the turn failed instead of
    /// answering.
    Voice {
        transcript: String,
        reply: String,
        error: Option<String>,
    },
    /// Pi wake-word listener state from a worker thread that polled
    /// `GET /api/v1/voice/status`: `Some(true)` = listening for
    /// "hey Jarvis", `Some(false)` = listener off, `None` =
    /// unreachable / not signed in.
    VoiceStatus(Option<bool>),
}

struct App {
    api: Api,
    daemon: DaemonHandle,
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
    /// Kept so the voice bar can spawn a worker thread per turn and
    /// send the answer back as `Msg::Voice` (see chat.rs).
    tx: Sender<Msg>,
    /// Persistent voice-bar state (offline-only voice rework).
    voice: chat::VoiceBarState,
    /// Stop signal for the in-flight `arecord` worker thread, if the
    /// mic is recording right now.
    voice_stop_tx: Option<Sender<()>>,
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
    /// 24 h history / forecast / today rows sit behind a toggle so
    /// the basic Energy view (SOC + strings) fits 1024x600.
    show_history: bool,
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
    /// Only the first three fields of a section show by default; the
    /// rest sit behind a "Show all fields" toggle so the section fits
    /// 1024x600 (section 0 has 15 fields).
    show_all_fields: bool,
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
    theme: lcars::Theme,
    /// Home-screen GUI: LCARS (default on first boot) or the reworked
    /// light mockup flow. Switched in Settings → Appearance, saved
    /// on this device; only the WarpCore view changes.
    gui_mode: GuiMode,
    /// AGS command armed by its first tap on the mockup screen,
    /// awaiting the confirming second tap. Never shared with the
    /// hand-coded Controls view's own `ags_armed`.
    mockup_ags_armed: Option<String>,
    /// Transient mockup-screen notice (arming prompts, AGS results).
    mockup_msg: String,
    /// When the mockup screen last (re)fetched offgrid status.
    mockup_fetch_at: Option<Instant>,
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
    // LCARS theme state
    alert_mode: AlertMode,
    sounds_enabled: bool,
    prev_view: View,
    // Layout-driven screens (LCARdS Studio v2 JSON — see layout.rs).
    // When a screen's doc loaded, it renders instead of the
    // hand-coded view; when it failed to load, the hand-coded view
    // is the fallback and the error is in `layouts.errors`.
    layouts: layout_render::LayoutScreens,
    /// Settings subpage currently shown (file stem), if any; None =
    /// the settings menu.
    settings_subpage: Option<String>,
    /// Rolling live history per line-chart series, keyed
    /// "<widget-id>:<series-id>", seeded from demo values.
    layout_chart: HashMap<String, Vec<f64>>,
    /// When the current snapshot arrived (stale > 5 s → bindings
    /// show `—`, per the layout schema).
    snapshot_at: Option<Instant>,
    /// Render notes already logged once (dedupes the per-frame notes).
    layout_notes_seen: std::collections::HashSet<String>,
    /// Staged layout-control edits (Phase 4 #25), keyed by
    /// `configPath`. Flushed to the daemon by the page SAVE button.
    layout_pending: HashMap<String, Value>,
    /// When the layout configs were last (re)loaded.
    layout_cfg_loaded_at: Option<Instant>,
    /// Transient layout notice ("Saved.", arming prompts) + when set.
    layout_notice: String,
    layout_notice_at: Option<Instant>,
    /// AGS / OTA action armed by its first tap in a layout view,
    /// awaiting the confirming second tap. Never shared with the
    /// hand-coded Controls view's own `ags_armed`.
    layout_armed: Option<String>,
    /// First-run onboarding screen (Phase 1 #2 + 1b #3): shown on
    /// first boot while the site is unclaimed, never again once
    /// claimed. The boot screen when active.
    first_run: first_run::FirstRun,
}

/// Embed Antonio (OFL, assets/fonts/) as the proportional face. Without
/// this the app falls back to egui's default font, which alone breaks the
/// LCARS look. The default fonts stay in the list after Antonio so glyphs
/// it lacks (● ○ →) still render.
fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        lcars::FONT_ANTONIO.to_owned(),
        egui::FontData::from_static(include_bytes!("../assets/fonts/Antonio-Regular.ttf")).into(),
    );
    fonts.font_data.insert(
        lcars::FONT_ANTONIO_BOLD.to_owned(),
        egui::FontData::from_static(include_bytes!("../assets/fonts/Antonio-Bold.ttf")).into(),
    );
    // Proportional = Antonio first, then the egui defaults as fallback.
    let mut proportional = vec![lcars::FONT_ANTONIO.to_owned()];
    if let Some(existing) = fonts.families.get(&FontFamily::Proportional) {
        for f in existing {
            if f != lcars::FONT_ANTONIO {
                proportional.push(f.clone());
            }
        }
    }
    fonts
        .families
        .insert(FontFamily::Proportional, proportional);
    fonts.families.insert(
        FontFamily::Name(lcars::FONT_ANTONIO.into()),
        vec![lcars::FONT_ANTONIO.to_owned()],
    );
    fonts.families.insert(
        FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into()),
        vec![lcars::FONT_ANTONIO_BOLD.to_owned()],
    );
    ctx.set_fonts(fonts);
}

impl App {
    fn new(
        cc: &eframe::CreationContext<'_>,
        base: String,
        force_first_run: bool,
        demo_first_run: bool,
    ) -> Self {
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
                    .map(|v| {
                        v.get("authenticated")
                            .and_then(|b| b.as_bool())
                            .unwrap_or(false)
                    })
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
        // First-run screen: on unless a previous boot already claimed
        // the site (marker file), forced by --view firstrun, or demo
        // data for screenshots (--demo-firstrun). The poll thread
        // feeds it until the site is claimed, then exits.
        let show_first_run = demo_first_run || force_first_run || !api::load_setup_done();
        let first_run = first_run::FirstRun::new(show_first_run, demo_first_run);
        if show_first_run && !demo_first_run {
            let api4 = api.clone();
            let tx4 = tx.clone();
            std::thread::spawn(move || first_run::poll_loop(api4, tx4));
        }
        // a daemon binary sits next to this executable, start it in
        // demo mode. Never spawns a second daemon when one is already
        // running (e.g. the laptop's warp-core daemon on 8080).
        let daemon = daemon::manage(base.clone(), api.clone(), tx.clone());
        let theme =
            lcars::Theme::from_id(&api::load_theme().unwrap_or_else(|| "picard".to_string()));
        lcars::set_theme(theme);
        let sounds_enabled = api::load_sounds_enabled().unwrap_or(false);
        sound::set_enabled(sounds_enabled);
        // Layout screens: embedded JSONs, with a `layouts/` folder
        // next to the binary overriding them. A bad file is reported
        // here and its screen falls back to the hand-coded view.
        let layouts = layout_render::load_all_screens();
        if !layouts.errors.is_empty() {
            for e in &layouts.errors {
                eprintln!("layout: {e}");
            }
        }
        eprintln!(
            "layout: {} screens loaded from {}",
            layouts.docs.len(),
            layouts.source
        );
        let mut app = App {
            api,
            daemon,
            base_text: Vec::new(), // captured lazily on the first frame
            scale: 1.0,
            view: View::WarpCore,
            sample: Sample::default(),
            snapshot: None,
            rx,
            tx,
            voice: chat::VoiceBarState::new(),
            voice_stop_tx: None,
            authed: false,
            show_login: false,
            login_password: String::new(),
            login_totp: String::new(),
            login_msg: String::new(),
            history: None,
            history_at: None,
            totals: None,
            forecast: None,
            show_history: false,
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
            show_all_fields: false,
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
            theme,
            gui_mode: api::load_gui_mode().unwrap_or(GuiMode::Lcars),
            mockup_ags_armed: None,
            mockup_msg: String::new(),
            mockup_fetch_at: None,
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
            alert_mode: AlertMode::Green,
            sounds_enabled,
            prev_view: View::WarpCore,
            layouts,
            settings_subpage: None,
            layout_chart: HashMap::new(),
            snapshot_at: None,
            layout_notes_seen: Default::default(),
            layout_pending: HashMap::new(),
            layout_cfg_loaded_at: None,
            layout_notice: String::new(),
            layout_notice_at: None,
            layout_armed: None,
            first_run,
        };
        setup_fonts(&cc.egui_ctx);
        app.apply_theme(&cc.egui_ctx);
        // Kick off a first history/totals fetch lazily on the Energy view.
        app
    }

    fn apply_theme(&mut self, ctx: &egui::Context) {
        // LCARS is the flagship look: black background, the active
        // theme's body text and dark panel tone (the warp view is
        // always LCARS-themed via its palette; this sets the sub-view
        // egui widgets to match).
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = lcars::BLACK;
        visuals.window_fill = Color32::from_rgb(0x12, 0x12, 0x12);
        visuals.extreme_bg_color = lcars::BLACK;
        visuals.override_text_color = Some(lcars::text());
        visuals.widgets.noninteractive.bg_fill = lcars::dark();
        visuals.widgets.noninteractive.weak_bg_fill = lcars::dark();
        visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, lcars::text());
        ctx.set_visuals(visuals);
    }

    fn refresh_settings(&mut self) {
        self.config = self.api.config().ok();
        self.offgrid_cfg = self.api.offgrid_config().ok();
        self.plugins_cfg = self.api.get("/api/v1/plugins/config").ok();
        self.settings_loaded = true;
        self.drafts.clear();
        if self.config.is_none() {
            self.settings_msg =
                "Could not load settings — sign in as Edge Admin first.".to_string();
        } else {
            self.settings_msg = String::new();
        }
    }

    fn set_layout_notice(&mut self, msg: impl Into<String>) {
        self.layout_notice = msg.into();
        self.layout_notice_at = Some(Instant::now());
    }

    /// Read-only state for layout GEN gating, read from the loaded
    /// app config (top-level `read_only_mode`; defaults to locked
    /// when nothing is loaded). NOTE: the hand-coded Controls view's
    /// `load_control_state` reads `control.read_only_mode`, which
    /// does not exist — that path always yields `None`/locked. This
    /// helper reads the real field; fixing the other path is a
    /// separate (one-line) job.
    fn layout_read_only(&self) -> bool {
        self.config
            .as_ref()
            .and_then(|c| c.get("read_only_mode"))
            .and_then(|v| v.as_bool())
            .unwrap_or(true)
    }

    /// Flush staged layout-control edits to the daemon, grouped by
    /// config document (fetch-modify-save on the already-loaded
    /// docs). Clears only the edits that saved; failures keep their
    /// edits staged and say so in the notice.
    fn flush_layout_pending(&mut self) {
        if self.layout_pending.is_empty() {
            self.set_layout_notice("Nothing to save.");
            return;
        }
        if !self.authed {
            self.set_layout_notice("Sign in as Edge Admin first — writes need a sign-in.");
            return;
        }
        let (app, offgrid, plugins) = layout_controls::apply_pending(
            &self.layout_pending,
            self.config.as_ref(),
            self.offgrid_cfg.as_ref(),
            self.plugins_cfg.as_ref(),
        );
        let mut saved = 0;
        let mut errors: Vec<String> = Vec::new();
        if let Some(doc) = app {
            match self.api.save_config(&doc) {
                Ok(_) => saved += 1,
                Err(e) => errors.push(format!("app config: {e}")),
            }
        }
        if let Some(doc) = offgrid {
            match self.api.save_offgrid_config(&doc) {
                Ok(_) => saved += 1,
                Err(e) => errors.push(format!("off-grid config: {e}")),
            }
        }
        if let Some(doc) = plugins {
            match self.api.save_plugins(&doc) {
                Ok(_) => saved += 1,
                Err(e) => errors.push(format!("plugins config: {e}")),
            }
        }
        if errors.is_empty() {
            self.layout_pending.clear();
            self.refresh_settings();
            self.layout_cfg_loaded_at = Some(Instant::now());
            self.set_layout_notice(format!("Saved {saved} section(s)."));
        } else {
            self.set_layout_notice(format!("Save failed: {}", errors.join("; ")));
        }
    }

    /// Apply one frame's layout control actions (Phase 4 #25).
    fn apply_layout_controls(&mut self, controls: Vec<layout_controls::ControlAction>) {
        use layout_controls::ControlAction;
        for ctl in controls {
            match ctl {
                ControlAction::Stage { path, value } => {
                    if !self.authed {
                        self.set_layout_notice(
                            "Sign in as Edge Admin first — writes need a sign-in.",
                        );
                        continue;
                    }
                    self.layout_pending.insert(path, value);
                }
                ControlAction::Save => self.flush_layout_pending(),
                ControlAction::Ags { command } => {
                    // GEN stays safety-gated: two taps, and the daemon
                    // itself evaluates the AGS interlocks on the
                    // command — never a bare tap.
                    if !self.authed {
                        self.set_layout_notice(
                            "Sign in as Edge Admin first — generator commands need a sign-in.",
                        );
                        continue;
                    }
                    if self.layout_read_only() {
                        self.set_layout_notice(
                            "Read-only mode is ON — writes are blocked by the daemon.",
                        );
                        continue;
                    }
                    if self.layout_armed.as_deref() == Some(command.as_str()) {
                        match self.api.ags_command(&command, None) {
                            Ok(v) => self.set_layout_notice(
                                v.get("message").and_then(|m| m.as_str()).unwrap_or("OK"),
                            ),
                            Err(e) => self.set_layout_notice(format!("AGS {command} failed: {e}")),
                        }
                        self.layout_armed = None;
                    } else {
                        self.layout_armed = Some(command.clone());
                        self.set_layout_notice(format!(
                            "{command} is armed — press again to confirm. Generator commands always ask twice."
                        ));
                    }
                }
                ControlAction::OtaRollback => {
                    if !self.authed {
                        self.set_layout_notice(
                            "Sign in as Edge Admin first — rollback needs a sign-in.",
                        );
                        continue;
                    }
                    if self.layout_armed.as_deref() == Some("ota:rollback") {
                        match self.api.rollback_ota() {
                            Ok(_) => self.set_layout_notice("Rolling back to the previous image."),
                            Err(e) => self.set_layout_notice(format!("OTA rollback failed: {e}")),
                        }
                        self.layout_armed = None;
                    } else {
                        self.layout_armed = Some("ota:rollback".to_string());
                        self.set_layout_notice(
                            "Rollback is armed — press again to confirm. The Pi will reboot to the previous image.",
                        );
                    }
                }
            }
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

/// A Picard `Standard` button: sharp rectangle, orange-red side bar +
/// black strip at the far left, label right-aligned and vertically
/// centred. Wraps `warp::shape_btn`.
fn lcars_button(ui: &mut egui::Ui, label: &str, color: Color32, w: f32, h: f32) -> bool {
    lcars_button_enabled(ui, label, color, w, h, true)
}

/// Same, but greyed out and unclickable when disabled — drawn directly,
/// never through `shape_btn`, so a disabled button can neither sound
/// nor fire.
fn lcars_button_enabled(
    ui: &mut egui::Ui,
    label: &str,
    color: Color32,
    w: f32,
    h: f32,
    enabled: bool,
) -> bool {
    if !enabled {
        // Disabled: the same Standard shape, desaturated fill + bar —
        // drawn directly (shape_static), never through shape_btn, so a
        // disabled button can neither sound nor fire.
        let (rect, _) = ui.allocate_exact_size(egui::Vec2::new(w, h), egui::Sense::hover());
        let p = ui.painter().clone();
        let fs = (h * 0.38).max(9.0);
        crate::warp::shape_static(
            &p,
            rect,
            lcars::desaturate(color, 0.85),
            lcars::desaturate(lcars::orange_red(), 0.85),
            crate::warp::BtnShape::Standard,
            label,
            fs,
            lcars::TEXT_ON_LIGHT,
        );
        return false;
    }
    // Enabled: reserve the rect in the layout flow, then draw the real
    // LCARS button through shape_btn (hover glow, tap bounce, sounds).
    // NOTE: this used to call lcars_button() again — infinite mutual
    // recursion that hung every sub-view on its first frame.
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::new(w, h), egui::Sense::click());
    let p = ui.painter().clone();
    let fs = (h * 0.38).max(9.0);
    crate::warp::shape_btn(
        &p,
        ui,
        rect,
        color,
        lcars::orange_red(),
        crate::warp::BtnShape::Standard,
        label,
        fs,
        lcars::TEXT_ON_LIGHT,
    )
}

/// A `bar-label` section heading: a coloured bar, text on black breaking
/// the bar, bottom-right (LCARdS `bar-label-*`).
fn bar_label(ui: &mut egui::Ui, text: &str, color: Color32, s: f32) {
    let w = ui.available_width();
    let h = 20.0 * s;
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::new(w, h), egui::Sense::hover());
    let p = ui.painter().clone();
    p.rect_filled(rect, 0.0, color);
    p.text(
        egui::Pos2::new(rect.max.x - 8.0 * s, rect.max.y - 3.0 * s),
        egui::Align2::RIGHT_BOTTOM,
        text,
        FontId::new(
            (12.0 * s).max(9.0),
            FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into()),
        ),
        lcars::TEXT_ON_LIGHT,
    );
    ui.add_space(4.0 * s);
}

/// A readings-table row: label left, value right-aligned, on black.
fn readings_row(ui: &mut egui::Ui, label: &str, value: &str, s: f32) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(label)
                .font(FontId::new(
                    (12.0 * s).max(9.0),
                    FontFamily::Name(lcars::FONT_ANTONIO.into()),
                ))
                .color(lcars::text()),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(value)
                    .font(FontId::new(
                        (12.0 * s).max(9.0),
                        FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into()),
                    ))
                    .color(lcars::text_number()),
            );
        });
    });
}

/// An LCARS gauge bank: level fill on black, square corners, no rounded
/// outline. Label + value ride on the right, in Antonio.
fn gauge_bar(ui: &mut egui::Ui, frac: f32, text: &str, color: Color32, s: f32) {
    let w = ui.available_width();
    let h = 20.0 * s;
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::new(w, h), egui::Sense::hover());
    let p = ui.painter().clone();
    p.rect_filled(rect, 0.0, lcars::dark());
    let fill_w = rect.width() * frac.clamp(0.0, 1.0);
    if fill_w > 1.0 {
        p.rect_filled(
            egui::Rect::from_min_size(rect.min, egui::Vec2::new(fill_w, rect.height())),
            0.0,
            color,
        );
    }
    p.text(
        egui::Pos2::new(rect.max.x - 8.0 * s, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        text,
        FontId::new(
            (12.0 * s).max(9.0),
            FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into()),
        ),
        lcars::TEXT_ON_LIGHT,
    );
}

/// An LCARS text field: black field, tan text; a 1 px quaternary edge
/// only while focused.
fn lcars_text_edit(ui: &mut egui::Ui, text: &mut String, width: f32, s: f32) -> egui::Response {
    let resp = ui.add(
        egui::TextEdit::singleline(text)
            .desired_width(width)
            .font(FontId::new(
                (13.0 * s).max(9.0),
                FontFamily::Name(lcars::FONT_ANTONIO.into()),
            ))
            .text_color(lcars::text()),
    );
    if resp.has_focus() {
        let p = ui.painter().clone();
        p.rect_stroke(
            resp.rect,
            0.0,
            egui::Stroke::new(1.0 * s, lcars::primary_gray()),
            egui::StrokeKind::Middle,
        );
    }
    resp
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
                    self.update_chart_rolling(&snap);
                    self.snapshot = Some(snap);
                    self.snapshot_at = Some(Instant::now());
                }
                Msg::Auth(ok) => self.authed = ok,
                Msg::FirstRun(setup, ts) => {
                    let was_active = self.first_run.active;
                    self.first_run.apply_poll(setup, ts);
                    if was_active && !self.first_run.active {
                        // Claimed: the screen disappears forever.
                        api::save_setup_done();
                        self.view = View::WarpCore;
                    }
                }
                // Daemon state is tracked by the daemon thread; the
                // app no longer shows it (the status line is just
                // "Live" + the live numbers now). The binding keeps
                // the message payload from warning as unread.
                Msg::Daemon(s) => {
                    let _ = s;
                }
                Msg::Voice {
                    transcript,
                    reply,
                    error,
                } => {
                    self.voice.busy = false;
                    self.voice.recording = false;
                    self.voice_stop_tx = None;
                    if let Some(err) = error {
                        self.voice.notice = err;
                        self.voice.last_line = "I couldn't answer that.".to_string();
                    } else if transcript.is_empty() {
                        self.voice.last_line = reply;
                    } else {
                        self.voice.last_line = format!("“{transcript}” — {reply}");
                    }
                }
                Msg::VoiceStatus(listening) => {
                    self.voice.polling = false;
                    self.voice.status_at = Some(Instant::now());
                    self.voice.listener = match listening {
                        Some(true) => chat::ListenerState::Listening,
                        Some(false) => chat::ListenerState::Off,
                        None => chat::ListenerState::Unavailable,
                    };
                }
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
        // ---- First-run screen (Phase 1 #2 + 1b #3) ----
        // The boot screen while the site is unclaimed: it replaces
        // every other view (layout screens included) and never appears
        // again once claimed.
        if self.first_run.active {
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(Color32::BLACK).inner_margin(0.0))
                .show(ui, |ui| {
                    self.first_run_view(ui);
                });
            return;
        }
        // ---- Persistent voice bar (offline-only voice rework) ----
        // A top strip on every screen except first-run: mic
        // push-to-talk + typed questions + the Pi listener state.
        // Panels are added before any CentralPanel in the frame, so
        // the layout / warp / shell screens below shrink to fit.
        egui::Panel::top("voice_bar")
            .frame(egui::Frame::new().fill(Color32::BLACK).inner_margin(0.0))
            .show(ui, |ui| {
                self.voice_bar(ui);
            });
        // Alert mode from live data: fault = red, grid down = yellow,
        // else nominal green. A mode change recolours the whole shell
        // (palette shift) and plays the alert sound.
        let mode = if self.sample.fault {
            AlertMode::Red
        } else if self.sample.grid_present == Some(false) {
            AlertMode::Yellow
        } else {
            AlertMode::Green
        };
        if mode != self.alert_mode {
            match mode {
                AlertMode::Red => sound::play(lcars::SoundEvent::AlertRed),
                AlertMode::Yellow => sound::play(lcars::SoundEvent::AlertYellow),
                AlertMode::Green => sound::play(lcars::SoundEvent::AlertClear),
                _ => {}
            }
            self.alert_mode = mode;
        }
        let pal = Palette::shifted(mode);
        // View-switch chime (no fade — the new view appears instantly).
        if self.view != self.prev_view {
            self.prev_view = self.view;
            sound::play(lcars::SoundEvent::ViewSwitch);
        }
        // Layout screens animate (flow dashes, alert band), so they
        // repaint at ~10 Hz like the warp view; hand-coded sub-views
        // only need the 1 Hz style path below.
        let layout_active = self.layout_doc_for_view().is_some();
        if self.view == View::WarpCore || layout_active {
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
                style.text_styles.insert(
                    k.clone(),
                    egui::FontId::new(base.size * s, base.family.clone()),
                );
            }
            let sp = style.spacing.item_spacing;
            style.spacing.item_spacing = egui::Vec2::new(sp.x * s, sp.y * s);
            let bp = style.spacing.button_padding;
            style.spacing.button_padding = egui::Vec2::new(bp.x * s, bp.y * s);
            ui.set_style(std::sync::Arc::new(style));
        }

        // ---- Mockup home screen (Settings → Appearance opt-in) ----
        // Replaces the LCARS power-flow screen only; every other view
        // keeps its layout / hand-coded rendering, and the layout nav's
        // POWER FLOW button returns here while the mode is Mockup.
        if self.gui_mode == GuiMode::Mockup && self.view == View::WarpCore {
            // Keep offgrid status fresh enough for the generator card:
            // fetch on first entry and at most every 30 s (blocking,
            // like the energy view's lazy totals fetch).
            let due = self
                .mockup_fetch_at
                .map(|t| t.elapsed() > Duration::from_secs(30))
                .unwrap_or(true);
            if due {
                self.offgrid_status = self.api.offgrid_status().ok();
                self.mockup_fetch_at = Some(Instant::now());
            }
            ui.ctx().request_repaint_after(Duration::from_millis(100));
            let clock_str = clock();
            let data = mockup::MockupData {
                sample: &self.sample,
                snapshot: self.snapshot.as_ref(),
                offgrid: self.offgrid_status.as_ref(),
                authed: self.authed,
                clock: &clock_str,
                age_secs: self.snapshot_at.map(|t| t.elapsed().as_secs()),
            };
            let mut ags_armed = std::mem::take(&mut self.mockup_ags_armed);
            let mut msg = std::mem::take(&mut self.mockup_msg);
            let action = egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(mockup::BG).inner_margin(0.0))
                .show(ui, |ui| {
                    mockup::draw_mockup_flow(ui, &data, &mut ags_armed, &mut msg)
                })
                .inner;
            self.mockup_ags_armed = ags_armed;
            self.mockup_msg = msg;
            match action {
                mockup::MockupAction::None => {}
                mockup::MockupAction::Navigate(v) => self.on_navigate(v),
                mockup::MockupAction::SwitchToLcars => {
                    self.gui_mode = GuiMode::Lcars;
                    api::save_gui_mode(GuiMode::Lcars);
                }
                mockup::MockupAction::Ags(cmd) => match self.api.ags_command(cmd, None) {
                    Ok(v) => {
                        self.mockup_msg = v
                            .get("message")
                            .and_then(|m| m.as_str())
                            .unwrap_or("OK")
                            .to_string();
                        self.load_control_state();
                    }
                    Err(e) => self.mockup_msg = format!("AGS {cmd} failed: {e}"),
                },
            }
            return;
        }

        // ---- Layout-driven views (LCARdS Studio screens) ----
        // The layout doc is the whole screen — elbows, nav, content,
        // status strip — so the hand-coded shell below is skipped.
        // A screen whose doc failed to load falls through to the
        // hand-coded view instead.
        if layout_active {
            // Keep the config docs fresh enough for wired controls:
            // reload on first layout view and at most every 60 s
            // (skipped while hand-coded settings drafts are open, so
            // a background refresh never wipes an in-progress edit).
            let stale = self
                .layout_cfg_loaded_at
                .map(|t| t.elapsed() > Duration::from_secs(60))
                .unwrap_or(true);
            if stale && self.drafts.is_empty() {
                self.refresh_settings();
                self.layout_cfg_loaded_at = Some(Instant::now());
            }
            if let Some(t) = self.layout_notice_at {
                if t.elapsed() > Duration::from_secs(5) {
                    self.layout_notice.clear();
                    self.layout_notice_at = None;
                }
            }
            let mut nav = layout_render::LayoutNav::None;
            let mut controls: Vec<layout_controls::ControlAction> = Vec::new();
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(Color32::BLACK).inner_margin(0.0))
                .show(ui, |ui| {
                    if let Some(doc) = self.layout_doc_for_view() {
                        // Phase 4 #24: the daemon marks a dead poller's
                        // snapshot stale explicitly — trust that flag over
                        // the arrival clock, which only proves the frame
                        // is new, not that the data in it is live.
                        let daemon_stale = self
                            .snapshot
                            .as_ref()
                            .and_then(|s| s.get("stale"))
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        let fresh = !daemon_stale
                            && self
                                .snapshot_at
                                .map(|t| t.elapsed() <= Duration::from_secs(5))
                                .unwrap_or(false);
                        let data = layout_render::RenderData {
                            snapshot: self.snapshot.as_ref(),
                            fresh,
                            chart_rolling: &self.layout_chart,
                            alert_mode: self.alert_mode,
                            alerts: self.alerts.as_ref(),
                            app_config: self.config.as_ref(),
                            offgrid_config: self.offgrid_cfg.as_ref(),
                            plugins_config: self.plugins_cfg.as_ref(),
                            pending: &self.layout_pending,
                            armed_ags: self
                                .layout_armed
                                .as_deref()
                                .and_then(|a| a.strip_prefix("ags:")),
                            notice: if self.layout_notice.is_empty() {
                                None
                            } else {
                                Some(self.layout_notice.as_str())
                            },
                            time: ui.input(|i| i.time) as f32,
                            clock: clock_hms(),
                        };
                        let outcome = layout_render::draw_layout(ui, doc, &data);
                        for note in outcome.notes {
                            if self.layout_notes_seen.insert(note.clone()) {
                                eprintln!("layout: {note}");
                            }
                        }
                        nav = outcome.nav;
                        controls = outcome.controls;
                    }
                });
            self.apply_layout_controls(controls);
            match nav {
                layout_render::LayoutNav::View(v) => self.on_navigate(v),
                layout_render::LayoutNav::SettingsSubpage(stem) => {
                    self.settings_subpage = Some(stem);
                }
                layout_render::LayoutNav::SettingsMenu => {
                    self.settings_subpage = None;
                }
                layout_render::LayoutNav::SetTheme(id) => {
                    // Same three calls as the hand-coded Settings theme
                    // picker: switch now, persist on this device, and
                    // restyle the hand-coded views. Layout screens pick
                    // the new palette up next frame (device_theme_palette).
                    let t = lcars::Theme::from_id(&id);
                    self.theme = t;
                    lcars::set_theme(t);
                    api::save_theme(t.id());
                    self.apply_theme(ui.ctx());
                }
                layout_render::LayoutNav::None => {}
            }
            return;
        }

        if self.view == View::WarpCore {
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(Color32::BLACK).inner_margin(0.0))
                .show(ui, |ui| {
                    if let Some(v) = warp::draw_warp_core(
                        ui,
                        &self.sample,
                        &self.sample.site_name,
                        &clock(),
                        &pal,
                        mode,
                    ) {
                        self.on_navigate(v);
                    }
                });
            return;
        }

        // ---- Non-warp views: the shared LCARS shell + content ----
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(Color32::BLACK).inner_margin(0.0))
            .show(ui, |ui| {
                let avail = ui.available_rect_before_wrap();
                let (origin, s) = warp::shell_scale(avail);
                let p = ui.painter().clone();
                p.rect_filled(avail, 0.0, lcars::BLACK);
                warp::draw_shell_top_frame(
                    &p,
                    origin,
                    s,
                    &self.sample,
                    &self.sample.site_name,
                    &pal,
                );
                if let Some(v) = warp::draw_shell_nav(&p, ui, origin, s, self.view, &pal) {
                    self.on_navigate(v);
                }
                warp::draw_shell_separator(&p, origin, s, &self.view.label().to_uppercase(), &pal);
                warp::draw_shell_bottom(
                    &p,
                    origin,
                    s,
                    &clock(),
                    mode,
                    &pal,
                    ui.input(|i| i.time) as f32,
                );
                // Content area: the bottom frame, below the separator.
                let content_rect = egui::Rect::from_min_max(
                    egui::Pos2::new(origin.x + warp::CONTENT_X * s, origin.y + warp::BOT_Y * s),
                    egui::Pos2::new(origin.x + warp::CONTENT_R * s, origin.y + warp::BOT_END * s),
                );
                let mut cui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(content_rect)
                        .layout(egui::Layout::top_down(egui::Align::LEFT)),
                );
                self.status_row(&mut cui, s);
                if self.show_login && !self.authed {
                    self.login_row(&mut cui, s);
                }
                egui::ScrollArea::vertical().show(&mut cui, |ui| match self.view {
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
    /// The layout document for the current view, if it loaded: the
    /// settings subpage when one is open, else the view's screen.
    fn layout_doc_for_view(&self) -> Option<&layout::LayoutDoc> {
        if self.view == View::Settings {
            if let Some(stem) = &self.settings_subpage {
                return self
                    .layouts
                    .get(stem)
                    .or_else(|| self.layouts.get("opensolarpi-settings"));
            }
        }
        self.layouts.get(layout_render::stem_for_view(self.view))
    }

    /// Append one live point per bound line-chart series in the active
    /// layout (Studio `line-chart`: rolling window seeded from the
    /// series' demo values, appended once per poll).
    fn update_chart_rolling(&mut self, snap: &Value) {
        // Collect the jobs first: the doc borrow must end before the
        // rolling map is mutated.
        let jobs: Vec<(String, layout::Binding, Vec<f64>)> = match self.layout_doc_for_view() {
            Some(doc) => doc
                .visible_widgets()
                .filter(|w| w.widget_type == layout::WidgetType::LineChart)
                .flat_map(|w| {
                    w.chart_series
                        .as_deref()
                        .unwrap_or(&[])
                        .iter()
                        .filter(|sr| {
                            sr.binding
                                .as_ref()
                                .map(|b| b.source == layout::BindingSource::Opensolarpi)
                                .unwrap_or(false)
                        })
                        .map(|sr| {
                            (
                                format!("{}:{}", w.id, sr.id),
                                sr.binding.clone().unwrap(),
                                sr.values.clone().unwrap_or_default(),
                            )
                        })
                        .collect::<Vec<_>>()
                })
                .collect(),
            None => Vec::new(),
        };
        for (key, b, demo) in jobs {
            let Some(r) = layout::resolve_binding(snap, &b) else {
                continue;
            };
            let Some(num) = r.display_numeric else {
                continue;
            };
            let cap = demo.len().max(1);
            let entry = self.layout_chart.entry(key).or_insert_with(|| demo.clone());
            entry.push(num);
            while entry.len() > cap {
                entry.remove(0);
            }
        }
    }

    /// Navigation with the per-view lazy loads.
    fn on_navigate(&mut self, v: View) {
        self.view = v;
        if v != View::Settings {
            self.settings_subpage = None;
        }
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

    /// Live status + sign in/out, above the content. Just "Live" and
    /// the live numbers — no daemon bookkeeping on screen.
    fn status_row(&mut self, ui: &mut egui::Ui, s: f32) {
        ui.horizontal(|ui| {
            let status = if self.sample.live {
                "● Live"
            } else {
                "○ Waiting"
            };
            ui.label(RichText::new(status).color(if self.sample.live {
                Color32::from_rgb(0x40, 0xD0, 0x80)
            } else {
                lcars::orange_red()
            }));
            ui.label(
                RichText::new(format!(
                    "PV {} · Load {} · Batt {:.0}%",
                    fmt_w(self.sample.pv_w),
                    fmt_w(self.sample.load_w),
                    self.sample.soc
                ))
                .monospace()
                .small()
                .color(lcars::text()),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if lcars_button(ui, "Quit", lcars::orange_red(), 64.0 * s, 20.0 * s) {
                    std::process::exit(0);
                }
                if self.authed {
                    if lcars_button(ui, "Sign out", lcars::bright_blue(), 90.0 * s, 20.0 * s) {
                        let _ = self.api.logout();
                        api::clear_token();
                        self.api.token = None;
                        self.authed = false;
                    }
                } else if lcars_button(ui, "Sign in", lcars::bright_blue(), 90.0 * s, 20.0 * s) {
                    self.show_login = !self.show_login;
                }
            });
        });
        ui.add_space(4.0 * s);
    }

    /// Edge Admin sign-in row (top of the content area).
    fn login_row(&mut self, ui: &mut egui::Ui, s: f32) {
        ui.horizontal(|ui| {
            ui.label("Edge Admin password:");
            let pw = ui.add(
                egui::TextEdit::singleline(&mut self.login_password)
                    .password(true)
                    .desired_width(160.0 * s)
                    .font(FontId::new(
                        (13.0 * s).max(9.0),
                        FontFamily::Name(lcars::FONT_ANTONIO.into()),
                    ))
                    .text_color(lcars::text()),
            );
            ui.label("TOTP (if enabled):");
            lcars_text_edit(ui, &mut self.login_totp, 90.0 * s, s);
            if lcars_button(ui, "Log in", lcars::accent(), 80.0 * s, 26.0 * s)
                || (pw.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
            {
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
                ui.label(RichText::new(&self.login_msg).color(lcars::orange_red()));
            }
        });
        ui.add_space(4.0 * s);
    }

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
                .color(lcars::orange_red()),
            );
            return true;
        }
        false
    }

    fn energy_view(&mut self, ui: &mut egui::Ui) {
        bar_label(ui, "ENERGY", lcars::accent(), self.scale);
        // No duplicate of the shell's top four pills (PV / load / battery /
        // generator) here — the top line is the single source. This view
        // shows only its own content: SOC, strings, history, forecast.
        let s = self.sample.clone();
        // SOC bar.
        bar_label(ui, "BATTERY STATE OF CHARGE", lcars::blue(), self.scale);
        gauge_bar(
            ui,
            (s.soc / 100.0).clamp(0.0, 1.0) as f32,
            &format!(
                "{:.0}%  •  {:.1} / {:.1} kWh",
                s.soc,
                s.batt_remaining_kwh.unwrap_or(0.0),
                s.batt_full_kwh.unwrap_or(0.0)
            ),
            lcars::blue(),
            self.scale,
        );
        ui.add_space(4.0 * self.scale);
        // Per-string solar (RX-12K has 4 MPPTs).
        bar_label(ui, "SOLAR STRINGS", lcars::accent(), self.scale);
        if s.strings.is_empty() {
            ui.label("No per-string data — live snapshot only.");
        }
        for (label, pw, v) in &s.strings {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(label)
                        .font(FontId::new(
                            (12.0 * self.scale).max(9.0),
                            FontFamily::Name(lcars::FONT_ANTONIO.into()),
                        ))
                        .color(lcars::text()),
                );
                let frac = (*pw / 3000.0).clamp(0.0, 1.0) as f32;
                gauge_bar(
                    ui,
                    frac,
                    &format!("{} · {:.0} V", fmt_w(*pw), v),
                    lcars::accent(),
                    self.scale,
                );
            });
        }
        ui.add_space(4.0 * self.scale);
        // 24 h history, forecast and today rows sit behind a toggle:
        // the basic view (SOC + strings) must fit 1024x600 with no
        // scrolling, and the chart does not fit alongside it.
        let hist_label = if self.show_history {
            "HISTORY ▾"
        } else {
            "HISTORY ▸"
        };
        if lcars_button(
            ui,
            hist_label,
            lcars::bright_blue(),
            110.0 * self.scale,
            20.0 * self.scale,
        ) {
            self.show_history = !self.show_history;
        }
        if !self.show_history {
            return;
        }
        ui.add_space(4.0 * self.scale);
        // 24 h history chart.
        ui.horizontal(|ui| {
            if lcars_button(
                ui,
                "Refresh",
                lcars::bright_blue(),
                90.0 * self.scale,
                20.0 * self.scale,
            ) {
                self.history = None;
            }
            bar_label(ui, "LAST 24 H", lcars::bright_blue(), self.scale);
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
                readings_row(
                    ui,
                    "FORECAST — TOMORROW SOLAR",
                    &format!("≈ {:.1} kWh", pv),
                    self.scale,
                );
            }
        }
        if let Some(t) = &self.totals {
            if let Some(days) = t
                .get("days")
                .and_then(|d| d.as_array())
                .and_then(|d| d.last())
            {
                readings_row(
                    ui,
                    "TODAY — PV",
                    &format!(
                        "{:.1} kWh",
                        days.get("pv_kwh").and_then(|v| v.as_f64()).unwrap_or(0.0)
                    ),
                    self.scale,
                );
                readings_row(
                    ui,
                    "TODAY — LOAD",
                    &format!(
                        "{:.1} kWh",
                        days.get("load_kwh").and_then(|v| v.as_f64()).unwrap_or(0.0)
                    ),
                    self.scale,
                );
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
            egui::Vec2::new(ui.available_width(), 140.0 * self.scale),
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
        painter.rect_filled(rect, 0.0, lcars::dark());
        for (color, idx) in [
            (lcars::accent(), 1usize),
            (lcars::pale(), 2),
            (lcars::blue(), 3),
        ] {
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
            painter.add(egui::Shape::line(
                line,
                egui::Stroke::new(1.5 * self.scale, color),
            ));
        }
        ui.label(
            RichText::new("— solar    — load    — battery")
                .small()
                .color(lcars::text()),
        );
    }

    fn devices_view(&mut self, ui: &mut egui::Ui) {
        bar_label(ui, "DEVICES", lcars::bright_blue(), self.scale);
        let Some(snap) = self.snapshot.clone() else {
            ui.label("Waiting for telemetry…");
            return;
        };
        if let Some(invs) = snap.get("inverters").and_then(|v| v.as_array()) {
            for inv in invs {
                let name = inv.get("name").and_then(|v| v.as_str()).unwrap_or("?");
                let model = inv.get("model").and_then(|v| v.as_str()).unwrap_or("?");
                let mode = inv
                    .get("device_mode")
                    .and_then(|v| v.as_str())
                    .unwrap_or("—");
                let online = inv.get("online").and_then(|v| v.as_bool()).unwrap_or(false);
                let temp = inv.get("inverter_temp_c").and_then(|v| v.as_f64());
                let load = inv
                    .get("load_percentage")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                let faults = inv
                    .get("fault_codes")
                    .and_then(|v| v.as_array())
                    .map(|a| a.len())
                    .unwrap_or(0);
                egui::Frame::new()
                    .fill(lcars::dark())
                    .inner_margin(egui::Margin::same((10.0 * self.scale) as i8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(if online { "●" } else { "○" }).color(
                                if online {
                                    Color32::from_rgb(0x40, 0xD0, 0x80)
                                } else {
                                    lcars::orange_red()
                                },
                            ));
                            ui.label(
                                RichText::new(format!("{name} — {model}"))
                                    .font(FontId::new(
                                        (14.0 * self.scale).max(10.0),
                                        FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into()),
                                    ))
                                    .color(lcars::text()),
                            );
                        });
                        readings_row(ui, "MODE", mode, self.scale);
                        readings_row(ui, "LOAD", &format!("{load:.0}%"), self.scale);
                        if let Some(t) = temp {
                            readings_row(ui, "TEMPERATURE", &format!("{t:.1}°C"), self.scale);
                        }
                        if faults > 0 {
                            readings_row(ui, "FAULTS", &format!("{faults} fault(s)"), self.scale);
                        }
                    });
                ui.add_space(6.0 * self.scale);
            }
        }
        ui.add_space(4.0 * self.scale);
        // Extra detail, collapsed by default so the device list gets the
        // full vertical space. Functionality is unchanged.
        let s = self.sample.clone();
        egui::CollapsingHeader::new("INVERTER DETAIL")
            .default_open(false)
            .show(ui, |ui| {
                // Manual limits (RX-12K only), live readings, and the status-LED
                // states (manual §2.8) as text. The overview shows the inverter
                // as one node; this is the detail.
                if s.inv_name.contains("RX-12K") {
                    readings_row(ui, "AC OUTPUT", "11.4 kW", self.scale);
                    readings_row(ui, "PV MAX", "17.1 kWp", self.scale);
                    readings_row(ui, "MPPT", "4 × 16 A", self.scale);
                    readings_row(ui, "BATTERY", "228 A", self.scale);
                }
                readings_row(ui, "PV", &fmt_w(s.pv_w), self.scale);
                readings_row(ui, "LOAD", &format!("{:.0}%", s.load_pct), self.scale);
                readings_row(
                    ui,
                    "DC BUS",
                    &format!("{:.0} V", s.dc_bus_v.unwrap_or(0.0)),
                    self.scale,
                );
                readings_row(
                    ui,
                    "TEMP",
                    &s.inv_temp_c
                        .map(|t| format!("{t:.0} °C"))
                        .unwrap_or_else(|| "—".to_string()),
                    self.scale,
                );
                readings_row(
                    ui,
                    "MODE",
                    s.mode.split(" (").next().unwrap_or(s.mode.as_str()),
                    self.scale,
                );
                let led = |on: bool, fast: bool| {
                    if on {
                        if fast {
                            "BLINK"
                        } else {
                            "ON"
                        }
                    } else {
                        "OFF"
                    }
                };
                readings_row(ui, "LED — SYSTEM", led(s.live, false), self.scale);
                readings_row(
                    ui,
                    "LED — BATTERY",
                    if s.batt_w > 50.0 {
                        "CHARGING"
                    } else if s.batt_w < -50.0 {
                        "ON"
                    } else if s.packs.is_empty() {
                        "OFF"
                    } else {
                        "STANDBY"
                    },
                    self.scale,
                );
                readings_row(
                    ui,
                    "LED — GEN",
                    led(s.generator_w > 50.0, false),
                    self.scale,
                );
                readings_row(
                    ui,
                    "LED — PV",
                    if s.fault {
                        "BLINK"
                    } else {
                        led(s.pv_w > 50.0, false)
                    },
                    self.scale,
                );
                readings_row(
                    ui,
                    "LED — BACKUP",
                    if s.load_pct > 100.0 {
                        "BLINK"
                    } else {
                        led(s.load_w > 50.0, false)
                    },
                    self.scale,
                );
            });
        ui.add_space(4.0 * self.scale);
        egui::CollapsingHeader::new("SOLAR STRINGS — MPPT DETAIL")
            .default_open(false)
            .show(ui, |ui| {
                // Per-string MPPT detail (RX-12K has 4 MPPTs): power + voltage
                // per string. The overview shows solar as one node.
                if s.strings.is_empty() {
                    ui.label("No per-string data — live snapshot only.");
                }
                for (label, pw, v) in &s.strings {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(label)
                                .font(FontId::new(
                                    (12.0 * self.scale).max(9.0),
                                    FontFamily::Name(lcars::FONT_ANTONIO.into()),
                                ))
                                .color(lcars::text()),
                        );
                        let frac = (*pw / 3000.0).clamp(0.0, 1.0) as f32;
                        gauge_bar(
                            ui,
                            frac,
                            &format!("{} · {:.0} V", fmt_w(*pw), v),
                            lcars::accent(),
                            self.scale,
                        );
                    });
                }
            });
        ui.add_space(4.0 * self.scale);
        egui::CollapsingHeader::new("BATTERY PACKS")
            .default_open(false)
            .show(ui, |ui| {
                if let Some(packs) = snap
                    .get("battery_bank")
                    .and_then(|b| b.get("packs"))
                    .and_then(|p| p.as_array())
                {
                    for (i, p) in packs.iter().enumerate() {
                        readings_row(
                            ui,
                            &format!("PACK {}", i + 1),
                            &format!(
                                "SOC {:.0}% · SOH {:.0}% · {:.1} V · {:.1} A · {:.0} Ah",
                                p.get("soc_pct").and_then(|v| v.as_f64()).unwrap_or(0.0),
                                p.get("soh_pct").and_then(|v| v.as_f64()).unwrap_or(0.0),
                                p.get("voltage_v").and_then(|v| v.as_f64()).unwrap_or(0.0),
                                p.get("current_a").and_then(|v| v.as_f64()).unwrap_or(0.0),
                                p.get("remaining_ah")
                                    .and_then(|v| v.as_f64())
                                    .unwrap_or(0.0),
                            ),
                            self.scale,
                        );
                    }
                } else {
                    ui.label("No per-pack data.");
                }
            });
        ui.add_space(4.0 * self.scale);
        if let Ok(sys) = self.api.sys_status() {
            readings_row(
                ui,
                "SYSTEM",
                sys.get("hostname").and_then(|v| v.as_str()).unwrap_or("?"),
                self.scale,
            );
        }
        if let Ok(profiles) = self.api.profiles() {
            if let Some(arr) = profiles.as_array() {
                readings_row(
                    ui,
                    "INVERTER PROFILES",
                    &format!("{} shipped", arr.len()),
                    self.scale,
                );
            }
        }
    }
    fn controls_view(&mut self, ui: &mut egui::Ui) {
        bar_label(ui, "CONTROLS", lcars::accent(), self.scale);
        let ro = self.read_only.unwrap_or(true);
        if ro {
            ui.label(
                RichText::new("Read-only mode is ON — writes are blocked by the daemon. Turn it off in Settings → Write Safety (admin).")
                    .color(lcars::orange_red()),
            );
        }
        self.need_auth_note(ui);
        if lcars_button(
            ui,
            "Reload control state",
            lcars::bright_blue(),
            170.0 * self.scale,
            26.0 * self.scale,
        ) {
            self.load_control_state();
        }
        if !self.ctl_msg.is_empty() {
            ui.label(RichText::new(&self.ctl_msg).color(lcars::text()));
        }
        let enabled = self.authed && !ro;
        ui.add_space(8.0 * self.scale);
        bar_label(ui, "GENERATOR (AGS)", lcars::orange_red(), self.scale);
        ui.horizontal(|ui| {
            for cmd in ["start", "stop", "exercise", "auto"] {
                let armed = self.ags_armed.as_deref() == Some(cmd);
                let label = if armed { format!("Confirm {cmd}?") } else { cmd.to_string() };
                if lcars_button_enabled(ui, &label, lcars::accent(), 110.0 * self.scale, 30.0 * self.scale, enabled) {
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
            lcars_text_edit(ui, &mut self.ags_fuel, 60.0 * self.scale, self.scale);
            if lcars_button_enabled(
                ui,
                "Log fuel",
                lcars::accent(),
                90.0 * self.scale,
                26.0 * self.scale,
                enabled,
            ) {
                let fuel = self.ags_fuel.trim().parse::<f64>().ok();
                match self.api.ags_command("log_fuel", fuel) {
                    Ok(v) => {
                        self.ctl_msg = v
                            .get("message")
                            .and_then(|m| m.as_str())
                            .unwrap_or("OK")
                            .to_string()
                    }
                    Err(e) => self.ctl_msg = format!("Log fuel failed: {e}"),
                }
            }
        });
        ui.add_space(8.0 * self.scale);
        bar_label(ui, "LOAD SHEDDING", lcars::bright_blue(), self.scale);
        if let Some(st) = self.offgrid_status.clone() {
            let loads = st.get("loads").cloned().unwrap_or(Value::Null);
            for kind in ["shed", "dump"] {
                if let Some(arr) = loads.get(kind).and_then(|v| v.as_array()) {
                    for l in arr {
                        let id = l.get("id").and_then(|v| v.as_str()).unwrap_or("?");
                        let name = l.get("name").and_then(|v| v.as_str()).unwrap_or(id);
                        let state = l.get("state").and_then(|v| v.as_str()).unwrap_or("?");
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("{name} ({kind}): {state}"))
                                    .font(FontId::new(
                                        (12.0 * self.scale).max(9.0),
                                        FontFamily::Name(lcars::FONT_ANTONIO.into()),
                                    ))
                                    .color(lcars::text()),
                            );
                            for mode in ["auto", "shed", "restore", "force_on", "force_off"] {
                                if lcars_button_enabled(
                                    ui,
                                    mode,
                                    lcars::bright_blue(),
                                    80.0 * self.scale,
                                    26.0 * self.scale,
                                    enabled,
                                ) {
                                    match self.api.load_override(kind, id, mode) {
                                        Ok(v) => {
                                            self.ctl_msg = v
                                                .get("message")
                                                .and_then(|m| m.as_str())
                                                .unwrap_or("OK")
                                                .to_string()
                                        }
                                        Err(e) => {
                                            self.ctl_msg = format!("Load override failed: {e}")
                                        }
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
        bar_label(ui, "EV CHARGER", lcars::bright_blue(), self.scale);
        if let Ok(ev) = self.api.ev_status() {
            readings_row(
                ui,
                "MODE",
                &format!(
                    "{} · {} A",
                    ev.get("mode").and_then(|v| v.as_str()).unwrap_or("?"),
                    ev.get("amps").and_then(|v| v.as_f64()).unwrap_or(0.0)
                ),
                self.scale,
            );
        }
        ui.horizontal(|ui| {
            ui.label("Amps:");
            lcars_text_edit(ui, &mut self.ev_amps, 50.0 * self.scale, self.scale);
            for mode in ["auto_solar", "charge", "pause"] {
                if lcars_button_enabled(
                    ui,
                    mode,
                    lcars::bright_blue(),
                    90.0 * self.scale,
                    26.0 * self.scale,
                    enabled,
                ) {
                    let amps = self.ev_amps.trim().parse::<f64>().ok();
                    match self.api.ev_control(mode, amps) {
                        Ok(v) => {
                            self.ctl_msg = v
                                .get("message")
                                .and_then(|m| m.as_str())
                                .unwrap_or("OK")
                                .to_string()
                        }
                        Err(e) => self.ctl_msg = format!("EV control failed: {e}"),
                    }
                }
            }
        });
        ui.add_space(8.0 * self.scale);
        bar_label(
            ui,
            "WRITE A DEVICE SETTING",
            lcars::bright_blue(),
            self.scale,
        );
        ui.label("Writes are capped by the daemon (daily cap, cooldown) and audited. Dry-run first is recommended.");
        ui.horizontal(|ui| {
            ui.label("Device:");
            lcars_text_edit(ui, &mut self.ws_device, 120.0 * self.scale, self.scale);
            ui.label("Key:");
            lcars_text_edit(ui, &mut self.ws_key, 140.0 * self.scale, self.scale);
            ui.label("Value:");
            lcars_text_edit(ui, &mut self.ws_value, 80.0 * self.scale, self.scale);
            ui.checkbox(&mut self.ws_dry_run, "Dry run");
            if lcars_button_enabled(
                ui,
                "Write",
                lcars::accent(),
                80.0 * self.scale,
                26.0 * self.scale,
                enabled,
            ) {
                if let Ok(v) = self.ws_value.trim().parse::<f64>() {
                    match self.api.write_setting(
                        &self.ws_device.clone(),
                        &self.ws_key.clone(),
                        v,
                        self.ws_dry_run,
                    ) {
                        Ok(r) => {
                            self.ctl_msg = format!(
                                "Write result: {}",
                                r.get("status").and_then(|s| s.as_str()).unwrap_or("?")
                            )
                        }
                        Err(e) => self.ctl_msg = format!("Write failed: {e}"),
                    }
                } else {
                    self.ctl_msg = "Value must be a number.".to_string();
                }
            }
        });
    }

    /// Persistent voice bar (offline-only voice rework): the top
    /// strip on every screen — mic push-to-talk, the last exchange,
    /// typed questions, and the Pi wake-word listener state. The bar
    /// never blocks: turns run on worker threads, status polls run on
    /// a worker thread, and the mic records on a worker thread.
    /// Wake-word split, stated plainly: this app does not listen for
    /// "hey Jarvis" — the always-on listener is the Pi-side
    /// `opensolarpi-voice listen` process; the bar only reports
    /// whether it is running (GET /api/v1/voice/status).
    fn voice_bar(&mut self, ui: &mut egui::Ui) {
        let s = self.scale;
        // Poll the Pi listener state (throttled, worker thread).
        if self.voice.poll_due() {
            self.voice.polling = true;
            let tx = self.tx.clone();
            let api = self.api.clone();
            std::thread::spawn(move || {
                let listening = api
                    .get("/api/v1/voice/status")
                    .ok()
                    .and_then(|v| v.get("listening").and_then(|b| b.as_bool()));
                let _ = tx.send(Msg::VoiceStatus(listening));
            });
        }
        let (status_text, status_color) = match self.voice.listener {
            chat::ListenerState::Listening => ("HEY JARVIS: ON", lcars::accent()),
            chat::ListenerState::Off => ("LISTENER OFF", lcars::orange_red()),
            chat::ListenerState::Unavailable => ("VOICE UNAVAILABLE", lcars::orange_red()),
            chat::ListenerState::Unknown => ("VOICE…", lcars::bright_blue()),
        };
        let mut send = false;
        let mut enter = false;
        ui.horizontal(|ui| {
            // Mic button: TALK starts `arecord` on a worker thread,
            // STOP ends it and runs the turn.
            let mic_label = if self.voice.recording { "STOP" } else { "TALK" };
            let mic_color = if self.voice.recording {
                lcars::orange_red()
            } else {
                lcars::bright_blue()
            };
            if lcars_button(ui, mic_label, mic_color, 64.0 * s, 26.0 * s) {
                self.voice_mic_toggle();
            }
            ui.label(RichText::new(status_text).strong().color(status_color));
            let edit = ui.add(
                egui::TextEdit::singleline(&mut self.voice.input)
                    .hint_text("Ask Jarvis…")
                    .desired_width(180.0 * s),
            );
            if lcars_button(ui, "Send", lcars::bright_blue(), 64.0 * s, 26.0 * s) {
                send = true;
            }
            // Enter submits when the input has focus.
            enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            // Last exchange, last in the row so truncate() measures
            // exactly the space left.
            let last = self.voice.last_line.clone();
            ui.add(egui::Label::new(RichText::new(last).color(lcars::text())).truncate());
            if self.voice.busy {
                ui.label("Thinking…");
                // Keep repainting while the worker thread runs so the
                // answer appears the moment it lands.
                ui.ctx().request_repaint();
            }
        });
        if (send || enter) && !self.voice.busy && !self.voice.recording {
            let question = std::mem::take(&mut self.voice.input);
            if !question.trim().is_empty() {
                self.voice.busy = true;
                self.voice.notice.clear();
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let (transcript, reply, error) =
                        match chat::run_voice_text(chat::VOICE_BINARY, &question) {
                            Ok(reply) => (question.clone(), reply, None),
                            Err(e) => (question.clone(), String::new(), Some(e)),
                        };
                    let _ = tx.send(Msg::Voice {
                        transcript,
                        reply,
                        error,
                    });
                });
            }
        }
        if !self.voice.notice.is_empty() {
            ui.label(RichText::new(&self.voice.notice).color(lcars::orange_red()));
        }
    }

    /// Mic button: start `arecord` on a worker thread, or stop it
    /// (which runs the turn). A missing `arecord` is a plain notice,
    /// not a crash — typing still works.
    fn voice_mic_toggle(&mut self) {
        if self.voice.recording {
            self.voice.recording = false;
            if let Some(stop_tx) = self.voice_stop_tx.take() {
                let _ = stop_tx.send(());
            }
            return;
        }
        if self.voice.busy {
            return;
        }
        if !chat::arecord_available() {
            self.voice.notice = "No microphone capture on this device (`arecord` not found) — type the question instead."
                .to_string();
            return;
        }
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
        self.voice_stop_tx = Some(stop_tx);
        self.voice.recording = true;
        self.voice.busy = true;
        self.voice.notice.clear();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let dir = chat::temp_turn_dir();
            let in_wav = dir.join("in.wav");
            let out_wav = dir.join("out.wav");
            let run = (|| {
                let mut child = chat::spawn_arecord(&in_wav)?;
                // Wait for the stop tap, then stop the recorder.
                // `arecord` finalizes the WAV header on exit.
                let _ = stop_rx.recv();
                let _ = child.kill();
                let _ = child.wait();
                chat::run_voice_wav(chat::VOICE_BINARY, &in_wav, &out_wav)
            })();
            match run {
                Ok((transcript, reply, audio)) => {
                    if audio {
                        chat::play_wav_file(&out_wav);
                    }
                    let _ = tx.send(Msg::Voice {
                        transcript,
                        reply,
                        error: None,
                    });
                }
                Err(e) => {
                    let _ = tx.send(Msg::Voice {
                        transcript: String::new(),
                        reply: String::new(),
                        error: Some(e),
                    });
                }
            }
            let _ = std::fs::remove_dir_all(&dir);
        });
    }

    fn alerts_view(&mut self, ui: &mut egui::Ui) {
        bar_label(ui, "ALERTS", lcars::orange_red(), self.scale);
        ui.horizontal(|ui| {
            if lcars_button(
                ui,
                "Refresh",
                lcars::bright_blue(),
                90.0 * self.scale,
                26.0 * self.scale,
            ) {
                self.load_alerts();
            }
            if !self.alerts_msg.is_empty() {
                ui.label(RichText::new(&self.alerts_msg).color(lcars::orange_red()));
            }
        });
        ui.label("Acknowledge is local-only here — the server never marks alerts resolved (no ack endpoint).");
        if let Some(a) = self.alerts.clone() {
            let events = a.as_array().cloned().unwrap_or_default();
            if events.is_empty() {
                ui.label("No alert events.");
            }
            for ev in events.iter().take(50) {
                let id = ev
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let sev = ev
                    .get("severity")
                    .and_then(|v| v.as_str())
                    .unwrap_or("info");
                let msg = ev.get("message").and_then(|v| v.as_str()).unwrap_or("?");
                let ts = ev.get("timestamp").and_then(|v| v.as_str()).unwrap_or("");
                let acked = self.acked.contains(&id);
                ui.horizontal(|ui| {
                    let color = match sev {
                        "critical" | "error" => lcars::orange_red(),
                        "warning" => lcars::accent(),
                        _ => lcars::bright_blue(),
                    };
                    // Severity as a small coloured pill, not a bare tag.
                    let (tag_rect, _) = ui.allocate_exact_size(
                        egui::Vec2::new(76.0 * self.scale, 20.0 * self.scale),
                        egui::Sense::hover(),
                    );
                    let p = ui.painter().clone();
                    p.rect_filled(tag_rect, tag_rect.height() / 2.0, color);
                    p.text(
                        tag_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        sev.to_uppercase(),
                        FontId::new(
                            (10.0 * self.scale).max(8.0),
                            FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into()),
                        ),
                        lcars::TEXT_ON_LIGHT,
                    );
                    ui.label(
                        RichText::new(msg)
                            .font(FontId::new(
                                (12.0 * self.scale).max(9.0),
                                FontFamily::Name(lcars::FONT_ANTONIO.into()),
                            ))
                            .color(lcars::text()),
                    );
                    ui.label(RichText::new(ts).small().color(lcars::text()));
                    if acked {
                        ui.label(
                            RichText::new("acked (local)")
                                .small()
                                .color(Color32::from_rgb(0x40, 0xD0, 0x80)),
                        );
                    } else if lcars_button(
                        ui,
                        "Ack",
                        lcars::bright_blue(),
                        50.0 * self.scale,
                        22.0 * self.scale,
                    ) {
                        self.acked.insert(id);
                    }
                });
            }
        } else {
            ui.label("Loading…");
        }
        ui.add_space(10.0 * self.scale);
        // Extra sections, collapsed by default so the events list gets
        // the full vertical space. Functionality is unchanged.
        egui::CollapsingHeader::new("TEST AN ALERT CHANNEL")
            .default_open(false)
            .show(ui, |ui| {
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
                    lcars_text_edit(ui, &mut self.test_endpoint, 260.0 * self.scale, self.scale);
                    if lcars_button(
                        ui,
                        "Send test",
                        lcars::bright_blue(),
                        90.0 * self.scale,
                        26.0 * self.scale,
                    ) {
                        let ch = serde_json::json!({
                            "id": "test", "name": "test", "kind": self.test_kind,
                            "endpoint": self.test_endpoint, "enabled": true
                        });
                        match self.api.test_alert_channel(&ch) {
                            Ok(v) => {
                                self.test_msg = format!(
                                    "Test: {}",
                                    v.get("ok")
                                        .and_then(|o| o.as_bool())
                                        .map(|b| if b { "ok" } else { "failed" })
                                        .unwrap_or("?")
                                )
                            }
                            Err(e) => self.test_msg = format!("Test failed: {e}"),
                        }
                    }
                    if !self.test_msg.is_empty() {
                        ui.label(&self.test_msg);
                    }
                });
            });
        ui.add_space(10.0 * self.scale);
        egui::CollapsingHeader::new("LOCAL ALERT (NO INTERNET NEEDED)")
            .default_open(false)
            .show(ui, |ui| {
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
                    lcars_text_edit(ui, &mut self.dispatch_text, 220.0 * self.scale, self.scale);
                    if lcars_button(
                        ui,
                        "Dispatch",
                        lcars::accent(),
                        90.0 * self.scale,
                        26.0 * self.scale,
                    ) {
                        match self.api.dispatch_local_alert(
                            &self.dispatch_channel.clone(),
                            &self.dispatch_severity.clone(),
                            &self.dispatch_text.clone(),
                        ) {
                            Ok(_) => self.dispatch_result = "Dispatched.".to_string(),
                            Err(e) => self.dispatch_result = format!("Dispatch failed: {e}"),
                        }
                    }
                    if lcars_button(
                        ui,
                        "Silence beacon",
                        lcars::orange_red(),
                        120.0 * self.scale,
                        26.0 * self.scale,
                    ) {
                        match self.api.silence_beacon() {
                            Ok(_) => self.dispatch_result = "Beacon silenced.".to_string(),
                            Err(e) => self.dispatch_result = format!("Silence failed: {e}"),
                        }
                    }
                    if !self.dispatch_result.is_empty() {
                        ui.label(&self.dispatch_result);
                    }
                });
            });
    }
}

impl App {
    fn settings_view(&mut self, ui: &mut egui::Ui) {
        bar_label(ui, "SETTINGS", lcars::bright_blue(), self.scale);
        // Reload + sign-in note share one row so the toggles below get
        // the vertical room.
        ui.horizontal(|ui| {
            if lcars_button(
                ui,
                "Reload from daemon",
                lcars::bright_blue(),
                170.0 * self.scale,
                20.0 * self.scale,
            ) {
                self.refresh_settings();
            }
            self.need_auth_note(ui);
        });
        if !self.settings_msg.is_empty() {
            ui.label(RichText::new(&self.settings_msg).color(lcars::text()));
        }
        ui.horizontal(|ui| {
            // Section list, two columns of seven: 20 px buttons fit
            // the content area (~254 px at s=1) with no scrolling.
            ui.horizontal(|ui| {
                for col in 0..2 {
                    ui.vertical(|ui| {
                        for (i, title) in settings::SECTION_TITLES
                            .iter()
                            .enumerate()
                            .skip(col * 7)
                            .take(7)
                        {
                            let active = self.settings_section == i;
                            let color = if active {
                                lcars::accent()
                            } else {
                                lcars::desaturate(lcars::bright_blue(), 0.7)
                            };
                            if lcars_button(ui, title, color, 170.0 * self.scale, 20.0 * self.scale)
                            {
                                self.settings_section = i;
                                self.show_all_fields = false;
                            }
                            ui.add_space(2.0 * self.scale);
                        }
                    });
                    if col == 0 {
                        ui.add_space(8.0 * self.scale);
                    }
                }
            });
            ui.separator();
            ui.vertical(|ui| {
                let section = self.settings_section;
                bar_label(
                    ui,
                    settings::SECTION_TITLES[section].to_uppercase().as_str(),
                    lcars::accent(),
                    self.scale,
                );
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
        // Basic fields only by default (first three); the rest sit
        // behind a toggle so the section fits 1024x600 with no
        // scrolling — section 0 has 15 fields.
        let total = fields.len();
        let shown = if total <= 3 || self.show_all_fields {
            total
        } else {
            3
        };
        for def in fields.iter().take(shown) {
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
                        let resp = lcars_text_edit(ui, &mut text, 280.0 * self.scale, self.scale);
                        if resp.changed() {
                            self.drafts.insert(key.clone(), text);
                        }
                        if !def.hint.is_empty() {
                            ui.label(RichText::new(def.hint).small().color(lcars::text()));
                        }
                    }
                }
            });
        }
        if total > 3 {
            ui.add_space(6.0 * self.scale);
            let label = if self.show_all_fields {
                "Show fewer fields ▴".to_string()
            } else {
                format!("Show all {} fields ▾", total)
            };
            if lcars_button(
                ui,
                &label,
                lcars::bright_blue(),
                220.0 * self.scale,
                20.0 * self.scale,
            ) {
                self.show_all_fields = !self.show_all_fields;
            }
        }
        ui.add_space(6.0 * self.scale);
        if lcars_button(
            ui,
            &format!("Save {}", settings::SECTION_TITLES[section]),
            lcars::accent(),
            220.0 * self.scale,
            22.0 * self.scale,
        ) {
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
                        d.get("transport_type")
                            .and_then(|v| v.as_str())
                            .unwrap_or("?"),
                        d.get("host").and_then(|v| v.as_str()).unwrap_or("")
                    ));
                }
            }
        }
        ui.add_space(8.0 * self.scale);
        bar_label(ui, "ADD DEVICE", lcars::bright_blue(), self.scale);
        ui.horizontal(|ui| {
            ui.label("ID:");
            lcars_text_edit(ui, &mut self.dev_name, 110.0 * self.scale, self.scale);
            ui.label("Transport:");
            egui::ComboBox::from_id_salt("dev_transport")
                .selected_text(&self.dev_transport)
                .show_ui(ui, |ui| {
                    for t in ["modbus_tcp", "modbus_rtu"] {
                        ui.selectable_value(&mut self.dev_transport, t.to_string(), t);
                    }
                });
            ui.label("Host:");
            lcars_text_edit(ui, &mut self.dev_host, 120.0 * self.scale, self.scale);
            ui.label("Port:");
            lcars_text_edit(ui, &mut self.dev_port, 50.0 * self.scale, self.scale);
            ui.label("Unit:");
            lcars_text_edit(ui, &mut self.dev_unit, 40.0 * self.scale, self.scale);
        });
        if lcars_button(
            ui,
            "Add device",
            lcars::accent(),
            120.0 * self.scale,
            30.0 * self.scale,
        ) {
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
                ui.label(format!(
                    "{} shipped profiles (all register_map_verified: false until a live scan).",
                    arr.len()
                ));
            }
        }
        if let Some(cp) = self.custom_profiles.clone() {
            if let Some(arr) = cp.get("profiles").and_then(|v| v.as_array()) {
                for pr in arr {
                    let id = pr.get("id").and_then(|v| v.as_str()).unwrap_or("?");
                    ui.horizontal(|ui| {
                        ui.label(format!("Custom: {id}"));
                        if lcars_button(
                            ui,
                            "Delete",
                            lcars::orange_red(),
                            70.0 * self.scale,
                            24.0 * self.scale,
                        ) {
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
        ui.add(
            egui::TextEdit::multiline(&mut self.profile_yaml)
                .desired_width(560.0 * self.scale)
                .desired_rows(8)
                .font(FontId::new(
                    (13.0 * self.scale).max(9.0),
                    FontFamily::Name(lcars::FONT_ANTONIO.into()),
                ))
                .text_color(lcars::text()),
        );
        ui.horizontal(|ui| {
            if lcars_button(
                ui,
                "Validate YAML",
                lcars::bright_blue(),
                120.0 * self.scale,
                26.0 * self.scale,
            ) {
                match self.api.validate_profile_yaml(&self.profile_yaml.clone()) {
                    Ok(v) => {
                        self.profile_msg = format!(
                            "Validate: {}",
                            v.get("message").and_then(|m| m.as_str()).unwrap_or("ok")
                        )
                    }
                    Err(e) => self.profile_msg = format!("Validate failed: {e}"),
                }
            }
            if lcars_button(
                ui,
                "Save custom profile",
                lcars::accent(),
                160.0 * self.scale,
                26.0 * self.scale,
            ) {
                match self
                    .api
                    .save_custom_profile_yaml(&self.profile_yaml.clone())
                {
                    Ok(v) => {
                        self.profile_msg = format!(
                            "Saved: {}",
                            v.get("message").and_then(|m| m.as_str()).unwrap_or("ok")
                        );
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
        ui.label("LCARS theme for this device (saved on this device only). Shapes and elbows stay the same in every theme — only the palette changes.");
        // Two rows of three: six 180 px buttons do not fit one row of
        // the ~600 px settings column.
        for row in lcars::Theme::all().chunks(3) {
            ui.horizontal(|ui| {
                for t in row.iter().copied() {
                    let active = self.theme == t;
                    let color = if active {
                        lcars::accent()
                    } else {
                        lcars::desaturate(lcars::bright_blue(), 0.7)
                    };
                    if lcars_button(ui, t.label(), color, 180.0 * self.scale, 28.0 * self.scale) {
                        self.theme = t;
                        lcars::set_theme(t);
                        api::save_theme(t.id());
                        self.apply_theme(ui.ctx());
                    }
                }
            });
            ui.add_space(6.0 * self.scale);
        }
        ui.add_space(10.0 * self.scale);
        bar_label(
            ui,
            "HOME SCREEN (GUI MODE)",
            lcars::bright_blue(),
            self.scale,
        );
        ui.label("LCARS is the default on first boot. The mockup is the reworked light power-flow schematic — five nodes, SoC the biggest number, generator Start/Stop on the home screen — desktop 1024x600 only. Saved on this device only.");
        ui.horizontal(|ui| {
            for (mode, label) in [
                (GuiMode::Lcars, "LCARS (default)"),
                (GuiMode::Mockup, "Mockup"),
            ] {
                let active = self.gui_mode == mode;
                let color = if active {
                    lcars::accent()
                } else {
                    lcars::desaturate(lcars::bright_blue(), 0.7)
                };
                if lcars_button(ui, label, color, 180.0 * self.scale, 28.0 * self.scale) {
                    self.gui_mode = mode;
                    api::save_gui_mode(mode);
                }
            }
        });
        ui.add_space(10.0 * self.scale);
        bar_label(ui, "INTERFACE SOUNDS", lcars::bright_blue(), self.scale);
        ui.horizontal(|ui| {
            ui.label(if self.sounds_enabled {
                "Sounds: on"
            } else {
                "Sounds: off (default)"
            });
            let label = if self.sounds_enabled {
                "Turn sounds off"
            } else {
                "Turn sounds on"
            };
            if lcars_button(
                ui,
                label,
                lcars::accent(),
                150.0 * self.scale,
                28.0 * self.scale,
            ) {
                self.sounds_enabled = !self.sounds_enabled;
                sound::set_enabled(self.sounds_enabled);
                api::save_sounds_enabled(self.sounds_enabled);
                if self.sounds_enabled {
                    sound::play(lcars::SoundEvent::ViewSwitch);
                }
            }
        });
        ui.label("Synthesised Star Trek-style chirps for taps, view switches and alerts. Off by default.");
    }

    fn settings_security(&mut self, ui: &mut egui::Ui) {
        ui.label("Edge admin sign-in and two-factor sign-in. Read-only data stays public — only writes and settings need a sign-in.");
        ui.horizontal(|ui| {
            ui.label(if self.authed {
                "Signed in as Edge Admin."
            } else {
                "Not signed in."
            });
            if self.authed
                && lcars_button(
                    ui,
                    "Sign out",
                    lcars::bright_blue(),
                    90.0 * self.scale,
                    26.0 * self.scale,
                )
            {
                let _ = self.api.logout();
                api::clear_token();
                self.api.token = None;
                self.authed = false;
            }
        });
        ui.add_space(8.0 * self.scale);
        bar_label(ui, "TWO-FACTOR (TOTP)", lcars::bright_blue(), self.scale);
        if !self.authed {
            ui.label("Sign in first (top bar).");
            return;
        }
        if self.totp_uri.is_none() {
            if lcars_button(
                ui,
                "Set up TOTP (get secret + QR)",
                lcars::accent(),
                230.0 * self.scale,
                28.0 * self.scale,
            ) {
                match self.api.setup_totp() {
                    Ok(v) => {
                        self.totp_secret = v
                            .get("secret")
                            .and_then(|s| s.as_str())
                            .map(|s| s.to_string());
                        self.totp_uri = v
                            .get("otpauth_uri")
                            .and_then(|s| s.as_str())
                            .map(|s| s.to_string());
                        self.totp_msg =
                            "Scan the QR with your authenticator app, then enter a code to enable."
                                .to_string();
                    }
                    Err(e) => self.totp_msg = format!("TOTP setup failed: {e}"),
                }
            }
        }
        if let Some(uri) = self.totp_uri.clone() {
            if self.totp_tex.is_none() || self.totp_tex_uri != uri {
                if let Some(img) = auth::qr_image(&uri, 0) {
                    self.totp_tex = Some(ui.ctx().load_texture(
                        "totp-qr",
                        img,
                        egui::TextureOptions::NEAREST,
                    ));
                    self.totp_tex_uri = uri.clone();
                }
            }
            if let Some(tex) = &self.totp_tex {
                ui.image((
                    tex.id(),
                    egui::Vec2::new(180.0 * self.scale, 180.0 * self.scale),
                ));
            }
            if let Some(secret) = &self.totp_secret {
                ui.label(format!("Secret (type it in if you cannot scan): {secret}"));
            }
            ui.horizontal(|ui| {
                ui.label("Code:");
                lcars_text_edit(ui, &mut self.totp_code, 100.0 * self.scale, self.scale);
                if lcars_button(
                    ui,
                    "Enable TOTP",
                    lcars::accent(),
                    120.0 * self.scale,
                    28.0 * self.scale,
                ) {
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
            if lcars_button(ui, "Disable TOTP (needs password)", lcars::orange_red(), 230.0 * self.scale, 28.0 * self.scale) {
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
    // Windows: wgpu's default backend set (DX12 + GL) hangs during adapter
    // enumeration on some machines — Kiel's work PC: process alive, no
    // window, no error, and both WGPU_BACKEND=opengl and =dx12 start fine.
    // Restrict to DX12 unless the user set WGPU_BACKEND explicitly.
    #[cfg(target_os = "windows")]
    if std::env::var_os("WGPU_BACKEND").is_none() {
        std::env::set_var("WGPU_BACKEND", "dx12");
    }
    let mut base =
        std::env::var("OPENSOLAR_URL").unwrap_or_else(|_| "http://127.0.0.1:8080".to_string());
    let mut initial_view = View::WarpCore;
    let mut initial_subpage: Option<String> = None;
    let mut force_first_run = false;
    let mut demo_first_run = false;
    let mut size = (1024.0f32, 600.0f32);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--url" => {
                if let Some(u) = args.next() {
                    base = u;
                }
            }
            // Screenshot/QA shortcut: show the first-run screen with
            // live daemon data (polls the real endpoints).
            "--view" => {
                if let Some(v) = args.next() {
                    initial_view = match v.to_lowercase().as_str() {
                        "energy" => View::Energy,
                        "devices" => View::Devices,
                        "controls" => View::Controls,
                        "alerts" => View::Alerts,
                        "settings" => View::Settings,
                        "firstrun" => {
                            force_first_run = true;
                            View::WarpCore
                        }
                        _ => View::WarpCore,
                    };
                }
            }
            // Screenshot/QA shortcut: first-run screen with fabricated
            // payload + fake Tailscale URL, no daemon needed. Demo
            // only — the screen is labelled DEMO.
            "--demo-firstrun" => {
                demo_first_run = true;
            }
            // Screenshot/QA shortcut: window size, e.g. --size 1920x1080.
            "--size" => {
                if let Some(v) = args.next() {
                    if let Some((w, h)) = v.split_once('x') {
                        if let (Ok(w), Ok(h)) = (w.parse::<f32>(), h.parse::<f32>()) {
                            size = (w, h);
                        }
                    }
                }
            }
            // Screenshot/QA shortcut: open straight on a settings
            // subpage (full stem, or the short section name — e.g.
            // `--subpage devices` opens opensolarpi-settings-devices).
            "--subpage" => {
                if let Some(v) = args.next() {
                    let stem = if v.starts_with("opensolarpi-settings-") {
                        v
                    } else {
                        format!("opensolarpi-settings-{v}")
                    };
                    initial_view = View::Settings;
                    initial_subpage = Some(stem);
                }
            }
            _ => {}
        }
    }
    let base = base.trim_end_matches('/').to_string();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([size.0, size.1])
            .with_title("OpenSolarPi"),
        ..Default::default()
    };
    eframe::run_native(
        "OpenSolarPi (egui)",
        options,
        Box::new(move |cc| {
            let mut app = App::new(cc, base, force_first_run, demo_first_run);
            app.prev_view = initial_view;
            if let Some(stem) = initial_subpage {
                app.settings_subpage = Some(stem);
            }
            // Route the initial view through on_navigate so its lazy
            // loads fire (alerts on Alerts, settings on Settings) —
            // a bare assignment skipped them, leaving the alert log
            // showing HISTORY UNAVAILABLE on a cold start.
            app.on_navigate(initial_view);
            Ok(Box::new(app))
        }),
    )
}
