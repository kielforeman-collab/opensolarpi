//! Split from `views.rs` (Phase 2.2) — moved verbatim.

#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
use crate::lcars_widgets::bar_label;
use crate::lcars_widgets::gauge_bar;
use crate::lcars_widgets::lcars_button;
use crate::lcars_widgets::readings_row;
use crate::sample::fmt_w;
use crate::App;
use crate::FetchKind;
use egui::FontFamily;
use egui::FontId;
use egui::RichText;
use serde_json::Value;
use std::time::Duration;
use std::time::Instant;

impl App {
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
}
