//! UI glue: pushes a [`SystemState`] into the Slint `Model` global and wires
//! the `Model` callbacks to an [`UiActions`] implementation.
//!
//! This file is intentionally identical in the firmware crate (`src/`) and
//! the desktop simulator (`simulator/src/`) — both compile the same
//! `ui/main.slint`, so the generated types are the same. Keep the two copies
//! in sync; the firmware's `UiActions` impl talks to NVS/Modbus, the
//! simulator's mutates its local state.

use std::sync::Arc;

use open_solar_esp32_model as m;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::{Model, PackData, Palette};

/// Everything the UI can ask the app to do. Implemented by the firmware
/// (`src/main.rs`, talks to NVS/Modbus) and by the simulator
/// (`simulator/src/main.rs`, mutates local state).
pub trait UiActions: Send + Sync {
    fn navigate(&self, screen: i32);
    fn toggle_theme(&self);
    fn toggle_sound(&self);
    fn toggle_menu(&self);
    fn toggle_dhcp(&self);
    fn keypad_press(&self, key: SharedString);
    fn next_field(&self);
    fn select_field(&self, field: i32);
    fn set_start_soc(&self, v: i32);
    fn set_stop_soc(&self, v: i32);
    fn set_min_run(&self, v: i32);
    fn gen_start(&self);
    fn gen_stop(&self);
}

pub fn wire_callbacks(ui: &crate::MainWindow, actions: Arc<dyn UiActions>) {
    let model = ui.global::<Model>();
    let a = actions.clone();
    model.on_navigate(move |s| a.navigate(s));
    let a = actions.clone();
    model.on_toggle_theme(move || a.toggle_theme());
    let a = actions.clone();
    model.on_toggle_sound(move || a.toggle_sound());
    let a = actions.clone();
    model.on_toggle_menu(move || a.toggle_menu());
    let a = actions.clone();
    model.on_toggle_dhcp(move || a.toggle_dhcp());
    let a = actions.clone();
    model.on_keypad_press(move |k| a.keypad_press(k));
    let a = actions.clone();
    model.on_next_field(move || a.next_field());
    let a = actions.clone();
    model.on_select_field(move |f| a.select_field(f));
    let a = actions.clone();
    model.on_set_start_soc(move |v| a.set_start_soc(v));
    let a = actions.clone();
    model.on_set_stop_soc(move |v| a.set_stop_soc(v));
    let a = actions.clone();
    model.on_set_min_run(move |v| a.set_min_run(v));
    let a = actions.clone();
    model.on_gen_start(move || a.gen_start());
    let a = actions.clone();
    model.on_gen_stop(move || a.gen_stop());
}

