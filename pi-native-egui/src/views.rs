//! Split out of `main.rs` — moved verbatim.

use super::lcars_widgets::bar_label;
use super::lcars_widgets::gauge_bar;
use super::lcars_widgets::lcars_button;
use super::lcars_widgets::lcars_button_enabled;
use super::lcars_widgets::lcars_text_edit;
use super::lcars_widgets::readings_row;
use super::sample::fmt_w;
use super::App;
use super::FetchKind;
use super::Msg;
use super::View;
use egui::Color32;
use egui::FontFamily;
use egui::FontId;
use egui::RichText;
use serde_json::Value;
use std::time::Duration;
use std::time::Instant;

impl App {
    /// The layout document for the current view, if it loaded: the
    /// settings subpage when one is open, else the view's screen.
    pub(crate) fn layout_doc_for_view(&self) -> Option<&crate::layout::LayoutDoc> {
        if self.view == View::Settings {
            if let Some(stem) = &self.settings_subpage {
                return self
                    .layouts
                    .get(stem)
                    .or_else(|| self.layouts.get("opensolarpi-settings"));
            }
        }
        self.layouts
            .get(crate::layout_render::stem_for_view(self.view))
    }

    /// Append one live point per bound line-chart series in the active
    /// layout (Studio `line-chart`: rolling window seeded from the
    /// series' demo values, appended once per poll).
    pub(crate) fn update_chart_rolling(&mut self, snap: &Value) {
        // Collect the jobs first: the doc borrow must end before the
        // rolling map is mutated.
        let jobs: Vec<(String, crate::layout::Binding, Vec<f64>)> = match self.layout_doc_for_view()
        {
            Some(doc) => doc
                .visible_widgets()
                .filter(|w| w.widget_type == crate::layout::WidgetType::LineChart)
                .flat_map(|w| {
                    w.chart_series
                        .as_deref()
                        .unwrap_or(&[])
                        .iter()
                        .filter(|sr| {
                            sr.binding
                                .as_ref()
                                .map(|b| b.source == crate::layout::BindingSource::Opensolarpi)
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
            let Some(r) = crate::layout::resolve_binding(snap, &b) else {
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
    pub(crate) fn on_navigate(&mut self, v: View) {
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
    pub(crate) fn status_row(&mut self, ui: &mut egui::Ui, s: f32) {
        ui.horizontal(|ui| {
            let status = if self.sample.live {
                "● Live"
            } else {
                "○ Waiting"
            };
            ui.label(RichText::new(status).color(if self.sample.live {
                Color32::from_rgb(0x40, 0xD0, 0x80)
            } else {
                crate::lcars::orange_red()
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
                .color(crate::lcars::text()),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if lcars_button(ui, "Quit", crate::lcars::orange_red(), 64.0 * s, 20.0 * s) {
                    // Clean quit (Phase 1.4): kill children we started
                    // and close through eframe so on_exit/Drop run —
                    // process::exit orphaned the daemon/simulator.
                    self.daemon.kill();
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
                if self.authed {
                    if lcars_button(
                        ui,
                        "Sign out",
                        crate::lcars::bright_blue(),
                        90.0 * s,
                        20.0 * s,
                    ) {
                        let _ = self.api.logout();
                        crate::api::clear_token();
                        self.api.token = None;
                        self.authed = false;
                    }
                } else if lcars_button(
                    ui,
                    "Sign in",
                    crate::lcars::bright_blue(),
                    90.0 * s,
                    20.0 * s,
                ) {
                    self.show_login = !self.show_login;
                }
            });
        });
        ui.add_space(4.0 * s);
    }

    /// Edge Admin sign-in row (top of the content area).
    pub(crate) fn login_row(&mut self, ui: &mut egui::Ui, s: f32) {
        ui.horizontal(|ui| {
            ui.label("Edge Admin password:");
            let pw = ui.add(
                egui::TextEdit::singleline(&mut self.login_password)
                    .password(true)
                    .desired_width(160.0 * s)
                    .font(FontId::new(
                        (13.0 * s).max(9.0),
                        FontFamily::Name(crate::lcars::FONT_ANTONIO.into()),
                    ))
                    .text_color(crate::lcars::text()),
            );
            ui.label("TOTP (if enabled):");
            lcars_text_edit(ui, &mut self.login_totp, 90.0 * s, s);
            if lcars_button(ui, "Log in", crate::lcars::accent(), 80.0 * s, 26.0 * s)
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
                            crate::api::save_token(tok);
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
                ui.label(RichText::new(&self.login_msg).color(crate::lcars::orange_red()));
            }
        });
        ui.add_space(4.0 * s);
    }

    pub(crate) fn load_alerts(&mut self) {
        self.spawn_fetch(FetchKind::Alerts);
    }

    pub(crate) fn load_control_state(&mut self) {
        self.spawn_fetch(FetchKind::ControlState);
    }

    pub(crate) fn need_auth_note(&self, ui: &mut egui::Ui) -> bool {
        if !self.authed {
            ui.label(
                RichText::new(
                    "Not signed in as Edge Admin — reads work, writes and settings need a sign-in (top bar).",
                )
                .color(crate::lcars::orange_red()),
            );
            return true;
        }
        false
    }

    pub(crate) fn energy_view(&mut self, ui: &mut egui::Ui) {
        bar_label(ui, "ENERGY", crate::lcars::accent(), self.scale);
        // No duplicate of the shell's top four pills (PV / load / battery /
        // generator) here — the top line is the single source. This view
        // shows only its own content: SOC, strings, history, forecast.
        let s = &self.sample;
        // SOC bar.
        bar_label(
            ui,
            "BATTERY STATE OF CHARGE",
            crate::lcars::blue(),
            self.scale,
        );
        gauge_bar(
            ui,
            (s.soc / 100.0).clamp(0.0, 1.0) as f32,
            &format!(
                "{:.0}%  •  {:.1} / {:.1} kWh",
                s.soc,
                s.batt_remaining_kwh.unwrap_or(0.0),
                s.batt_full_kwh.unwrap_or(0.0)
            ),
            crate::lcars::blue(),
            self.scale,
        );
        ui.add_space(4.0 * self.scale);
        // Per-string solar (RX-12K has 4 MPPTs).
        bar_label(ui, "SOLAR STRINGS", crate::lcars::accent(), self.scale);
        if s.strings.is_empty() {
            ui.label("No per-string data — live snapshot only.");
        }
        for (label, pw, v) in &s.strings {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(label)
                        .font(FontId::new(
                            (12.0 * self.scale).max(9.0),
                            FontFamily::Name(crate::lcars::FONT_ANTONIO.into()),
                        ))
                        .color(crate::lcars::text()),
                );
                let frac = (*pw / 3000.0).clamp(0.0, 1.0) as f32;
                gauge_bar(
                    ui,
                    frac,
                    &format!("{} · {:.0} V", fmt_w(*pw), v),
                    crate::lcars::accent(),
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
            crate::lcars::bright_blue(),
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
                crate::lcars::bright_blue(),
                90.0 * self.scale,
                20.0 * self.scale,
            ) {
                self.history = None;
                self.history_at = None;
            }
            bar_label(ui, "LAST 24 H", crate::lcars::bright_blue(), self.scale);
        });
        if self.history.is_none()
            && self
                .history_at
                .map(|t| t.elapsed() > Duration::from_secs(10))
                .unwrap_or(true)
        {
            self.history_at = Some(Instant::now());
            self.spawn_fetch(FetchKind::HistoryBundle);
        }
        if let Some(h) = &self.history {
            Self::history_chart(ui, h, self.scale);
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

    pub(crate) fn history_chart(ui: &mut egui::Ui, h: &Value, scale: f32) {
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
            egui::Vec2::new(ui.available_width(), 140.0 * scale),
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
        painter.rect_filled(rect, 0.0, crate::lcars::dark());
        for (color, idx) in [
            (crate::lcars::accent(), 1usize),
            (crate::lcars::pale(), 2),
            (crate::lcars::blue(), 3),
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
                egui::Stroke::new(1.5 * scale, color),
            ));
        }
        ui.label(
            RichText::new("— solar    — load    — battery")
                .small()
                .color(crate::lcars::text()),
        );
    }

    pub(crate) fn devices_view(&mut self, ui: &mut egui::Ui) {
        bar_label(ui, "DEVICES", crate::lcars::bright_blue(), self.scale);
        // Borrow, don't deep-clone the whole snapshot Value per frame.
        let Some(snap) = self.snapshot.as_ref() else {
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
                    .fill(crate::lcars::dark())
                    .inner_margin(egui::Margin::same((10.0 * self.scale) as i8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(if online { "●" } else { "○" }).color(
                                if online {
                                    Color32::from_rgb(0x40, 0xD0, 0x80)
                                } else {
                                    crate::lcars::orange_red()
                                },
                            ));
                            ui.label(
                                RichText::new(format!("{name} — {model}"))
                                    .font(FontId::new(
                                        (14.0 * self.scale).max(10.0),
                                        FontFamily::Name(crate::lcars::FONT_ANTONIO_BOLD.into()),
                                    ))
                                    .color(crate::lcars::text()),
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
        let s = &self.sample;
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
                                    FontFamily::Name(crate::lcars::FONT_ANTONIO.into()),
                                ))
                                .color(crate::lcars::text()),
                        );
                        let frac = (*pw / 3000.0).clamp(0.0, 1.0) as f32;
                        gauge_bar(
                            ui,
                            frac,
                            &format!("{} · {:.0} V", fmt_w(*pw), v),
                            crate::lcars::accent(),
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
        // Was two blocking HTTP calls PER FRAME; now a background
        // fetch at most every 30 s, rendered from cache.
        if self
            .devices_fetch_at
            .map(|t| t.elapsed() > Duration::from_secs(30))
            .unwrap_or(true)
        {
            self.devices_fetch_at = Some(Instant::now());
            self.spawn_fetch(FetchKind::SysProfiles);
        }
        if let Some(sys) = &self.sys_status {
            readings_row(
                ui,
                "SYSTEM",
                sys.get("hostname").and_then(|v| v.as_str()).unwrap_or("?"),
                self.scale,
            );
        }
        if let Some(profiles) = &self.profiles {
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
    pub(crate) fn controls_view(&mut self, ui: &mut egui::Ui) {
        bar_label(ui, "CONTROLS", crate::lcars::accent(), self.scale);
        let ro = self.read_only.unwrap_or(true);
        if ro {
            ui.label(
                RichText::new("Read-only mode is ON — writes are blocked by the daemon. Turn it off in Settings → Write Safety (admin).")
                    .color(crate::lcars::orange_red()),
            );
        }
        self.need_auth_note(ui);
        if lcars_button(
            ui,
            "Reload control state",
            crate::lcars::bright_blue(),
            170.0 * self.scale,
            26.0 * self.scale,
        ) {
            self.load_control_state();
        }
        if !self.ctl_msg.is_empty() {
            ui.label(RichText::new(&self.ctl_msg).color(crate::lcars::text()));
        }
        let enabled = self.authed && !ro;
        ui.add_space(8.0 * self.scale);
        bar_label(
            ui,
            "GENERATOR (AGS)",
            crate::lcars::orange_red(),
            self.scale,
        );
        ui.horizontal(|ui| {
            for cmd in ["start", "stop", "exercise", "auto"] {
                let armed = self.ags_armed.as_deref() == Some(cmd);
                let label = if armed { format!("Confirm {cmd}?") } else { cmd.to_string() };
                if lcars_button_enabled(ui, &label, crate::lcars::accent(), 110.0 * self.scale, 30.0 * self.scale, enabled) {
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
                crate::lcars::accent(),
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
        bar_label(ui, "LOAD SHEDDING", crate::lcars::bright_blue(), self.scale);
        // Collect the few display strings instead of deep-cloning
        // the whole offgrid-status Value tree every frame.
        let load_rows: Vec<(&'static str, String, String, String)> = self
            .offgrid_status
            .as_ref()
            .map(|st| {
                let mut rows = Vec::new();
                for kind in ["shed", "dump"] {
                    if let Some(arr) = st
                        .get("loads")
                        .and_then(|l| l.get(kind))
                        .and_then(|v| v.as_array())
                    {
                        for l in arr {
                            let id = l.get("id").and_then(|v| v.as_str()).unwrap_or("?");
                            rows.push((
                                kind,
                                id.to_string(),
                                l.get("name")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or(id)
                                    .to_string(),
                                l.get("state")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("?")
                                    .to_string(),
                            ));
                        }
                    }
                }
                rows
            })
            .unwrap_or_default();
        {
            for (kind, id, name, state) in &load_rows {
                {
                    {
                        let id = id.as_str();
                        let name = name.as_str();
                        let state = state.as_str();
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("{name} ({kind}): {state}"))
                                    .font(FontId::new(
                                        (12.0 * self.scale).max(9.0),
                                        FontFamily::Name(crate::lcars::FONT_ANTONIO.into()),
                                    ))
                                    .color(crate::lcars::text()),
                            );
                            for mode in ["auto", "shed", "restore", "force_on", "force_off"] {
                                if lcars_button_enabled(
                                    ui,
                                    mode,
                                    crate::lcars::bright_blue(),
                                    80.0 * self.scale,
                                    26.0 * self.scale,
                                    enabled,
                                ) {
                                    match self.api.load_override(*kind, id, mode) {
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
        bar_label(ui, "EV CHARGER", crate::lcars::bright_blue(), self.scale);
        if self
            .ev_fetch_at
            .map(|t| t.elapsed() > Duration::from_secs(15))
            .unwrap_or(true)
        {
            self.ev_fetch_at = Some(Instant::now());
            self.spawn_fetch(FetchKind::EvStatus);
        }
        if let Some(ev) = &self.ev_status {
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
                    crate::lcars::bright_blue(),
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
            crate::lcars::bright_blue(),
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
                crate::lcars::accent(),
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
                        match crate::chat::run_voice_text(crate::chat::VOICE_BINARY, &question) {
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
                crate::chat::run_voice_wav(crate::chat::VOICE_BINARY, &in_wav, &out_wav)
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
