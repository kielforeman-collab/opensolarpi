//! Reworked mockup GUI for the native app (desktop 1024x600 variant
//! only): the light five-node power-flow schematic from the web
//! mockup — solar / inverter / home across the top, generator and the
//! battery (SoC the biggest number) below — plus the status strip,
//! the TODAY scoreboard and a nav row. Opt-in via Settings →
//! Appearance; LCARS stays the default on first boot.
//!
//! Data comes from the same live snapshot the LCARS screens use, so
//! the numbers match the web mockup layout exactly (live kW on each
//! node, today's kWh underneath). Generator Start/Stop uses the same
//! two-tap arm pattern as the hand-coded Controls view and needs an
//! Edge Admin sign-in, like every other write.

use crate::sample::Sample;
use crate::View;
use egui::{Align, Color32, Layout, Pos2, Rect, RichText, Stroke, UiBuilder, Vec2};
use serde_json::Value;

// Light mockup palette (web mockup theme vars).
pub(crate) const BG: Color32 = Color32::from_rgb(0xee, 0xf0, 0xea);
const PANEL: Color32 = Color32::WHITE;
const INK: Color32 = Color32::from_rgb(0x1a, 0x1d, 0x1a);
const MUTED: Color32 = Color32::from_rgb(0x6b, 0x72, 0x68);
const BORDER: Color32 = Color32::from_rgb(0xd5, 0xd8, 0xd0);
const AMBER: Color32 = Color32::from_rgb(0xd9, 0x93, 0x0d);
const GREEN: Color32 = Color32::from_rgb(0x1d, 0x9d, 0x63);
const BLUE: Color32 = Color32::from_rgb(0x25, 0x6f, 0xbd);
const RED: Color32 = Color32::from_rgb(0xc9, 0x3a, 0x2e);
const TEAL: Color32 = Color32::from_rgb(0x0f, 0x7a, 0x74);

/// What the mockup screen asks the app to do after a tap.
pub enum MockupAction {
    None,
    Navigate(View),
    SwitchToLcars,
    /// AGS command confirmed by the second tap ("start" | "stop").
    Ags(&'static str),
}

pub struct MockupData<'a> {
    pub sample: &'a Sample,
    /// Raw `/api/v1/metrics` snapshot, for today's kWh totals.
    pub snapshot: Option<&'a Value>,
    /// Raw `/api/v1/offgrid/status`, for AGS state / fuel / runtime.
    pub offgrid: Option<&'a Value>,
    pub authed: bool,
    pub clock: &'a str,
    /// Seconds since the live snapshot arrived (None = never).
    pub age_secs: Option<u64>,
}

fn tot(snapshot: Option<&Value>, key: &str) -> f64 {
    snapshot
        .and_then(|s| s.get("totals"))
        .and_then(|t| t.get(key))
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0)
}

fn offgrid_f<'a>(offgrid: Option<&'a Value>, keys: &[&str]) -> Option<&'a Value> {
    let mut cur = offgrid?;
    for k in keys {
        cur = cur.get(*k)?;
    }
    Some(cur)
}

fn fmt_kw(w: f64) -> String {
    format!("{:.2} kW", w / 1000.0)
}

/// Normalize -0.0 to 0.0 so today-totals never print "-0.0".
fn nz(v: f64) -> f64 {
    if v == 0.0 {
        0.0
    } else {
        v
    }
}

