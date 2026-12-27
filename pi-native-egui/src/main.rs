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

use sample::{clock, clock_hms, Sample};
mod app_core;
mod lcars_widgets;
mod sample;
mod settings_view;
mod views;

use api::{Api, GuiMode};
use daemon::{DaemonHandle, DaemonState};
use egui::{Color32, FontFamily};
use lcars::{AlertMode, Palette};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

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
    /// Background fetch result (Phase 1.4): every render-frame HTTP
    /// call moved to a worker thread; the frame only spawns + reads.
    Fetched(FetchKind, FetchResult),
}

/// Which background fetch a `Msg::Fetched` answers. Also the
/// in-flight dedup key: a kind already pending is never respawned.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum FetchKind {
    SettingsReload,
    SettingsQuiet,
    Alerts,
    ControlState,
    HistoryBundle,
    SysProfiles,
    EvStatus,
    OffgridStatus,
    ProfilesBundle,
}

pub(crate) enum FetchResult {
    Settings(Option<Value>, Option<Value>, Option<Value>),
    Alerts(Result<Value, String>),
    Control(Option<Value>, Option<Value>),
    History(Option<Value>, Option<Value>, Option<Value>),
    SysProfiles(Option<Value>, Option<Value>),
    Ev(Option<Value>),
    Offgrid(Option<Value>),
    Profiles(Option<Value>, Option<Value>),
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
    /// Background fetches in flight (dedup + repaint-while-waiting).
    fetch_pending: std::collections::HashSet<FetchKind>,
    /// Devices view sys-status / profile count, fetched in background.
    sys_status: Option<Value>,
    devices_fetch_at: Option<Instant>,
    /// Controls view EV charger status, fetched in background.
    ev_status: Option<Value>,
    ev_fetch_at: Option<Instant>,
    profiles_fetch_at: Option<Instant>,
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
                Msg::Fetched(kind, result) => self.apply_fetch(kind, result),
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
        // Repaint policy (Phase 1.4): 10 Hz only when something on
        // screen actually animates — the warp/mockup flow, a layout
        // doc with power-flow/flow-line/alert widgets, an active
        // alert band — or while a background fetch / voice turn is
        // in flight. Static layout screens (Settings, Devices…)
        // repaint at 1 Hz for the clock + 3 s telemetry instead of
        // pinning the Pi display loop at 10 Hz forever. Input events
        // wake egui immediately either way.
        let layout_active = self.layout_doc_for_view().is_some();
        let layout_animated = self.layout_doc_for_view().is_some_and(|doc| {
            doc.visible_widgets().any(|w| {
                matches!(
                    w.widget_type,
                    crate::layout::WidgetType::PowerFlow
                        | crate::layout::WidgetType::FlowLine
                        | crate::layout::WidgetType::AlertSymbol
                )
            })
        });
        // A non-green alert mode alone does not animate a layout
        // screen (palette shift is static; an AlertSymbol widget
        // opts in via layout_animated above) — and grid-down is the
        // normal state off-grid, so keying 10 Hz off it would pin
        // the loop forever. Only the hand-coded shell's pulsing
        // alert pill needs it.
        let animated = self.view == View::WarpCore
            || layout_animated
            || (!layout_active && self.alert_mode != AlertMode::Green)
            || !self.fetch_pending.is_empty()
            || self.voice.busy;
        ui.ctx()
            .request_repaint_after(Duration::from_millis(if animated { 100 } else { 1000 }));
        if !(self.view == View::WarpCore || layout_active) {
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
            // background fetch on first entry and at most every 30 s.
            let due = self
                .mockup_fetch_at
                .map(|t| t.elapsed() > Duration::from_secs(30))
                .unwrap_or(true);
            if due {
                self.mockup_fetch_at = Some(Instant::now());
                self.spawn_fetch(FetchKind::OffgridStatus);
            }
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
                self.layout_cfg_loaded_at = Some(Instant::now());
                self.spawn_fetch(FetchKind::SettingsQuiet);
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
            // Demo inverter selection (Dec 13 2026): profile id for
            // the bundled demo daemon's primary simulated inverter
            // (e.g. sunon12_sumry_ges48120). Passed to the daemon spawn
            // via the environment; only seeds a fresh demo database.
            "--demo-inverter" => {
                if let Some(v) = args.next() {
                    std::env::set_var("OPENSOLAR_DEMO_INVERTER", v);
                }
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
