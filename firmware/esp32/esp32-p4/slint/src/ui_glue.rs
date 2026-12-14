//! UI glue: pushes a [`SystemState`] into the Slint `Model` global and wires
//! the `Model` callbacks to an [`UiActions`] implementation.
//!
//! This file is intentionally identical in the firmware crate (`src/`) and
//! the desktop simulator (`simulator/src/`) — both compile the same
//! `ui/main.slint`, so the generated types are the same. Keep the two copies
//! in sync; the firmware's `UiActions` impl talks to NVS/Modbus, the
//! simulator's mutates its local state.

use std::sync::Arc;

use open_solar_esp32_common::demo;
use open_solar_esp32_common::selection::BrandSelection;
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
    /// Settings/drawer brand rows: cycle the installed brand.
    fn cycle_inverter_brand(&self);
    fn cycle_battery_brand(&self);
    fn keypad_press(&self, key: SharedString);
    fn next_field(&self);
    fn select_field(&self, field: i32);
    fn set_start_soc(&self, v: i32);
    fn set_stop_soc(&self, v: i32);
    fn set_min_run(&self, v: i32);
    fn gen_start(&self);
    fn gen_stop(&self);
    // Clean-room UI: navigate (0 flow, 1 charging, 2 battery, 3 history,
    // 4 generator), toggle the drawer, set the theme (0 light, 1 dark,
    // 2 e-ink), pick a battery page (0/1), switch Crow/classic mode.
    fn crow_navigate(&self, screen: i32);
    fn crow_toggle_drawer(&self);
    fn crow_set_theme(&self, theme: i32);
    fn crow_battery_page(&self, page: i32);
    fn crow_detail_page(&self, delta: i32);
    fn crow_set_mode(&self, crow: bool);
    // Settings tabs + MQTT editor.
    fn settings_tab_select(&self, tab: i32);
    fn mqtt_toggle(&self);
    fn mqtt_select_field(&self, field: i32);
    fn mqtt_key(&self, key: SharedString);
    fn mqtt_next_field(&self);
    fn mqtt_done(&self);
    fn mqtt_cancel(&self);
    fn mqtt_toggle_show_pass(&self);
    fn mqtt_toggle_shift(&self);
    fn mqtt_toggle_symbols(&self);
    /// Clean-room drawer -> classic MQTT settings tab (same screen,
    /// no duplicated settings UI).
    fn crow_open_mqtt(&self);
    // Settings -> UPDATE (OTA): host editor + explicit CHECK/INSTALL.
    fn ota_select_host(&self);
    fn ota_key(&self, key: SharedString);
    fn ota_done(&self);
    fn ota_cancel(&self);
    fn ota_check(&self);
    fn ota_install(&self);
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
    model.on_cycle_inverter_brand(move || a.cycle_inverter_brand());
    let a = actions.clone();
    model.on_cycle_battery_brand(move || a.cycle_battery_brand());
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
    let a = actions.clone();
    model.on_crow_navigate(move |s| a.crow_navigate(s));
    let a = actions.clone();
    model.on_crow_toggle_drawer(move || a.crow_toggle_drawer());
    let a = actions.clone();
    model.on_crow_set_theme(move |t| a.crow_set_theme(t));
    let a = actions.clone();
    model.on_crow_set_battery_page(move |p| a.crow_battery_page(p));
    let a = actions.clone();
    model.on_crow_detail_page(move |d| a.crow_detail_page(d));
    let a = actions.clone();
    model.on_crow_set_mode(move |c| a.crow_set_mode(c));
    let a = actions.clone();
    model.on_settings_tab_select(move |t| a.settings_tab_select(t));
    let a = actions.clone();
    model.on_mqtt_toggle(move || a.mqtt_toggle());
    let a = actions.clone();
    model.on_mqtt_select_field(move |f| a.mqtt_select_field(f));
    let a = actions.clone();
    model.on_mqtt_key(move |k| a.mqtt_key(k));
    let a = actions.clone();
    model.on_mqtt_next_field(move || a.mqtt_next_field());
    let a = actions.clone();
    model.on_mqtt_done(move || a.mqtt_done());
    let a = actions.clone();
    model.on_mqtt_cancel(move || a.mqtt_cancel());
    let a = actions.clone();
    model.on_mqtt_toggle_show_pass(move || a.mqtt_toggle_show_pass());
    let a = actions.clone();
    model.on_mqtt_toggle_shift(move || a.mqtt_toggle_shift());
    let a = actions.clone();
    model.on_mqtt_toggle_symbols(move || a.mqtt_toggle_symbols());
    let a = actions.clone();
    model.on_crow_open_mqtt(move || a.crow_open_mqtt());
    let a = actions.clone();
    model.on_ota_select_host(move || a.ota_select_host());
    let a = actions.clone();
    model.on_ota_key(move |k| a.ota_key(k));
    let a = actions.clone();
    model.on_ota_done(move || a.ota_done());
    let a = actions.clone();
    model.on_ota_cancel(move || a.ota_cancel());
    let a = actions.clone();
    model.on_ota_check(move || a.ota_check());
    let a = actions.clone();
    model.on_ota_install(move || a.ota_install());
}