/// Draw the mockup home screen into the whole central panel.
/// Returns the navigation / command the app should act on.
pub fn draw_mockup_flow(
    ui: &mut egui::Ui,
    data: &MockupData,
    ags_armed: &mut Option<String>,
    msg: &mut String,
) -> MockupAction {
    let avail = ui.available_rect_before_wrap();
    let s = (avail.width() / 1024.0).min(avail.height() / 600.0);
    let ox = avail.center().x - 512.0 * s;
    let oy = avail.center().y - 300.0 * s;
    let r = |x: f32, y: f32, w: f32, h: f32| {
        Rect::from_min_size(Pos2::new(ox + x * s, oy + y * s), Vec2::new(w * s, h * s))
    };
    let p = ui.painter().clone();
    p.rect_filled(avail, 0.0, BG);

    let smp = data.sample;
    let gen_running = offgrid_f(data.offgrid, &["ags", "state"])
        .and_then(|v| v.as_str())
        .map(|st| st == "running")
        .unwrap_or(false)
        || smp.generator_w > 50.0;
    let charging = smp.batt_w > 20.0;
    let discharging = smp.batt_w < -20.0;
    let state_word = if gen_running {
        "GEN RUNNING"
    } else if charging {
        "CHARGING"
    } else if discharging {
        "DISCHARGING"
    } else {
        "IDLE"
    };
    let state_sub = if gen_running {
        "Generator"
    } else {
        "Solar / Battery"
    };
    let live = smp.live && data.age_secs.map(|a| a <= 5).unwrap_or(false);
    let (alarm_text, alarm_color) = if smp.fault {
        ("FAULT", RED)
    } else if !smp.live {
        ("NO DATA", AMBER)
    } else {
        ("NO ALARMS", GREEN)
    };

    let mut action = MockupAction::None;

    // ---- Top bar ----
    {
        let rect = r(16.0, 8.0, 992.0, 34.0);
        let mut top = ui.new_child(
            UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        top.label(
            RichText::new("OpenSolarPi")
                .size(20.0 * s)
                .strong()
                .color(INK),
        );
        top.label(
            RichText::new(format!("  ·  {}", smp.site_name))
                .size(14.0 * s)
                .color(MUTED),
        );
        top.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(data.clock).size(14.0 * s).color(MUTED));
            ui.label(
                RichText::new(if live { "LIVE" } else { "STALE" })
                    .size(14.0 * s)
                    .strong()
                    .color(if live { GREEN } else { AMBER }),
            );
        });
    }

    // ---- Status strip ----
    {
        let rect = r(16.0, 48.0, 992.0, 34.0);
        p.rect_filled(rect, 8.0 * s, PANEL);
        p.rect_stroke(
            rect,
            8.0 * s,
            Stroke::new(1.0, BORDER),
            egui::StrokeKind::Outside,
        );
        let mut strip = ui.new_child(
            UiBuilder::new()
                .max_rect(rect.shrink(12.0 * s))
                .layout(Layout::left_to_right(Align::Center)),
        );
        strip.label(RichText::new(state_word).size(17.0 * s).strong().color(INK));
        strip.label(
            RichText::new(format!("  {state_sub}"))
                .size(13.0 * s)
                .color(MUTED),
        );
        // Alarm pill → Alerts view.
        if strip
            .add(
                egui::Button::new(
                    RichText::new(alarm_text)
                        .size(12.0 * s)
                        .strong()
                        .color(Color32::WHITE),
                )
                .fill(alarm_color)
                .corner_radius(999.0),
            )
            .clicked()
        {
            action = MockupAction::Navigate(View::Alerts);
        }
        strip.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let age = match data.age_secs {
                Some(a) => format!("updated {a}s ago"),
                None => "waiting for data".to_string(),
            };
            ui.label(RichText::new(age).size(13.0 * s).color(MUTED));
        });
    }

    // ---- Flow wires (under the nodes) ----
    let wire_w = |watts: f64| ((2.0 + 5.0 * (watts.max(0.0) / 12000.0).sqrt()) * s as f64) as f32;
    // Solar → inverter.
    p.line_segment(
        [
            Pos2::new(ox + 256.0 * s, oy + 167.0 * s),
            Pos2::new(ox + 392.0 * s, oy + 167.0 * s),
        ],
        Stroke::new(wire_w(smp.pv_w), AMBER),
    );
    // Inverter → home.
    p.line_segment(
        [
            Pos2::new(ox + 632.0 * s, oy + 167.0 * s),
            Pos2::new(ox + 768.0 * s, oy + 167.0 * s),
        ],
        Stroke::new(wire_w(smp.load_w), BLUE),
    );
    // Generator → inverter (diagonal, like the web schematic).
    p.line_segment(
        [
            Pos2::new(ox + 200.0 * s, oy + 280.0 * s),
            Pos2::new(ox + 460.0 * s, oy + 242.0 * s),
        ],
        Stroke::new(wire_w(smp.generator_w), RED),
    );
    // Inverter → battery.
    let batt_color = if charging { GREEN } else { BLUE };
    p.line_segment(
        [
            Pos2::new(ox + 512.0 * s, oy + 242.0 * s),
            Pos2::new(ox + 560.0 * s, oy + 280.0 * s),
        ],
        Stroke::new(wire_w(smp.batt_w.abs()), batt_color),
    );

    // ---- Flow nodes ----
    let pv_today = tot(data.snapshot, "pv_energy_today_kwh");
    let load_today = tot(data.snapshot, "load_energy_today_kwh");
    let gen_today = tot(data.snapshot, "generator_energy_today_kwh");

    node_card(
        ui,
        r(16.0, 92.0, 240.0, 150.0),
        s,
        "SOLAR",
        AMBER,
        &fmt_kw(smp.pv_w),
        &[
            (format!("{pv_today:.1} kWh today"), MUTED),
            (
                if smp.strings.is_empty() {
                    if smp.inv_name.is_empty() {
                        "—".to_string()
                    } else {
                        smp.inv_name.clone()
                    }
                } else {
                    format!("{} strings", smp.strings.len())
                },
                MUTED,
            ),
        ],
    );
    node_card(
        ui,
        r(392.0, 92.0, 240.0, 150.0),
        s,
        if smp.inv_name.contains("SUNON") || smp.inv_name.contains("SG01LP1") {
            "INVERTER · SUNON 12"
        } else {
            "INVERTER · RX-12K"
        },
        BLUE,
        &fmt_kw(smp.load_w),
        &[
            (format!("PV in {}", fmt_kw(smp.pv_w)), MUTED),
            (
                if smp.mode.is_empty() {
                    "—".to_string()
                } else {
                    smp.mode.clone()
                },
                MUTED,
            ),
        ],
    );
    node_card(
        ui,
        r(768.0, 92.0, 240.0, 150.0),
        s,
        "HOME",
        BLUE,
        &fmt_kw(smp.load_w),
        &[
            (format!("{load_today:.1} kWh today"), MUTED),
            (format!("{:.1} Hz", smp.grid_freq_hz), MUTED),
        ],
    );

    // Generator node with Start/Stop (two-tap, admin only).
    {
        let rect = r(16.0, 280.0, 240.0, 132.0);
        p.rect_filled(rect, 10.0 * s, PANEL);
        p.rect_stroke(
            rect,
            10.0 * s,
            Stroke::new(1.0, BORDER),
            egui::StrokeKind::Outside,
        );
        let mut card = ui.new_child(
            UiBuilder::new()
                .max_rect(rect.shrink2(Vec2::new(12.0 * s, 10.0 * s)))
                .layout(Layout::top_down(Align::LEFT)),
        );
        card.label(
            RichText::new("GENERATOR")
                .size(12.0 * s)
                .strong()
                .color(RED),
        );
        card.label(
            RichText::new(if gen_running { "RUNNING" } else { "STANDBY" })
                .size(24.0 * s)
                .strong()
                .color(INK),
        );
        let fuel = offgrid_f(data.offgrid, &["homestead", "fuel_tank_pct"])
            .and_then(|v| v.as_f64())
            .map(|f| format!(" · fuel {f:.0}%"))
            .unwrap_or_default();
        card.label(
            RichText::new(format!(
                "{} · {:.1} kWh today{fuel}",
                fmt_kw(smp.generator_w),
                gen_today
            ))
            .size(12.0 * s)
            .color(MUTED),
        );
        let cmd: &'static str = if gen_running { "stop" } else { "start" };
        let armed = ags_armed.as_deref() == Some(cmd);
        let label = if armed {
            format!("Confirm {cmd}?")
        } else if gen_running {
            "Stop generator".to_string()
        } else {
            "Start generator".to_string()
        };
        let enabled = data.authed;
        let btn = egui::Button::new(
            RichText::new(label)
                .size(13.0 * s)
                .strong()
                .color(Color32::WHITE),
        )
        .fill(if armed {
            RED
        } else if gen_running {
            RED
        } else {
            TEAL
        });
        if card.add_enabled(enabled, btn).clicked() {
            if armed {
                *ags_armed = None;
                action = MockupAction::Ags(cmd);
            } else {
                *ags_armed = Some(cmd.to_string());
                *msg = format!(
                    "{cmd} is armed — press again to confirm. Generator commands always ask twice."
                );
            }
        }
        if !data.authed {
            card.label(
                RichText::new("Sign in as Edge Admin to control the generator.")
                    .size(11.0 * s)
                    .color(MUTED),
            );
        }
    }

    // Battery node: SoC is the biggest number on the screen.
    // Two fixed columns with a hand-painted divider.
    {
        let rect = r(392.0, 280.0, 616.0, 132.0);
        p.rect_filled(rect, 10.0 * s, PANEL);
        p.rect_stroke(
            rect,
            10.0 * s,
            Stroke::new(1.0, BORDER),
            egui::StrokeKind::Outside,
        );
        let inner = rect.shrink2(Vec2::new(14.0 * s, 10.0 * s));
        let div_x = inner.left() + 170.0 * s;
        p.vline(
            div_x,
            inner.top()..=inner.bottom(),
            Stroke::new(1.0, BORDER),
        );
        let mut left = ui.new_child(
            UiBuilder::new()
                .max_rect(Rect::from_min_max(
                    inner.min,
                    Pos2::new(div_x - 10.0 * s, inner.bottom()),
                ))
                .layout(Layout::top_down(Align::LEFT)),
        );
        left.label(
            RichText::new("BATTERY")
                .size(12.0 * s)
                .strong()
                .color(GREEN),
        );
        left.label(
            RichText::new(format!("{:.0}%", smp.soc))
                .size(52.0 * s)
                .strong()
                .color(INK),
        );
        left.label(RichText::new("state of charge").size(12.0 * s).color(MUTED));
        let mut right = ui.new_child(
            UiBuilder::new()
                .max_rect(Rect::from_min_max(
                    Pos2::new(div_x + 10.0 * s, inner.top()),
                    inner.max,
                ))
                .layout(Layout::top_down(Align::LEFT)),
        );
        {
            let flow = if charging {
                format!("Charging +{}", fmt_kw(smp.batt_w))
            } else if discharging {
                format!("Discharging −{}", fmt_kw(smp.batt_w.abs()))
            } else {
                "Idle".to_string()
            };
            right.label(RichText::new(flow).size(16.0 * s).strong().color(INK));
            let current = if smp.batt_v > 1.0 {
                format!("{:.1} A", smp.batt_w / smp.batt_v)
            } else {
                "—".to_string()
            };
            right.label(
                RichText::new(format!("{:.1} V · {current}", smp.batt_v))
                    .size(13.0 * s)
                    .color(MUTED),
            );
            let remaining = smp
                .batt_remaining_kwh
                .map(|k| format!("{k:.1} kWh remaining"))
                .unwrap_or_else(|| "— remaining".to_string());
            let full = smp
                .batt_full_kwh
                .map(|k| format!(" of {k:.1} kWh"))
                .unwrap_or_default();
            right.label(
                RichText::new(format!("{remaining}{full}"))
                    .size(13.0 * s)
                    .color(MUTED),
            );
            let chg = nz(tot(data.snapshot, "battery_charge_today_kwh"));
            let dis = nz(tot(data.snapshot, "battery_discharge_today_kwh"));
            // The minus is conditional: a literal "−" would print
            // "−0.0" on a day with no discharge yet.
            let dis_txt = if dis > 0.005 {
                format!("−{dis:.1}")
            } else {
                "0.0".to_string()
            };
            right.label(
                RichText::new(format!("Today: +{chg:.1} kWh charged · {dis_txt} kWh used"))
                    .size(13.0 * s)
                    .color(MUTED),
            );
        }
    }
    // ---- TODAY scoreboard (energy only; live kW lives on the nodes) ----
    {
        let rect = r(16.0, 424.0, 992.0, 42.0);
        p.rect_filled(rect, 8.0 * s, PANEL);
        p.rect_stroke(
            rect,
            8.0 * s,
            Stroke::new(1.0, BORDER),
            egui::StrokeKind::Outside,
        );
        let mut sb = ui.new_child(
            UiBuilder::new()
                .max_rect(rect.shrink(12.0 * s))
                .layout(Layout::left_to_right(Align::Center)),
        );
        sb.label(RichText::new("TODAY").size(13.0 * s).strong().color(INK));
        let stored = nz(pv_today + gen_today - load_today);
        let self_suff = if load_today > 0.01 {
            let grid_in = tot(data.snapshot, "grid_import_today_kwh");
            Some((1.0 - grid_in / load_today).clamp(0.0, 1.0) * 100.0)
        } else {
            None
        };
        for (label, value) in [
            ("Solar", format!("{pv_today:.1} kWh")),
            ("Home", format!("{load_today:.1} kWh")),
            (
                "Stored",
                format!("{}{:.1} kWh", if stored >= 0.0 { "+" } else { "" }, stored),
            ),
            ("Generator", format!("{gen_today:.1} kWh")),
            (
                "Self-consumed",
                self_suff
                    .map(|v| format!("{v:.0}%"))
                    .unwrap_or_else(|| "—".to_string()),
            ),
        ] {
            sb.separator();
            sb.label(
                RichText::new(format!("{label} "))
                    .size(13.0 * s)
                    .color(MUTED),
            );
            sb.label(RichText::new(value).size(13.0 * s).strong().color(INK));
        }
    }

    // ---- Message line ----
    if !msg.is_empty() {
        let mut m = ui.new_child(
            UiBuilder::new()
                .max_rect(r(16.0, 472.0, 992.0, 20.0))
                .layout(Layout::top_down(Align::LEFT)),
        );
        m.label(RichText::new(msg.as_str()).size(12.0 * s).color(MUTED));
    }

    // ---- Nav row ----
    {
        let rect = r(16.0, 498.0, 992.0, 56.0);
        let mut nav = ui.new_child(
            UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        let items: [(View, &str); 6] = [
            (View::WarpCore, "Power Flow"),
            (View::Energy, "Energy"),
            (View::Devices, "Devices"),
            (View::Controls, "Controls"),
            (View::Alerts, "Alerts"),
            (View::Settings, "Settings"),
        ];
        for (v, label) in items {
            let active = v == View::WarpCore;
            let btn = egui::Button::new(
                RichText::new(label)
                    .size(14.0 * s)
                    .strong()
                    .color(if active { Color32::WHITE } else { INK }),
            )
            .fill(if active { INK } else { PANEL })
            .min_size(Vec2::new(108.0 * s, 44.0 * s));
            if nav.add(btn).clicked() {
                action = MockupAction::Navigate(v);
            }
            nav.add_space(8.0 * s);
        }
        nav.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let btn = egui::Button::new(RichText::new("LCARS").size(14.0 * s).strong().color(INK))
                .fill(PANEL)
                .min_size(Vec2::new(108.0 * s, 44.0 * s));
            if ui.add(btn).clicked() {
                action = MockupAction::SwitchToLcars;
            }
        });
    }

    action
}

/// One flow node card: coloured label, one big number, small sub-lines.
fn node_card(
    ui: &mut egui::Ui,
    rect: Rect,
    s: f32,
    label: &str,
    color: Color32,
    big: &str,
    subs: &[(String, Color32)],
) {
    let p = ui.painter().clone();
    p.rect_filled(rect, 10.0 * s, PANEL);
    p.rect_stroke(
        rect,
        10.0 * s,
        Stroke::new(1.0, BORDER),
        egui::StrokeKind::Outside,
    );
    let mut card = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink2(Vec2::new(12.0 * s, 10.0 * s)))
            .layout(Layout::top_down(Align::LEFT)),
    );
    card.label(RichText::new(label).size(12.0 * s).strong().color(color));
    card.label(RichText::new(big).size(28.0 * s).strong().color(INK));
    for (text, c) in subs {
        card.label(RichText::new(text).size(12.0 * s).color(*c));
    }
}
