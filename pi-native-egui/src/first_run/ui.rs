//! Split from `first_run.rs` (Phase 2.2) — moved verbatim;
//! visibility widened to pub(crate) where siblings need it.

#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
use crate::api::{self, Api};
use crate::auth;
use crate::lcars;
use egui::{Color32, FontFamily, FontId, RichText, TextureHandle};
use std::time::{Duration, Instant};

/// The first-run screen's live state. Owned by `App`; the poll thread
/// sends `Msg::FirstRun` snapshots into it.
pub struct FirstRun {
    /// Show the screen (true until the site is claimed).
    pub active: bool,
    /// Demo data for screenshots/QA (`--demo-firstrun`): fabricated
    /// payload + fake Tailscale URL, no daemon needed. Never set on a
    /// real Pi boot.
    pub demo: bool,
    pub setup: SetupPoll,
    pub ts: TsState,
    pub ts_url: Option<String>,
    /// Last poll error, shown in the waiting state.
    pub note: String,
    /// Cached QR textures, rebuilt only when the payload changes.
    pub(crate) onboard_tex: Option<TextureHandle>,
    pub(crate) onboard_payload: String,
    pub(crate) ts_tex: Option<TextureHandle>,
    pub(crate) ts_payload: String,
    /// When the last poll arrived (the screen repaints on a timer
    /// while active, so a stale daemon shows as waiting, not frozen).
    pub last_poll: Option<Instant>,
}

impl FirstRun {
    pub fn new(active: bool, demo: bool) -> Self {
        let mut fr = FirstRun {
            active,
            demo,
            setup: SetupPoll::default(),
            ts: TsState::Unknown,
            ts_url: None,
            note: String::new(),
            onboard_tex: None,
            onboard_payload: String::new(),
            ts_tex: None,
            ts_payload: String::new(),
            last_poll: None,
        };
        if demo {
            fr.setup = SetupPoll {
                reachable: true,
                claimed: false,
                phone_connected: false,
                payload: Some(build_onboarding_payload(
                    "opensolar.local",
                    "192.168.1.42",
                    "osp-home",
                    "ed25519:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
                    "OSP-AB12-CD34",
                    now_unix() + FALLBACK_PAYLOAD_TTL_SECS,
                    8080,
                )),
                claim_code: Some("OSP-AB12-CD34".to_string()),
                claim_expires_at_unix: Some(now_unix() + FALLBACK_PAYLOAD_TTL_SECS),
                error: None,
            };
            fr.ts = TsState::Waiting;
            fr.ts_url = Some("https://login.tailscale.com/a/DEMO-LOGIN-CODE".to_string());
        }
        fr
    }

    pub fn phase(&self) -> OnboardPhase {
        self.setup.phase()
    }

    /// The poll thread's snapshot lands here (called from `App::ui`
    /// when a `Msg::FirstRun` arrives).
    pub fn apply_poll(&mut self, mut setup: SetupPoll, ts: TsPoll) {
        // QR stability (Dec 14 phone test): the pattern changed every
        // poll because `exp=` is recomputed per render (fallback path:
        // now+TTL each poll; daemon path can tick by a second). Keep
        // the on-screen payload while only `exp=` moved — it changes
        // for real only when the claim code rotates (10 min).
        // Also rewrite a legacy `osp://onboard` URI from an older
        // daemon to the plain web link a phone camera can open.
        if let Some(p) = setup.payload.take() {
            let p = normalize_onboarding_uri(&p);
            setup.payload = Some(match &self.setup.payload {
                Some(old) if same_payload_except_exp(old, &p) => old.clone(),
                _ => p,
            });
        }
        self.setup = setup;
        self.ts = ts.state;
        self.ts_url = ts.login_url;
        self.last_poll = Some(Instant::now());
        if self.setup.claimed {
            self.active = false;
        }
    }

    /// (Re)build the onboarding QR texture when the payload changed.
    pub(crate) fn onboard_texture(&mut self, ctx: &egui::Context) -> Option<TextureHandle> {
        let payload = self.setup.payload.clone()?;
        if self.onboard_tex.is_none() || self.onboard_payload != payload {
            let logo = auth::load_emblem();
            let img = logo
                .as_ref()
                .and_then(|l| auth::qr_image_with_logo(&payload, l))
                .or_else(|| auth::qr_image_with_level(&payload, qrcode::EcLevel::H));
            self.onboard_tex = img.map(|i| {
                ctx.load_texture("first-run-onboard-qr", i, egui::TextureOptions::NEAREST)
            });
            self.onboard_payload = payload;
        }
        self.onboard_tex.clone()
    }