/// Push a whole system state into the UI. Stale readings (never polled,
/// or older than `STALE_AFTER_MS`) become "—", never a frozen number
/// presented as live (PLAN.md §4). The timestamp rule lives in the model;
/// this function only applies it per domain.
pub fn push_state(ui: &crate::MainWindow, s: &m::SystemState) {
    let model = ui.global::<Model>();
    let palette = ui.global::<Palette>();
    palette.set_small(s.small_layout);
    palette.set_compact(s.compact_layout);
    palette.set_light(s.light_theme);
    palette.set_crow_eink(s.eink_theme);

    // --- clean-room UI state ---
    model.set_crow_mode(s.crow_mode);
    model.set_crow_screen(s.crow_screen.index());
    model.set_crow_drawer(s.crow_drawer_open);
    model.set_crow_battery_page(s.crow_battery_page as i32);
    model.set_crow_theme(if s.eink_theme {
        2
    } else if s.light_theme {
        0
    } else {
        1
    });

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

    // --- brand picker rows (settings + Crow drawer) ---
    let sel = BrandSelection::from_keys(Some(&s.inverter_brand), Some(&s.battery_brand));
    model.set_inverter_brand(SharedString::from(
        sel.inverter_label_fit(28).to_uppercase(),
    ));
    model.set_battery_brand(SharedString::from(sel.battery_label_fit(28).to_uppercase()));
    // Crow drawer rows are narrow: tag on the kind line, name fitted
    // alone (23 chars clears the chevron at fs2 in a 280px row) —
    // same pattern as the AGC/CrowPanel drawers.
    model.set_drawer_inverter_kind(SharedString::from(format!(
        "INVERTER - {}",
        sel.inverter_support_tag()
    )));
    model.set_drawer_inverter_name(SharedString::from(sel.inverter_name_fit(23).to_uppercase()));
    model.set_drawer_battery_kind(SharedString::from(format!(
        "BATTERY - {}",
        sel.battery_support_tag()
    )));
    model.set_drawer_battery_name(SharedString::from(sel.battery_name_fit(23).to_uppercase()));
    model.set_crow_inv_title(SharedString::from(format!(
        "INVERTER - {}",
        sel.inverter_model_short()
    )));
    model.set_crow_grid(SharedString::from(match live(s.grid_kw, inv_stale) {
        Some(v) => format!("GRID {:.1} KW", v),
        None => "GRID — KW".to_string(),
    }));
    {
        const PER_PAGE: usize = 10;
        let rows = if inv_stale {
            &[][..]
        } else {
            &s.detail_rows[..]
        };
        let pages = rows.len().div_ceil(PER_PAGE).max(1);
        let page = (s.detail_page as usize).min(pages - 1);
        let lines: Vec<SharedString> = if rows.is_empty() {
            vec![SharedString::from("NO DATA - INVERTER NOT ANSWERING")]
        } else {
            rows.iter()
                .skip(page * PER_PAGE)
                .take(PER_PAGE)
                .map(|r| SharedString::from(format!("{}  {}", r.label.to_uppercase(), r.value)))
                .collect()
        };
        model.set_crow_detail_lines(ModelRc::new(VecModel::from(lines)));
        model.set_crow_detail_page_label(SharedString::from(format!("{} / {}", page + 1, pages)));
    }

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
    // The generator last-run curve is preview sample data: it only ever
    // draws in demo mode. In live mode there is no recorded last run
    // yet, so the chart stays empty instead of showing a fabricated
    // curve.
    let (gen_line, gen_area) = if s.demo_mode {
        (
            m::line_path(&m::GEN_CURVE_POINTS),
            m::area_path(&m::GEN_CURVE_POINTS, m::GEN_CURVE_VIEWBOX.1),
        )
    } else {
        (String::new(), String::new())
    };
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
    // The peak time (19:40) is preview sample data: it only ever shows
    // in demo mode. In live mode the peak has no recorded time yet.
    model.set_load_peak_unit(SharedString::from(if s.demo_mode {
        " kW · 19:40"
    } else {
        " kW"
    }));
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

    // --- settings / MQTT ---
    model.set_settings_tab(s.settings_tab as i32);
    model.set_mqtt_enabled(s.mqtt.enabled);
    model.set_mqtt_status(SharedString::from(s.mqtt.status_text()));
    model.set_mqtt_status_code(if s.mqtt.enabled {
        s.mqtt.status as i32
    } else {
        0
    });
    model.set_mqtt_host(SharedString::from(&s.mqtt.host));
    model.set_mqtt_port(SharedString::from(s.mqtt.port.to_string()));
    model.set_mqtt_user(SharedString::from(&s.mqtt.username));
    model.set_mqtt_pass(SharedString::from(s.mqtt.password_display()));
    model.set_mqtt_show_pass(s.mqtt.show_password);
    model.set_mqtt_id(SharedString::from(&s.mqtt.panel_id));
    model.set_mqtt_pfx(SharedString::from(&s.mqtt.prefix));
    model.set_mqtt_editing(s.mqtt.editing);
    model.set_mqtt_field(s.mqtt.field as i32);
    model.set_mqtt_edit_label(SharedString::from(
        m::MqttPanelSettings::FIELD_LABELS[s.mqtt.field as usize],
    ));
    model.set_mqtt_edit_value(SharedString::from(
        if s.mqtt.field == 3 && !s.mqtt.show_password {
            "*".repeat(s.mqtt.edit[3].len())
        } else {
            s.mqtt.edit[s.mqtt.field as usize].clone()
        },
    ));
    model.set_mqtt_shift(s.mqtt.shift);
    model.set_mqtt_symbols(s.mqtt.symbols);
    model.set_mqtt_error(SharedString::from(&s.mqtt.error));

    // --- settings / OTA update ---
    model.set_ota_version(SharedString::from(format!(
        "FIRMWARE {} \u{b7} {}",
        open_solar_esp32_common::ota::FIRMWARE_VERSION,
        open_solar_esp32_model::ota::VARIANT_SLINT_P4
    )));
    model.set_ota_host(SharedString::from(&s.ota.host));
    model.set_ota_editing(s.ota.editing);
    model.set_ota_edit_value(SharedString::from(&s.ota.edit));
    model.set_ota_error(SharedString::from(&s.ota.error));
    model.set_ota_status(SharedString::from(s.ota.status.status_text(
        open_solar_esp32_common::ota::running_version(),
        s.ota.available_version,
    )));
    model.set_ota_can_install(s.ota.status.can_install());
    model.set_ota_busy(s.ota.status.is_busy());
    model.set_ota_percent(s.ota.status.percent().map(|p| p as i32).unwrap_or(-1));

    // --- clean-room UI strings (uppercase, 1 decimal, AGC wording) ---
    model.set_crow_solar_kw(SharedString::from(crow_kw(solar_kw)));
    model.set_crow_solar_today(SharedString::from(match solar_today {
        Some(t) => format!("{:.1} KWH TODAY", t),
        None => "— KWH TODAY".to_string(),
    }));
    let (mppt1, mppt2) = mppt_totals(&strings);
    model.set_crow_mppt1(SharedString::from(mppt1));
    model.set_crow_mppt2(SharedString::from(mppt2));
    model.set_crow_flow_dir(SharedString::from(flow_direction(gen_kw, batt_kw)));
    model.set_crow_self_consumed(SharedString::from(self_consumed_line(
        live(s.load_today_kwh, inv_stale),
        solar_today,
    )));
    model.set_crow_load_kw(SharedString::from(crow_kw(load_kw)));
    model.set_crow_load_today(SharedString::from(
        match live(s.load_today_kwh, inv_stale) {
            Some(t) => format!("{:.1} KWH TODAY", t),
            None => "— KWH TODAY".to_string(),
        },
    ));
    let discharge = match batt_kw {
        Some(kw) if kw < 0.0 => Some(-kw),
        Some(_) => Some(0.0),
        None => None,
    };
    model.set_crow_backup(SharedString::from(match discharge {
        Some(d) => format!("BACKUP {:.1} KW", d),
        None => "BACKUP — KW".to_string(),
    }));
    let gen_running = demo::gen_running(gen_kw);
    model.set_crow_gen_running(gen_running);
    model.set_crow_gen_state(SharedString::from(if gen_running {
        "RUNNING"
    } else {
        "OFF"
    }));
    model.set_crow_gen_kw(SharedString::from(crow_kw(gen_kw)));
    model.set_crow_gen_runtime(SharedString::from(format!(
        "{} H RUN TOTAL",
        s.gen_runtime_h
    )));
    let (gs_line, gs_line2) = gen_state_lines(gen_running, gen_kw);
    model.set_crow_gen_state_line(SharedString::from(gs_line));
    model.set_crow_gen_state_line2(SharedString::from(gs_line2));
    model.set_crow_gen_last_run(SharedString::from(format!(
        "LAST RUN {}",
        s.gen_last_run.to_uppercase()
    )));
    model.set_crow_gen_last_dur(SharedString::from(format!(
        "DURATION {}",
        s.gen_last_run_h_text().to_uppercase()
    )));
    let (dir_word, dir_kw) = demo::batt_direction(batt_kw);
    model.set_crow_batt_dir(SharedString::from(match dir_word {
        "IDLE" => format!("{} - {} KW", dir_word, crow_f1(dir_kw.map(|k| k.abs()))),
        "CHARGING" => format!("▲ {} - {} KW", dir_word, crow_f1(dir_kw.map(|k| k.abs()))),
        _ => format!("▼ {} - {} KW", dir_word, crow_f1(dir_kw.map(|k| k.abs()))),
    }));
    model.set_crow_batt_kwh_line(SharedString::from(format!(
        "{} OF 51.2 KWH STORED",
        crow_f1(live(s.batt_kwh, packs_stale))
    )));
    model.set_crow_batt_eta(SharedString::from(
        match demo::hours_to_full(batt_kw, live(s.batt_kwh, packs_stale)) {
            Some(h) => format!("ETA {:.1} H TO FULL - RESERVE 20%", h),
            None => "NOT CHARGING - RESERVE 20%".to_string(),
        },
    ));
    model.set_crow_batt_kw(SharedString::from(crow_kw(batt_kw)));
    model.set_crow_charge_eta(SharedString::from(
        match demo::hours_to_full(batt_kw, live(s.batt_kwh, packs_stale)) {
            Some(h) => format!("{:.1} H", h),
            None => "— H".to_string(),
        },
    ));
    model.set_crow_batt_kwh(SharedString::from(crow_kwh(live(s.batt_kwh, packs_stale))));
    model.set_crow_pack_health(arr_str(s.packs.iter().map(|p| {
        match live(*p, packs_stale) {
            Some(x) if demo::pack_healthy(&x) => "HEALTHY".to_string(),
            Some(_) => "CHECK".to_string(),
            None => "—".to_string(),
        }
    })));

    // --- clean-room history chart (viewBox 100x30, 0..6 kW) ---
    // Recorded history only: the curves are synthesised from the
    // sample day in demo mode, and the gateway records no history yet
    // in live mode — so without a load curve the chart stays empty
    // instead of showing a fabricated day.
    let (hist_solar, hist_solar_area, hist_home, hist_batt, s_leg, h_leg, b_leg) =
        if inv_stale || s.load_curve.is_none() {
            (
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                "SOLAR — KWH".to_string(),
                "HOME — KWH".to_string(),
                "BATTERY —% TO —%".to_string(),
            )
        } else {
            history_paths(s)
        };
    model.set_crow_hist_solar(SharedString::from(hist_solar));
    model.set_crow_hist_solar_area(SharedString::from(hist_solar_area));
    model.set_crow_hist_home(SharedString::from(hist_home));
    model.set_crow_hist_batt(SharedString::from(hist_batt));
    model.set_crow_hist_solar_leg(SharedString::from(s_leg));
    model.set_crow_hist_home_leg(SharedString::from(h_leg));
    model.set_crow_hist_batt_leg(SharedString::from(b_leg));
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

/// Crow formatting (AGC `kw` / `kwh` / `fmt1`): uppercase units, 1 decimal.
fn crow_kw(v: Option<f32>) -> String {
    match v {
        Some(x) => format!("{:.1} KW", x),
        None => "— KW".to_string(),
    }
}
fn crow_kwh(v: Option<f32>) -> String {
    match v {
        Some(x) => format!("{:.1} KWH", x),
        None => "— KWH".to_string(),
    }
}
fn crow_f1(v: Option<f32>) -> String {
    match v {
        Some(x) => format!("{:.1}", x),
        None => "—".to_string(),
    }
}

/// MPPT totals: PV1 = strings 1+2, PV2 = strings 3+4 (AGC `mppt_kw`).
/// "—" when no string is live.
fn mppt_totals(strings: &[Option<m::PvString>; m::STRING_COUNT]) -> (String, String) {
    let any = strings.iter().any(|p| p.is_some());
    if !any {
        return ("PV1 — KW".to_string(), "PV2 — KW".to_string());
    }
    let sum = |mppt: u8| -> f32 {
        // `+ 0.0` normalizes the -0.0 an empty f32 sum produces, so a
        // dark tracker reads "0.0 KW", never "-0.0 KW".
        strings
            .iter()
            .flatten()
            .filter(|st| st.mppt == mppt)
            .map(|st| st.kw)
            .sum::<f32>()
            + 0.0
    };
    (
        format!("PV1 {:.1} KW", sum(1)),
        format!("PV2 {:.1} KW", sum(2)),
    )
}

/// Inverter direction word for the Flow screen (AGC `render_flow`).
/// Takes the (staleness-gated) readings, not the state.
fn flow_direction(gen_kw: Option<f32>, batt_kw: Option<f32>) -> &'static str {
    if demo::gen_running(gen_kw) {
        "GEN / BATTERY"
    } else if demo::batt_direction(batt_kw).0 == "DISCHARGING" {
        "BATTERY / HOME"
    } else {
        "SOLAR / BATTERY"
    }
}