/// Push a whole system state into the UI. Stale readings (never polled,
/// or older than `STALE_AFTER_MS`) become "—", never a frozen number
/// presented as live (PLAN.md §4). The timestamp rule lives in the model;
/// this function only applies it per domain.
pub fn push_state(ui: &crate::MainWindow, s: &m::SystemState) {
    let model = ui.global::<Model>();
    let palette = ui.global::<Palette>();
    palette.set_small(s.small_layout);
    palette.set_light(s.light_theme);

    // --- staleness (PLAN.md §4) + generator lock (PLAN.md §7) ---
    let inv_stale = s.inverter_is_stale();
    let packs_stale = s.packs_is_stale();
    let lock = m::safety::evaluate_gen_lock(s.modbus_link_live, inv_stale);
    model.set_stale(s.any_stale());
    model.set_gen_lock_banner(SharedString::from(lock.banner()));
    model.set_gen_locked(!lock.controls_unlocked());

    model.set_screen(s.screen.index());
    model.set_demo(s.demo_mode);
    model.set_clock(SharedString::from(&s.clock_hhmm));
    model.set_cpu(s.cpu_pct as i32);
    model.set_grid_on(s.grid_on && !inv_stale);
    model.set_sound(s.sound_on);

    // --- power flow ---
    let solar_kw = live(s.solar_kw, inv_stale);
    let solar_today = live(s.solar_today_kwh, inv_stale);
    let strings: [Option<m::PvString>; m::STRING_COUNT] = s.strings.map(|p| live(p, inv_stale));
    let gen_kw = live(s.gen_kw, inv_stale);
    let batt_soc = live(s.batt_soc, packs_stale);
    let batt_v = live(s.batt_v, packs_stale);
    let batt_kw = live(s.batt_kw, packs_stale);
    let load_kw = live(s.load_kw, inv_stale);

    model.set_solar_kw(SharedString::from(m::opt_or_dash(solar_kw, m::fmt_kw)));
    model.set_solar_foot(SharedString::from(match (solar_today, solar_kw) {
        (Some(t), Some(_)) => format!("Today {:.1} kWh · MPPT 1 + 2 active", t),
        _ => "—".to_string(),
    }));
    model.set_string_kw(arr_str(
        strings
            .iter()
            .map(|p| p.map(|x| m::fmt_kw(x.kw)).unwrap_or_else(|| "—".into())),
    ));
    model.set_string_pct(arr_f32(strings.iter().map(|p| {
        // Bar scale: 2.1 kWp per string (8.4 kWp array / 4 strings).
        p.map(|x| (x.kw / 2.1).clamp(0.0, 1.0)).unwrap_or(0.0)
    })));
    model.set_string_v(arr_str(
        strings
            .iter()
            .map(|p| p.map(|x| m::fmt_v0(x.volts)).unwrap_or_else(|| "—".into())),
    ));
    model.set_string_a(arr_str(
        strings
            .iter()
            .map(|p| p.map(|x| m::fmt_v1(x.amps)).unwrap_or_else(|| "—".into())),
    ));
    model.set_string_mppt(arr_i32(
        strings
            .iter()
            .map(|p| p.map(|x| x.mppt as i32).unwrap_or(0)),
    ));
    model.set_string_meta(arr_str(strings.iter().map(|p| {
        p.map(|x| {
            format!(
                "{} V · {} A · MPPT {}",
                m::fmt_v0(x.volts),
                m::fmt_v1(x.amps),
                x.mppt
            )
        })
        .unwrap_or_else(|| "—".into())
    })));

    model.set_gen_kw(SharedString::from(m::opt_or_dash(gen_kw, m::fmt_kw)));
    model.set_gen_v(SharedString::from(m::opt_or_dash(
        live(s.gen_v, inv_stale),
        m::fmt_v1,
    )));
    model.set_gen_status(SharedString::from(match gen_kw {
        Some(kw) if kw > 0.05 => "Running",
        _ => "Standby",
    }));
    model.set_gen_foot(SharedString::from(format!(
        "Auto-start at {}% SOC · Stops at {}% · Last run {}",
        s.gen.start_soc, s.gen.stop_soc, s.gen_last_run
    )));
    model.set_inv_ac_v(SharedString::from(m::opt_or_dash(
        live(s.ac_v, inv_stale),
        m::fmt_v1,
    )));
    model.set_inv_hz(SharedString::from(m::opt_or_dash(
        live(s.ac_hz, inv_stale),
        m::fmt_v1,
    )));
    model.set_inv_temp(SharedString::from(m::opt_or_dash(
        live(s.inv_temp_c, inv_stale),
        |t| format!("{:.0}", t),
    )));

    model.set_batt_soc(SharedString::from(m::opt_or_dash(batt_soc, m::fmt_pct)));
    model.set_batt_soc_num(batt_soc.unwrap_or(0.0));
    model.set_batt_nominal_v(SharedString::from(m::fmt_v1(m::NOMINAL_V)));
    model.set_batt_foot(SharedString::from(match (batt_kw, batt_v) {
        (Some(kw), Some(v)) => format!(
            "{:.1} kWh bank · {:+.2} kW {} · {:.1} V",
            m::BANK_KWH,
            kw,
            if kw >= 0.0 { "charging" } else { "discharging" },
            v
        ),
        _ => "—".to_string(),
    }));
    model.set_pack_dev(arr_i32(s.packs.iter().map(|p| {
        live(*p, packs_stale)
            .map(|x| x.deviation() as i32)
            .unwrap_or(0)
    })));
    model.set_pack_dev_v(arr_f32(s.packs.iter().map(|p| {
        live(*p, packs_stale)
            .map(|x| x.deviation_v())
            .unwrap_or(0.0)
    })));

    model.set_load_kw(SharedString::from(m::opt_or_dash(load_kw, m::fmt_kw)));
    model.set_load_foot(SharedString::from(
        match (
            live(s.load_today_kwh, inv_stale),
            live(s.load_peak_kw, inv_stale),
        ) {
            (Some(t), Some(p)) => format!("Today {:.1} kWh · Peak {:.1} kW", t, p),
            _ => "—".to_string(),
        },
    ));
    let load_curve = if inv_stale {
        None
    } else {
        s.load_curve.as_ref()
    };
    let (load_line, load_area) = match load_curve {
        Some(samples) => m::load_curve_paths(samples),
        None => (String::new(), String::new()),
    };
    model.set_load_line(SharedString::from(load_line));
    model.set_load_area(SharedString::from(load_area));
    let (gen_line, gen_area) = (
        m::line_path(&m::GEN_CURVE_POINTS),
        m::area_path(&m::GEN_CURVE_POINTS, m::GEN_CURVE_VIEWBOX.1),
    );
    model.set_gen_line(SharedString::from(gen_line));
    model.set_gen_area(SharedString::from(gen_area));
    model.set_gen_chart_cap(SharedString::from(format!(
        "LAST RUN · OUTPUT · {}",
        s.gen_last_run_h_text().to_uppercase()
    )));

    // --- battery detail ---
    model.set_batt_v2(SharedString::from(m::opt_or_dash(batt_v, m::fmt_v1)));
    model.set_batt_a(SharedString::from(match (batt_kw, batt_v) {
        (Some(kw), Some(v)) if v > 0.0 => format!("{:+.0}", kw * 1000.0 / v),
        _ => "—".to_string(),
    }));
    model.set_batt_kwh(SharedString::from(m::opt_or_dash(
        live(s.batt_kwh, packs_stale),
        m::fmt_kw1,
    )));
    let packs: Vec<PackData> = s
        .packs
        .iter()
        .map(|p| match live(*p, packs_stale) {
            Some(x) => PackData {
                soc: SharedString::from(m::fmt_pct(x.soc)),
                soc_num: x.soc,
                volts: SharedString::from(m::fmt_v1(x.volts)),
                temp: SharedString::from(format!("{:.0}", x.temp_c)),
                cycles: SharedString::from(x.cycles.to_string()),
                health: SharedString::from("Good"),
                dev: x.deviation() as i32,
            },
            None => PackData {
                soc: SharedString::from("—"),
                soc_num: 0.0,
                volts: SharedString::from("—"),
                temp: SharedString::from("—"),
                cycles: SharedString::from("—"),
                health: SharedString::from("—"),
                dev: 0,
            },
        })
        .collect();
    model.set_packs(ModelRc::new(VecModel::from(packs)));

    // --- solar detail ---
    model.set_solar_today2(SharedString::from(m::opt_or_dash(solar_today, m::fmt_kw1)));
    model.set_solar_peak(SharedString::from(match solar_kw {
        // Peak today is not a live reading yet; the sample value is 7.6 kW.
        // Live peak tracking (PLAN.md Phase 4) will fill this from history.
        Some(_) if s.demo_mode => "7.6".to_string(),
        _ => "—".to_string(),
    }));
    model.set_solar_kwp(SharedString::from("8.4"));

    // --- generator detail ---
    model.set_gen_runtime(SharedString::from(format!("{} h", s.gen_runtime_h)));
    model.set_gen_starts(SharedString::from(s.gen_starts.to_string()));
    model.set_gen_last_run(SharedString::from(s.gen_last_run_h_text()));
    model.set_gen_exercise(SharedString::from("Weekly · Mondays 10:00"));
    model.set_gen_auto_text(SharedString::from(format!(
        "On — starts at {}% SOC, stops at {}%",
        s.gen.start_soc, s.gen.stop_soc
    )));
    // gen_locked is set from the safety evaluation at the top of push_state.
    model.set_start_soc(s.gen.start_soc as i32);
    model.set_stop_soc(s.gen.stop_soc as i32);
    model.set_min_run(s.gen.min_run_h as i32);
    model.set_min_run_text(SharedString::from(if s.gen.min_run_h == 1 {
        "1 hour".to_string()
    } else {
        format!("{} hours", s.gen.min_run_h)
    }));
    model.set_run_summary(SharedString::from(format!(
        "Will start at {}% SOC, then run until {}% — at least {} per start.",
        s.gen.start_soc,
        s.gen.stop_soc,
        if s.gen.min_run_h == 1 {
            "1 hour".to_string()
        } else {
            format!("{} hours", s.gen.min_run_h)
        }
    )));
    model.set_gen_lock_note(SharedString::from(format!(
        "Start and stop unlock once the Modbus connection to the generator is verified. Until then, auto-start at {}% SOC stays in charge.",
        s.gen.start_soc
    )));

    // --- home load detail ---
    model.set_load_now(SharedString::from(m::opt_or_dash(load_kw, m::fmt_kw)));
    model.set_load_today2(SharedString::from(m::opt_or_dash(
        live(s.load_today_kwh, inv_stale),
        m::fmt_kw1,
    )));
    model.set_load_peak2(SharedString::from(m::opt_or_dash(
        live(s.load_peak_kw, inv_stale),
        m::fmt_kw1,
    )));
    model.set_load_peak_unit(SharedString::from(" kW · 19:40"));
    model.set_load_avg(SharedString::from(m::opt_or_dash(
        live(s.load_avg_kw, inv_stale),
        m::fmt_kw,
    )));

    // --- settings / network ---
    model.set_dhcp(s.net.dhcp);
    model.set_current_ip(SharedString::from(match s.current_ip {
        Some(ip) => format!(
            "{} ({})",
            m::fmt_ip(ip),
            if s.net.dhcp { "DHCP" } else { "static" }
        ),
        None => "—".to_string(),
    }));
    model.set_link(SharedString::from(if s.link_up {
        "Ethernet · 100 Mbps · Connected"
    } else {
        "Ethernet · Disconnected"
    }));
    model.set_ip(SharedString::from(&s.net_edit[0]));
    model.set_mask(SharedString::from(&s.net_edit[1]));
    model.set_gateway(SharedString::from(&s.net_edit[2]));
    model.set_dns(SharedString::from(&s.net_edit[3]));
    model.set_keypad_field(s.keypad_field as i32);
}

/// 100 ms UI tick: refresh the clock and CPU meter. Called from the main
/// event loop (firmware) or the simulator's render loop. (The Cylon slide
/// that used to advance here was removed Dec 8, 2026.)
pub fn tick_ui(ui: &crate::MainWindow, s: &m::SystemState) {
    let model = ui.global::<Model>();
    model.set_clock(SharedString::from(&s.clock_hhmm));
    model.set_cpu(s.cpu_pct as i32);
}

/// `None` when the reading's domain is stale, the value otherwise.
/// Stale readings render as "—" (PLAN.md §4).
fn live<T: Copy>(v: Option<T>, stale: bool) -> Option<T> {
    if stale {
        None
    } else {
        v
    }
}

fn arr_str<I: Iterator<Item = String>>(it: I) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        it.map(SharedString::from).collect::<Vec<_>>(),
    ))
}
fn arr_f32<I: Iterator<Item = f32>>(it: I) -> ModelRc<f32> {
    ModelRc::new(VecModel::from(it.collect::<Vec<_>>()))
}
fn arr_i32<I: Iterator<Item = i32>>(it: I) -> ModelRc<i32> {
    ModelRc::new(VecModel::from(it.collect::<Vec<_>>()))
}
