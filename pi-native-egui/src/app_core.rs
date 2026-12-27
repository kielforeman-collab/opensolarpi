//! Split out of `main.rs` — moved verbatim.

use super::sample::fetch_sample;
use super::sample::Sample;
use super::setup_fonts;
use super::App;
use super::FetchKind;
use super::FetchResult;
use super::Msg;
use super::View;
use crate::api::Api;
use crate::api::GuiMode;
use crate::lcars::AlertMode;
use egui::Color32;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::mpsc::Receiver;
use std::sync::mpsc::Sender;
use std::time::Duration;
use std::time::Instant;

impl App {
    pub(crate) fn new(
        cc: &eframe::CreationContext<'_>,
        base: String,
        force_first_run: bool,
        demo_first_run: bool,
    ) -> Self {
        let token = crate::api::load_token();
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
        let show_first_run = demo_first_run || force_first_run || !crate::api::load_setup_done();
        let first_run = crate::first_run::FirstRun::new(show_first_run, demo_first_run);
        if show_first_run && !demo_first_run {
            let api4 = api.clone();
            let tx4 = tx.clone();
            std::thread::spawn(move || crate::first_run::poll_loop(api4, tx4));
        }
        // a daemon binary sits next to this executable, start it in
        // demo mode. Never spawns a second daemon when one is already
        // running (e.g. the laptop's warp-core daemon on 8080).
        let daemon = crate::daemon::manage(base.clone(), api.clone(), tx.clone());
        let theme = crate::lcars::Theme::from_id(
            &crate::api::load_theme().unwrap_or_else(|| "picard".to_string()),
        );
        crate::lcars::set_theme(theme);
        let sounds_enabled = crate::api::load_sounds_enabled().unwrap_or(false);
        crate::sound::set_enabled(sounds_enabled);
        // Layout screens: embedded JSONs, with a `layouts/` folder
        // next to the binary overriding them. A bad file is reported
        // here and its screen falls back to the hand-coded view.
        let layouts = crate::layout_render::load_all_screens();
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
            voice: crate::chat::VoiceBarState::new(),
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
            gui_mode: crate::api::load_gui_mode().unwrap_or(GuiMode::Lcars),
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
            fetch_pending: Default::default(),
            sys_status: None,
            devices_fetch_at: None,
            ev_status: None,
            ev_fetch_at: None,
            profiles_fetch_at: None,
        };
        setup_fonts(&cc.egui_ctx);
        app.apply_theme(&cc.egui_ctx);
        // Kick off a first history/totals fetch lazily on the Energy view.
        app
    }

    pub(crate) fn apply_theme(&mut self, ctx: &egui::Context) {
        // LCARS is the flagship look: black background, the active
        // theme's body text and dark panel tone (the warp view is
        // always LCARS-themed via its palette; this sets the sub-view
        // egui widgets to match).
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = crate::lcars::BLACK;
        visuals.window_fill = Color32::from_rgb(0x12, 0x12, 0x12);
        visuals.extreme_bg_color = crate::lcars::BLACK;
        visuals.override_text_color = Some(crate::lcars::text());
        visuals.widgets.noninteractive.bg_fill = crate::lcars::dark();
        visuals.widgets.noninteractive.weak_bg_fill = crate::lcars::dark();
        visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, crate::lcars::text());
        ctx.set_visuals(visuals);
    }

    /// Reload settings docs in the background (Phase 1.4). The
    /// render thread never blocks on HTTP for a load again; results
    /// land via `Msg::Fetched` → `apply_fetch`.
    pub(crate) fn refresh_settings(&mut self) {
        self.spawn_fetch(FetchKind::SettingsReload);
    }

    pub(crate) fn spawn_fetch(&mut self, kind: FetchKind) {
        if !self.fetch_pending.insert(kind) {
            return; // already in flight — never respawn per frame
        }
        let api = self.api.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = match kind {
                FetchKind::SettingsReload | FetchKind::SettingsQuiet => FetchResult::Settings(
                    api.config().ok(),
                    api.offgrid_config().ok(),
                    api.get("/api/v1/plugins/config").ok(),
                ),
                FetchKind::Alerts => FetchResult::Alerts(api.alert_events()),
                FetchKind::ControlState => {
                    FetchResult::Control(api.config().ok(), api.offgrid_status().ok())
                }
                FetchKind::HistoryBundle => FetchResult::History(
                    api.history(24, 300).ok(),
                    api.totals().ok(),
                    api.forecast().ok(),
                ),
                FetchKind::SysProfiles => {
                    FetchResult::SysProfiles(api.sys_status().ok(), api.profiles().ok())
                }
                FetchKind::EvStatus => FetchResult::Ev(api.ev_status().ok()),
                FetchKind::OffgridStatus => FetchResult::Offgrid(api.offgrid_status().ok()),
                FetchKind::ProfilesBundle => {
                    FetchResult::Profiles(api.profiles().ok(), api.custom_profiles().ok())
                }
            };
            let _ = tx.send(Msg::Fetched(kind, result));
        });
    }

    pub(crate) fn apply_fetch(&mut self, kind: FetchKind, result: FetchResult) {
        self.fetch_pending.remove(&kind);
        match (kind, result) {
            (FetchKind::SettingsReload, FetchResult::Settings(cfg, og, plugins)) => {
                self.config = cfg;
                self.offgrid_cfg = og;
                self.plugins_cfg = plugins;
                self.settings_loaded = true;
                self.drafts.clear();
                self.settings_msg = if self.config.is_none() {
                    "Could not load settings — sign in as Edge Admin first.".to_string()
                } else {
                    String::new()
                };
            }
            (FetchKind::SettingsQuiet, FetchResult::Settings(cfg, og, plugins)) => {
                // Background layout-config refresh: never wipe drafts
                // typed while the fetch was in flight.
                if self.drafts.is_empty() {
                    self.config = cfg;
                    self.offgrid_cfg = og;
                    self.plugins_cfg = plugins;
                    self.settings_loaded = true;
                }
            }
            (FetchKind::Alerts, FetchResult::Alerts(Ok(v))) => {
                self.alerts = Some(v);
                self.alerts_msg.clear();
            }
            (FetchKind::Alerts, FetchResult::Alerts(Err(e))) => {
                self.alerts_msg = format!("Could not load alerts: {e}");
            }
            (FetchKind::ControlState, FetchResult::Control(cfg, og)) => {
                if let Some(cfg) = cfg {
                    self.read_only = cfg
                        .get("control")
                        .and_then(|c| c.get("read_only_mode"))
                        .and_then(|v| v.as_bool());
                }
                self.offgrid_status = og;
            }
            (FetchKind::HistoryBundle, FetchResult::History(h, totals, forecast)) => {
                if h.is_some() {
                    self.history = h;
                }
                self.totals = totals;
                self.forecast = forecast;
            }
            (FetchKind::SysProfiles, FetchResult::SysProfiles(sys, profiles)) => {
                if sys.is_some() {
                    self.sys_status = sys;
                }
                if profiles.is_some() {
                    self.profiles = profiles;
                }
            }
            (FetchKind::EvStatus, FetchResult::Ev(ev)) => {
                if ev.is_some() {
                    self.ev_status = ev;
                }
            }
            (FetchKind::OffgridStatus, FetchResult::Offgrid(og)) => {
                if og.is_some() {
                    self.offgrid_status = og;
                }
            }
            (FetchKind::ProfilesBundle, FetchResult::Profiles(profiles, custom)) => {
                if profiles.is_some() {
                    self.profiles = profiles;
                }
                self.custom_profiles = custom;
            }
            _ => {}
        }
    }

    pub(crate) fn set_layout_notice(&mut self, msg: impl Into<String>) {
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
    pub(crate) fn layout_read_only(&self) -> bool {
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
    pub(crate) fn flush_layout_pending(&mut self) {
        if self.layout_pending.is_empty() {
            self.set_layout_notice("Nothing to save.");
            return;
        }
        if !self.authed {
            self.set_layout_notice("Sign in as Edge Admin first — writes need a sign-in.");
            return;
        }
        let (app, offgrid, plugins) = crate::layout_controls::apply_pending(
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
    pub(crate) fn apply_layout_controls(
        &mut self,
        controls: Vec<crate::layout_controls::ControlAction>,
    ) {
        use crate::layout_controls::ControlAction;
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

    pub(crate) fn settings_source(&mut self, section: usize) -> Option<Value> {
        match section {
            3 | 4 | 5 | 7 => self.offgrid_cfg.clone(),
            6 => self.config.clone(), // channels live in config; local alerts in offgrid
            9 => self.plugins_cfg.clone(),
            _ => self.config.clone(),
        }
    }

    pub(crate) fn save_settings_section(&mut self, section: usize) {
        let Some(mut src) = self.settings_source(section) else {
            self.settings_msg = "Nothing loaded to save — sign in first.".to_string();
            return;
        };
        for def in crate::settings::section_fields(section) {
            let key = format!("{section}:{}", def.path);
            if let Some(text) = self.drafts.get(&key) {
                let val = crate::settings::parse_value(&def, text);
                crate::settings::json_set(&mut src, def.path, val);
            }
        }
        let res = match section {
            3 | 4 | 5 | 7 => self.api.save_offgrid_config(&src),
            9 => self.api.save_plugins(&src),
            _ => self.api.save_config(&src),
        };
        match res {
            Ok(_) => {
                self.settings_msg = format!("{} saved.", crate::settings::SECTION_TITLES[section]);
                self.refresh_settings();
            }
            Err(e) => self.settings_msg = format!("Save failed: {e}"),
        }
    }

    pub(crate) fn field_value(&self, section: usize, path: &str, kind: &str) -> String {
        let key = format!("{section}:{path}");
        if let Some(d) = self.drafts.get(&key) {
            return d.clone();
        }
        let src = match section {
            3 | 4 | 5 | 7 => self.offgrid_cfg.as_ref(),
            9 => self.plugins_cfg.as_ref(),
            _ => self.config.as_ref(),
        };
        let v = src.and_then(|s| crate::settings::json_get(s, path));
        crate::settings::fmt_value(v, kind)
    }
}