/// "SELF-CONSUMED TODAY 100%" (the 100% form drops "TODAY": one char too
/// wide for the card — same rule as the AGC).
/// Takes the (staleness-gated) today-totals, not the state.
fn self_consumed_line(load_today_kwh: Option<f32>, solar_today_kwh: Option<f32>) -> String {
    match demo::self_consumed_pct(load_today_kwh, solar_today_kwh) {
        Some(v) if v >= 99.5 => format!("SELF-CONSUMED {:.0}%", v),
        Some(v) => format!("SELF-CONSUMED TODAY {:.0}%", v),
        None => "SELF-CONSUMED TODAY —%".to_string(),
    }
}

/// Generator state card lines (AGC `render_generator`).
fn gen_state_lines(running: bool, gen_kw: Option<f32>) -> (String, String) {
    if running {
        (
            format!("{} - CHARGING BATTERY", crow_kw(gen_kw)),
            String::new(),
        )
    } else {
        (format!("{} - STANDBY", crow_kw(gen_kw)), String::new())
    }
}

/// History chart paths in a 100x30 viewBox, 0..6 kW (AGC `render_history`:
/// battery SoC plotted on the kW axis as soc/100*6). Returns
/// (solar line, solar area, home line, battery line, solar legend,
/// home legend, battery legend).
fn history_paths(s: &m::SystemState) -> (String, String, String, String, String, String, String) {
    const W: f32 = 100.0;
    const H: f32 = 30.0;
    const MAX_KW: f32 = 6.0;
    let (solar, home, batt) = demo::history_curves(s);
    let x_of = |i: usize| -> f32 { i as f32 / 16.0 * W };
    let y_of = |kw: f32| -> f32 { (1.0 - kw.clamp(0.0, MAX_KW) / MAX_KW) * H };
    let solar_pts: Vec<(f32, f32)> = (0..17).map(|i| (x_of(i), y_of(solar[i]))).collect();
    let home_pts: Vec<(f32, f32)> = (0..17).map(|i| (x_of(i), y_of(home[i]))).collect();
    let batt_pts: Vec<(f32, f32)> = (0..17)
        .map(|i| (x_of(i), y_of(batt[i] / 100.0 * MAX_KW)))
        .collect();
    let s_leg = format!("SOLAR {}", crow_kwh(s.solar_today_kwh));
    let h_leg = format!("HOME {}", crow_kwh(s.load_today_kwh));
    let b_leg = format!("BATTERY {:.0}% TO {:.0}%", batt[0], batt[16]);
    (
        m::line_path(&solar_pts),
        m::area_path(&solar_pts, H),
        m::line_path(&home_pts),
        m::line_path(&batt_pts),
        s_leg,
        h_leg,
        b_leg,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pv(kw: f32, mppt: u8) -> Option<m::PvString> {
        Some(m::PvString {
            kw,
            volts: 400.0,
            amps: kw * 2.5,
            mppt,
        })
    }

    #[test]
    fn stale_readings_gate_to_none() {
        assert_eq!(live(Some(3.2f32), false), Some(3.2));
        assert_eq!(live(Some(3.2f32), true), None);
        assert_eq!(live(None::<f32>, false), None);
        // The dash is what the UI shows for a gated reading.
        assert_eq!(m::opt_or_dash(live(Some(3.2f32), true), m::fmt_kw), "—");
    }

    #[test]
    fn crow_formatting_is_uppercase_one_decimal_or_dash() {
        assert_eq!(crow_kw(Some(3.24)), "3.2 KW");
        assert_eq!(crow_kw(None), "— KW");
        assert_eq!(crow_kwh(Some(51.2)), "51.2 KWH");
        assert_eq!(crow_kwh(None), "— KWH");
        assert_eq!(crow_f1(Some(0.05)), "0.1");
        assert_eq!(crow_f1(None), "—");
    }

    #[test]
    fn mppt_totals_sum_per_tracker() {
        let strings = [pv(1.0, 1), pv(2.0, 1), pv(0.5, 2), None];
        assert_eq!(
            mppt_totals(&strings),
            ("PV1 3.0 KW".to_string(), "PV2 0.5 KW".to_string())
        );
        // No live string at all: honest dashes, not 0.0.
        assert_eq!(
            mppt_totals(&[None, None, None, None]),
            ("PV1 — KW".to_string(), "PV2 — KW".to_string())
        );
        // One tracker dark while the other produces: 0.0 is a real
        // reading for the dark tracker, not a dash.
        let one = [pv(1.0, 1), None, None, None];
        assert_eq!(mppt_totals(&one).1, "PV2 0.0 KW");
    }

    #[test]
    fn flow_direction_follows_generator_then_battery() {
        assert_eq!(flow_direction(Some(5.0), Some(2.0)), "GEN / BATTERY");
        assert_eq!(flow_direction(Some(0.0), Some(-1.5)), "BATTERY / HOME");
        assert_eq!(flow_direction(None, Some(1.5)), "SOLAR / BATTERY");
        assert_eq!(flow_direction(None, None), "SOLAR / BATTERY");
    }

    #[test]
    fn self_consumed_line_drops_today_at_100_percent() {
        assert_eq!(
            self_consumed_line(Some(10.0), Some(20.0)),
            "SELF-CONSUMED TODAY 50%"
        );
        assert_eq!(
            self_consumed_line(Some(20.0), Some(10.0)),
            "SELF-CONSUMED 100%"
        );
        assert_eq!(
            self_consumed_line(None, Some(10.0)),
            "SELF-CONSUMED TODAY —%"
        );
        assert_eq!(
            self_consumed_line(Some(10.0), None),
            "SELF-CONSUMED TODAY —%"
        );
    }

    #[test]
    fn generator_state_lines_are_honest() {
        assert_eq!(
            gen_state_lines(true, Some(4.26)),
            ("4.3 KW - CHARGING BATTERY".to_string(), String::new())
        );
        assert_eq!(
            gen_state_lines(false, Some(0.0)),
            ("0.0 KW - STANDBY".to_string(), String::new())
        );
        assert_eq!(
            gen_state_lines(false, None),
            ("— KW - STANDBY".to_string(), String::new())
        );
    }

    #[test]
    fn history_paths_have_legends_and_geometry() {
        let s = m::sample_state();
        let (solar, area, home, batt, s_leg, h_leg, b_leg) = history_paths(&s);
        assert!(solar.starts_with('M'), "solar line path: {solar}");
        assert!(area.contains('Z') || area.len() > solar.len());
        assert!(home.starts_with('M'));
        assert!(batt.starts_with('M'));
        assert!(s_leg.starts_with("SOLAR "), "{s_leg}");
        assert!(h_leg.starts_with("HOME "), "{h_leg}");
        assert!(b_leg.starts_with("BATTERY "), "{b_leg}");
        assert!(b_leg.contains("% TO "), "{b_leg}");
    }
}