    /// (Re)build the Tailscale login QR texture when the URL changed.
    pub(crate) fn ts_texture(&mut self, ctx: &egui::Context) -> Option<TextureHandle> {
        let url = self.ts_url.clone()?;
        if self.ts_tex.is_none() || self.ts_payload != url {
            let logo = auth::load_emblem();
            let img = logo
                .as_ref()
                .and_then(|l| auth::qr_image_with_logo(&url, l))
                .or_else(|| auth::qr_image_with_level(&url, qrcode::EcLevel::H));
            self.ts_tex = img.map(|i| {
                ctx.load_texture("first-run-tailscale-qr", i, egui::TextureOptions::NEAREST)
            });
            self.ts_payload = url;
        }
        self.ts_tex.clone()
    }
}

/// The poll loop run by the background thread in `App::new`: every 2 s
/// it polls setup state, starts the Tailscale interactive login once
/// while unclaimed, and polls its status. Sends snapshots on `tx` and
/// returns (thread exits) once the site is claimed.
pub fn poll_loop(api: Api, tx: std::sync::mpsc::Sender<crate::Msg>) {
    let mut ts_started = false;
    loop {
        let setup = poll_setup(&api);
        let mut ts = poll_tailscale(&api);
        if !setup.claimed && !ts_started && ts.state != TsState::Unavailable {
            // Start the interactive login once; the process behind it
            // must stay alive until approval, so this is a single
            // start, never a per-poll restart.
            match api.tailscale_login_start() {
                Ok(v) => {
                    ts_started = true;
                    let state = v
                        .get("phase")
                        .or_else(|| v.get("state"))
                        .and_then(|s| s.as_str())
                        .unwrap_or("waiting_login");
                    ts = TsPoll {
                        state: ts_state_from_str(state, &v),
                        login_url: v
                            .get("login_url")
                            .and_then(|s| s.as_str())
                            .map(|s| s.to_string())
                            .or(ts.login_url),
                    };
                }
                Err(e) => {
                    if is_not_found(&e) {
                        ts = TsPoll {
                            state: TsState::Unavailable,
                            login_url: None,
                        };
                    }
                    // Any other error: leave Unknown; the next poll
                    // retries the start.
                }
            }
        }
        let claimed = setup.claimed;
        if tx.send(crate::Msg::FirstRun(setup, ts)).is_err() {
            return;
        }
        if claimed {
            return;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

pub(crate) fn heading(ui: &mut egui::Ui, text: &str, color: Color32, s: f32) {
    ui.label(
        RichText::new(text)
            .font(FontId::new(
                (20.0 * s).max(12.0),
                FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into()),
            ))
            .color(color),
    );
}

pub(crate) fn body(ui: &mut egui::Ui, text: &str, s: f32) {
    ui.label(
        RichText::new(text)
            .font(FontId::new(
                (15.0 * s).max(10.0),
                FontFamily::Name(lcars::FONT_ANTONIO.into()),
            ))
            .color(lcars::text()),
    );
}

impl crate::App {
    /// The first-run screen: two QR columns under an LCARS title bar.
    /// This is a dedicated screen, not a layout JSON — it must render
    /// before any layout screen loads, and even when the daemon is
    /// unreachable.
    pub fn first_run_view(&mut self, ui: &mut egui::Ui) {
        let s = self.scale;
        let demo = self.first_run.demo;
        // Keep polling the screen state while it is up.
        ui.ctx().request_repaint_after(Duration::from_millis(500));
        let avail = ui.available_rect_before_wrap();
        let p = ui.painter().clone();
        p.rect_filled(avail, 0.0, lcars::BLACK);

        // ---- Title bar ----
        let phase = self.first_run.phase();
        let (phase_text, _phase_color) = match phase {
            OnboardPhase::Waiting => ("WAITING FOR PHONE", lcars::accent()),
            OnboardPhase::PhoneConnected => ("PHONE CONNECTED", lcars::bright_blue()),
            OnboardPhase::Done => ("SETUP COMPLETE", lcars::GREEN),
        };
        let bar_h = 44.0 * s;
        let bar = egui::Rect::from_min_size(avail.min, egui::Vec2::new(avail.width(), bar_h));
        p.rect_filled(bar, 0.0, lcars::accent());
        p.text(
            egui::Pos2::new(bar.min.x + 14.0 * s, bar.center().y),
            egui::Align2::LEFT_CENTER,
            "OPENSOLARPI  •  FIRST RUN SETUP",
            FontId::new(
                (22.0 * s).max(13.0),
                FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into()),
            ),
            lcars::TEXT_ON_LIGHT,
        );
        p.text(
            egui::Pos2::new(bar.max.x - 14.0 * s, bar.center().y),
            egui::Align2::RIGHT_CENTER,
            if demo {
                format!("DEMO  •  {phase_text}")
            } else {
                phase_text.to_string()
            },
            FontId::new(
                (16.0 * s).max(10.0),
                FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into()),
            ),
            lcars::TEXT_ON_LIGHT,
        );

        // ---- Two QR columns ----
        let content = egui::Rect::from_min_max(
            egui::Pos2::new(avail.min.x, bar.max.y + 10.0 * s),
            egui::Pos2::new(avail.max.x, avail.max.y - 30.0 * s),
        );
        let col_w = content.width() / 2.0;
        let qr_side = (col_w.min(content.height() - 150.0 * s)).clamp(160.0, 520.0);

        // Left: onboarding QR.
        let mut left = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(egui::Rect::from_min_max(
                    content.min,
                    egui::Pos2::new(content.min.x + col_w, content.max.y),
                ))
                .layout(egui::Layout::top_down(egui::Align::Center)),
        );
        left.add_space(4.0 * s);
        heading(&mut left, "1 · PAIR YOUR PHONE", lcars::accent(), s);
        body(&mut left, "Point your phone at this code", s);
        left.add_space(8.0 * s);
        if let Some(tex) = self.first_run.onboard_texture(ui.ctx()) {
            left.image((tex.id(), egui::Vec2::splat(qr_side)));
        } else {
            // No payload yet (daemon unreachable or no claim code):
            // a waiting box, never a blank hole.
            let (rect, _) =
                left.allocate_exact_size(egui::Vec2::splat(qr_side), egui::Sense::hover());
            p.rect_filled(rect, 0.0, lcars::dark());
            p.rect_stroke(
                rect,
                0.0,
                egui::Stroke::new(1.0, lcars::accent()),
                egui::StrokeKind::Middle,
            );
            p.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "WAITING FOR THE PI…",
                FontId::new(
                    (16.0 * s).max(10.0),
                    FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into()),
                ),
                lcars::text(),
            );
        }
        left.add_space(8.0 * s);
        match self.first_run.setup.claim_code.clone() {
            Some(code) => {
                left.label(
                    RichText::new(&code)
                        .font(FontId::new(
                            (34.0 * s).max(18.0),
                            FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into()),
                        ))
                        .color(lcars::text_number()),
                );
                body(
                    &mut left,
                    "No camera? Type this code in the app instead.",
                    s,
                );
                if let Some(exp) = self.first_run.setup.claim_expires_at_unix {
                    let secs = exp.saturating_sub(now_unix());
                    body(
                        &mut left,
                        &format!(
                            "Code refreshes in {}m (rotates every 10 minutes).",
                            secs.div_ceil(60)
                        ),
                        s,
                    );
                }
            }
            None => {
                body(&mut left, "Waiting for the Pi to issue a claim code…", s);
            }
        }

        // Right: Tailscale login QR.
        let mut right = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(egui::Rect::from_min_max(
                    egui::Pos2::new(content.min.x + col_w, content.min.y),
                    content.max,
                ))
                .layout(egui::Layout::top_down(egui::Align::Center)),
        );
        right.add_space(4.0 * s);
        heading(
            &mut right,
            "2 · REMOTE ACCESS — TAILSCALE",
            lcars::bright_blue(),
            s,
        );
        let ts_state = self.first_run.ts.clone();
        match &ts_state {
            TsState::Waiting | TsState::Unknown => {
                body(
                    &mut right,
                    "Scan to sign in with Google — the Pi joins your tailnet.",
                    s,
                );
                right.add_space(8.0 * s);
                if let Some(tex) = self.first_run.ts_texture(ui.ctx()) {
                    right.image((tex.id(), egui::Vec2::splat(qr_side)));
                } else {
                    let (rect, _) =
                        right.allocate_exact_size(egui::Vec2::splat(qr_side), egui::Sense::hover());
                    p.rect_filled(rect, 0.0, lcars::dark());
                    p.rect_stroke(
                        rect,
                        0.0,
                        egui::Stroke::new(1.0, lcars::bright_blue()),
                        egui::StrokeKind::Middle,
                    );
                    p.text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        if self.first_run.setup.reachable {
                            "WAITING FOR LOGIN LINK…"
                        } else {
                            "WAITING FOR THE PI…"
                        },
                        FontId::new(
                            (16.0 * s).max(10.0),
                            FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into()),
                        ),
                        lcars::text(),
                    );
                }
                right.add_space(8.0 * s);
                body(
                    &mut right,
                    "One Google tap creates a free Tailscale account in your name. Optional — setup works locally without it.",
                    s,
                );
            }
            TsState::WaitingApproval => {
                right.add_space(8.0 * s);
                body(&mut right, "Signed in — waiting for approval.", s);
                body(
                    &mut right,
                    "Approve this Pi in the Tailscale admin console (Machines).",
                    s,
                );
            }
            TsState::Connected {
                tailnet_ip,
                magic_dns,
                tailnet,
            } => {
                right.add_space(8.0 * s);
                body(&mut right, "This Pi joined your tailnet.", s);
                if !tailnet.is_empty() {
                    right.label(
                        RichText::new(format!("Tailnet: {tailnet}"))
                            .font(FontId::new(
                                (18.0 * s).max(11.0),
                                FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into()),
                            ))
                            .color(lcars::text_number()),
                    );
                }
                if !tailnet_ip.is_empty() {
                    body(&mut right, &format!("Tailnet IP: {tailnet_ip}"), s);
                }
                if !magic_dns.is_empty() {
                    body(&mut right, &format!("Address: {magic_dns}"), s);
                }
                body(
                    &mut right,
                    "On your phone, install Tailscale, sign in with the same Google account, and connect.",
                    s,
                );
            }
            TsState::Expired | TsState::Failed { .. } => {
                right.add_space(8.0 * s);
                match &ts_state {
                    TsState::Failed { detail } => {
                        body(&mut right, "The Tailscale login failed.", s);
                        body(&mut right, detail, s);
                    }
                    _ => {
                        body(
                            &mut right,
                            "This login link expired before anyone scanned it.",
                            s,
                        );
                    }
                }
                right.add_space(8.0 * s);
                if crate::lcars_widgets::lcars_button(
                    &mut right,
                    "REGENERATE LOGIN QR",
                    lcars::bright_blue(),
                    240.0 * s,
                    30.0 * s,
                ) {
                    match self.api.tailscale_login_start() {
                        Ok(v) => {
                            self.first_run.ts_url = v
                                .get("login_url")
                                .and_then(|u| u.as_str())
                                .map(|u| u.to_string());
                            self.first_run.ts = TsState::Waiting;
                        }
                        Err(e) => {
                            self.first_run.note = format!("Regenerate failed: {e}");
                        }
                    }
                }
            }
            TsState::NoInternet => {
                right.add_space(8.0 * s);
                body(&mut right, "No internet connection.", s);
                body(
                    &mut right,
                    "Check the Pi's network, then this screen retries on its own.",
                    s,
                );
            }
            TsState::Unavailable => {
                right.add_space(8.0 * s);
                body(
                    &mut right,
                    "Tailscale login is not available on this build yet.",
                    s,
                );
                body(
                    &mut right,
                    "Pair the phone first — remote access can be set up from Settings later.",
                    s,
                );
            }
        }
        if !self.first_run.note.is_empty() {
            right.label(RichText::new(&self.first_run.note.clone()).color(lcars::orange_red()));
        }

        // ---- Bottom strip ----
        let foot = egui::Pos2::new(avail.min.x + 14.0 * s, avail.max.y - 22.0 * s);
        let foot_text = if !self.first_run.setup.reachable {
            "Waiting for the daemon — this screen appears once the Pi answers. Setup completes on your phone; this screen disappears once the Pi is claimed."
        } else {
            "Setup completes on your phone — this screen disappears once the Pi is claimed, and never appears again."
        };
        p.text(
            foot,
            egui::Align2::LEFT_BOTTOM,
            foot_text,
            FontId::new(
                (13.0 * s).max(9.0),
                FontFamily::Name(lcars::FONT_ANTONIO.into()),
            ),
            lcars::text(),
        );
    }
}
