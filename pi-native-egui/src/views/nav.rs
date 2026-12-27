//! Split from `views.rs` (Phase 2.2) — moved verbatim.

#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
use crate::lcars_widgets::lcars_button;
use crate::lcars_widgets::lcars_text_edit;
use crate::sample::fmt_w;
use crate::App;
use crate::FetchKind;
use crate::View;
use egui::Color32;
use egui::FontFamily;
use egui::FontId;
use egui::RichText;
use serde_json::Value;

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
                .filter(|w| w.widget_type == crate::layout::WidgetKind::LineChart)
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
}
