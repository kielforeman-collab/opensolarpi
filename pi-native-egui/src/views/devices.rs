//! Split from `views.rs` (Phase 2.2) — moved verbatim.

#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
use crate::lcars_widgets::bar_label;
use crate::lcars_widgets::gauge_bar;
use crate::lcars_widgets::readings_row;
use crate::sample::fmt_w;
use crate::App;
use crate::FetchKind;
use egui::Color32;
use egui::FontFamily;
use egui::FontId;
use egui::RichText;
use std::time::Duration;
use std::time::Instant;

impl App {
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
}
