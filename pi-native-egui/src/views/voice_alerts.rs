//! Split from `views.rs` (Phase 2.2) — moved verbatim.

#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
use crate::lcars_widgets::bar_label;
use crate::lcars_widgets::lcars_button;
use crate::lcars_widgets::lcars_text_edit;
use crate::App;
use crate::Msg;
use egui::Color32;
use egui::FontFamily;
use egui::FontId;
use egui::RichText;
use serde_json::Value;
use std::time::Duration;

impl App {
    /// Persistent voice bar (offline-only voice rework): the top
    /// strip on every screen — mic push-to-talk, the last exchange,
    /// typed questions, and the Pi wake-word listener state. The bar
    /// never blocks: turns run on worker threads, status polls run on
    /// a worker thread, and the mic records on a worker thread.
    /// Wake-word split, stated plainly: this app does not listen for
    /// "hey Jarvis" — the always-on listener is the Pi-side
    /// `opensolarpi-voice` listen process; the bar only reports
    /// whether it is running (GET /api/v1/voice/status).
    pub(crate) fn voice_bar(&mut self, ui: &mut egui::Ui) {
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
            crate::chat::ListenerState::Listening => ("HEY JARVIS: ON", crate::lcars::accent()),
            crate::chat::ListenerState::Off => ("LISTENER OFF", crate::lcars::orange_red()),
            crate::chat::ListenerState::Unavailable => {
                ("VOICE UNAVAILABLE", crate::lcars::orange_red())
            }
            crate::chat::ListenerState::Unknown => ("VOICE…", crate::lcars::bright_blue()),
        };
        let mut send = false;
        let mut enter = false;
        ui.horizontal(|ui| {
            // Mic button: TALK starts `arecord` on a worker thread,
            // STOP ends it and runs the turn.
            let mic_label = if self.voice.recording { "STOP" } else { "TALK" };
            let mic_color = if self.voice.recording {
                crate::lcars::orange_red()
            } else {
                crate::lcars::bright_blue()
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
            if lcars_button(ui, "Send", crate::lcars::bright_blue(), 64.0 * s, 26.0 * s) {
                send = true;
            }
            // Enter submits when the input has focus.
            enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            // Last exchange, last in the row so truncate() measures
            // exactly the space left.
            let last = self.voice.last_line.clone();
            ui.add(egui::Label::new(RichText::new(last).color(crate::lcars::text())).truncate());
            if self.voice.busy {
                ui.label("Thinking…");
                // 10 Hz while the worker runs (was an unconditional
                // request_repaint pinning a core at 60+ fps through
                // arecord + Whisper, exactly when CPU is scarcest).
                ui.ctx().request_repaint_after(Duration::from_millis(100));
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
                        match crate::chat::run_voice_text(&crate::chat::voice_binary(), &question) {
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
            ui.label(RichText::new(&self.voice.notice).color(crate::lcars::orange_red()));
        }
    }

    /// Mic button: start `arecord` on a worker thread, or stop it
    /// (which runs the turn). A missing `arecord` is a plain notice,
    /// not a crash — typing still works.
    pub(crate) fn voice_mic_toggle(&mut self) {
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
        if !crate::chat::arecord_available() {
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
            let dir = crate::chat::temp_turn_dir();
            let in_wav = dir.join("in.wav");
            let out_wav = dir.join("out.wav");
            let run = (|| {
                let mut child = crate::chat::spawn_arecord(&in_wav)?;
                // Wait for the stop tap, then stop the recorder.
                // `arecord` finalizes the WAV header on exit.
                let _ = stop_rx.recv();
                let _ = child.kill();
                let _ = child.wait();
                crate::chat::run_voice_wav(&crate::chat::voice_binary(), &in_wav, &out_wav)
            })();
            match run {
                Ok((transcript, reply, audio)) => {
                    let _ = tx.send(Msg::Voice {
                        transcript,
                        reply,
                        error: None,
                    });
                    if audio {
                        // Reaps aplay and removes the temp dir only
                        // after playback finishes reading the WAV.
                        crate::chat::play_wav_file_and_cleanup(&out_wav, &dir);
                        return;
                    }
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

    pub(crate) fn alerts_view(&mut self, ui: &mut egui::Ui) {
        bar_label(ui, "ALERTS", crate::lcars::orange_red(), self.scale);
        ui.horizontal(|ui| {
            if lcars_button(
                ui,
                "Refresh",
                crate::lcars::bright_blue(),
                90.0 * self.scale,
                26.0 * self.scale,
            ) {
                self.load_alerts();
            }
            if !self.alerts_msg.is_empty() {
                ui.label(RichText::new(&self.alerts_msg).color(crate::lcars::orange_red()));
            }
        });
        ui.label("Acknowledge is local-only here — the server never marks alerts resolved (no ack endpoint).");
        if let Some(a) = &self.alerts {
            let events: &[Value] = a.as_array().map(|v| v.as_slice()).unwrap_or(&[]);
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
                        "critical" | "error" => crate::lcars::orange_red(),
                        "warning" => crate::lcars::accent(),
                        _ => crate::lcars::bright_blue(),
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
                            FontFamily::Name(crate::lcars::FONT_ANTONIO_BOLD.into()),
                        ),
                        crate::lcars::TEXT_ON_LIGHT,
                    );
                    ui.label(
                        RichText::new(msg)
                            .font(FontId::new(
                                (12.0 * self.scale).max(9.0),
                                FontFamily::Name(crate::lcars::FONT_ANTONIO.into()),
                            ))
                            .color(crate::lcars::text()),
                    );
                    ui.label(RichText::new(ts).small().color(crate::lcars::text()));
                    if acked {
                        ui.label(
                            RichText::new("acked (local)")
                                .small()
                                .color(Color32::from_rgb(0x40, 0xD0, 0x80)),
                        );
                    } else if lcars_button(
                        ui,
                        "Ack",
                        crate::lcars::bright_blue(),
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
                        crate::lcars::bright_blue(),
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
                        crate::lcars::accent(),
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
                        crate::lcars::orange_red(),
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
