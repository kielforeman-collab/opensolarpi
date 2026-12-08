//! Bridge between compact fixed-size Rust telemetry/settings structs and Slint `AppWindow`.
//!
//! Enforces:
//! - PLAN.md §4 staleness rule: stale or unpolled domains render `"—"`, never frozen live numbers.
//! - PLAN.md §6 24-hour clock formatting (`HH:MM`, never AM/PM).
//! - PLAN.md §7 compile-time + live-link generator safety lock.

use crate::audio;
use crate::model::{MonitorState, GEN_LAST_RUN_SHAPE, NUM_PACKS, NUM_PV_STRINGS};
use crate::safety::{authorize_generator_command, evaluate_generator_lock, GeneratorCommand};
use crate::settings::{format_ipv4, IpDraftEditor, PersistentSettings};
use crate::{AppWindow, CurveCol, PackItem, StringItem, Theme};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

const LOAD_CURVE_COLS: usize = 144;
const GEN_CURVE_COLS: usize = 64;

fn interpolate_slice<const N: usize>(src: &[f32]) -> [f32; N] {
    let mut out = [0.0f32; N];
    if src.len() < 2 {
        return out;
    }
    for (i, slot) in out.iter_mut().enumerate() {
        let pos = (i as f32 / (N - 1) as f32) * (src.len() - 1) as f32;
        let idx = (pos as usize).min(src.len() - 2);
        let frac = pos - idx as f32;
        *slot = src[idx] + (src[idx + 1] - src[idx]) * frac;
    }
    out
}

/// Shared mutable controller behind Slint UI callbacks.
pub struct UiController<F: Fn(&PersistentSettings) + 'static> {
    pub settings: PersistentSettings,
    pub ip_draft: IpDraftEditor,
    pub on_persist: F,
}

impl<F: Fn(&PersistentSettings) + 'static> UiController<F> {
    pub fn new(settings: PersistentSettings, on_persist: F) -> Self {
        let ip_draft = IpDraftEditor::from_settings(&settings);
        Self {
            settings,
            ip_draft,
            on_persist,
        }
    }

    pub fn persist(&self) {
        (self.on_persist)(&self.settings);
    }
}

fn build_curve_model(values: &[f32]) -> ModelRc<CurveCol> {
    let mut cols = Vec::with_capacity(values.len());
    for (i, &y) in values.iter().enumerate() {
        let y_prev = if i == 0 { y } else { values[i - 1] };
        cols.push(CurveCol { y, y_prev });
    }
    ModelRc::new(VecModel::from(cols))
}

fn fmt_kw_2(watts: u32) -> SharedString {
    format!("{:.2}", watts as f32 / 1000.0).into()
}

fn fmt_deci_1(deci: u16) -> SharedString {
    format!("{}.{}", deci / 10, deci % 10).into()
}

fn fmt_duration_hm(minutes: u16) -> SharedString {
    let h = minutes / 60;
    let m = minutes % 60;
    if h == 0 {
        format!("{m} min").into()
    } else {
        format!("{h} h {m} min").into()
    }
}

/// Push persistent settings & draft IP keypad state into the Slint window.
pub fn sync_settings_to_ui(
    ui: &AppWindow,
    settings: &PersistentSettings,
    draft: &IpDraftEditor,
    active_dhcp_ip: [u8; 4],
    note_override: Option<&str>,
) {
    ui.set_light_mode(settings.light_theme);
    ui.global::<Theme>().set_light(settings.light_theme);
    ui.set_sound_on(settings.sound_on);

    ui.set_gen_start_soc(settings.gen.start_soc_pct as i32);
    ui.set_gen_stop_soc(settings.gen.stop_soc_pct as i32);
    ui.set_gen_min_run_hours(settings.gen.min_run_hours as i32);

    ui.set_dhcp_enabled(settings.dhcp_enabled);
    let ip_label = if settings.dhcp_enabled {
        format!("{} (DHCP)", format_ipv4(active_dhcp_ip))
    } else {
        format!("{} (static)", draft.fields[0])
    };
    ui.set_current_ip_text(ip_label.into());

    ui.set_ip_val(draft.fields[0].as_str().into());
    ui.set_mask_val(draft.fields[1].as_str().into());
    ui.set_gw_val(draft.fields[2].as_str().into());
    ui.set_dns_val(draft.fields[3].as_str().into());
    ui.set_ip_valid(draft.field_valid(0));
    ui.set_mask_valid(draft.field_valid(1));
    ui.set_gw_valid(draft.field_valid(2));
    ui.set_dns_valid(draft.field_valid(3));
    ui.set_active_field(draft.active_idx as i32);

    let note = note_override.unwrap_or(if settings.dhcp_enabled {
        "Static fields unlock when DHCP is off — tap a field, then type with the keypad."
    } else {
        "Tap any field, enter digits with the keypad, then press APPLY & SAVE."
    });
    ui.set_settings_note(note.into());
}

/// Push current `MonitorState` snapshot into the Slint window, enforcing the §4 staleness rule.
pub fn sync_telemetry_to_ui(ui: &AppWindow, state: &MonitorState, now_ms: u64) {
    let inv_stale = state.inverter_is_stale(now_ms);
    let packs_stale = state.packs_is_stale(now_ms);
    let any_stale = inv_stale || packs_stale;

    // Title bar: clock (24h), system status pill, CPU %, grid pylon
    if state.clock_valid {
        ui.set_clock_text(format!("{:02}:{:02}", state.clock_hour, state.clock_min).into());
    } else {
        ui.set_clock_text("--:--".into());
    }
    ui.set_system_stale(any_stale);
    ui.set_status_text(if any_stale {
        "STALE DATA".into()
    } else {
        "SYSTEM NOMINAL".into()
    });
    ui.set_cpu_pct(state.cpu_pct.min(100) as i32);
    ui.set_grid_present(!inv_stale && state.inverter.grid_present);

    // Generator safety lock (always evaluated from compile-time gate + live link + staleness)
    let lock = evaluate_generator_lock(state.modbus_link_live, inv_stale);
    ui.set_gen_controls_unlocked(lock.controls_unlocked());
    ui.set_gen_lock_status(lock.status_banner().into());

    // Ethernet link row
    let link_str = if state.network.link_up {
        format!("Ethernet · {} Mbps · Connected", state.network.speed_mbps)
    } else {
        "Ethernet · Link down".to_string()
    };
    ui.set_link_text(link_str.into());

    // Inverter, Solar, Home Load, Generator readings (show "—" when stale — PLAN.md §4!)
    if inv_stale {
        ui.set_pv_kw("—".into());
        ui.set_pv_today("—".into());
        ui.set_pv_today_num("—".into());
        ui.set_pv_peak_num("—".into());
        ui.set_pv_array_kwp("—".into());
        ui.set_pv_mppt_summary("No live inverter poll".into());

        ui.set_inv_mode("Link stale".into());
        ui.set_ac_volts("— V".into());
        ui.set_ac_freq("— Hz".into());
        ui.set_inv_temp("—°C".into());

        ui.set_load_kw("—".into());
        ui.set_load_today("—".into());
        ui.set_load_today_num("—".into());
        ui.set_load_peak("—".into());
        ui.set_load_peak_num("—".into());
        ui.set_load_peak_unit("kW".into());
        ui.set_load_avg_num("—".into());

        ui.set_gen_state("Stale".into());
        ui.set_gen_kw("—".into());
        ui.set_gen_volts("— V".into());
        ui.set_load_curve(ModelRc::new(VecModel::from(Vec::new())));
        ui.set_gen_curve(ModelRc::new(VecModel::from(Vec::new())));
        ui.set_load_end_y(0.0);

        let stale_strings: Vec<StringItem> = (0..NUM_PV_STRINGS)
            .map(|i| StringItem {
                index: i as i32,
                name: format!("String {}", i + 1).into(),
                kw_text: "— kW".into(),
                voltage_text: "— V".into(),
                current_text: "— A".into(),
                mppt_label: format!("MPPT {}", if i < 2 { 1 } else { 2 }).into(),
                bar_frac: 0.0,
            })
            .collect();
        ui.set_strings(ModelRc::new(VecModel::from(stale_strings.clone())));
        ui.set_strings_top(ModelRc::new(VecModel::from(stale_strings[0..2].to_vec())));
        ui.set_strings_bottom(ModelRc::new(VecModel::from(stale_strings[2..4].to_vec())));
    } else {
        let inv = &state.inverter;
        let pv_total_w = inv.total_pv_w();
        ui.set_pv_kw(fmt_kw_2(pv_total_w));
        let pv_today_num = fmt_deci_1(inv.pv_today_dkwh);
        ui.set_pv_today(format!("{pv_today_num} kWh").into());
        ui.set_pv_today_num(pv_today_num);
        ui.set_pv_peak_num(fmt_deci_1(inv.pv_peak_dkw));
        ui.set_pv_array_kwp(fmt_deci_1(inv.array_size_dkwp));
        ui.set_pv_mppt_summary("MPPT 1 + 2 active".into());

        ui.set_inv_mode(inv.mode.as_str().into());
        ui.set_ac_volts(format!("{} V", fmt_deci_1(inv.ac_out_dv)).into());
        ui.set_ac_freq(format!("{} Hz", fmt_deci_1(inv.ac_freq_dhz)).into());
        ui.set_inv_temp(format!("{}°C", inv.temp_c).into());

        let strings: Vec<StringItem> = inv
            .strings
            .iter()
            .enumerate()
            .map(|(i, s)| StringItem {
                index: i as i32,
                name: format!("String {}", i + 1).into(),
                kw_text: format!("{} kW", fmt_kw_2(s.power_w as u32)).into(),
                voltage_text: format!("{} V", s.voltage_v).into(),
                current_text: format!("{} A", fmt_deci_1(s.current_da)).into(),
                mppt_label: format!("MPPT {}", s.mppt_id).into(),
                bar_frac: (s.power_w as f32 / 2100.0).clamp(0.0, 1.0),
            })
            .collect();
        ui.set_strings(ModelRc::new(VecModel::from(strings.clone())));
        ui.set_strings_top(ModelRc::new(VecModel::from(strings[0..2].to_vec())));
        ui.set_strings_bottom(ModelRc::new(VecModel::from(strings[2..4].to_vec())));

        // Home load
        ui.set_load_kw(fmt_kw_2(inv.load_w as u32));
        let load_today_num = fmt_deci_1(inv.load_today_dkwh);
        ui.set_load_today(format!("{load_today_num} kWh").into());
        ui.set_load_today_num(load_today_num);
        let peak_num = fmt_deci_1(inv.load_peak_dkw);
        ui.set_load_peak(format!("{peak_num} kW").into());
        ui.set_load_peak_num(peak_num);
        let pk_h = (inv.load_peak_minute / 60) % 24;
        let pk_m = inv.load_peak_minute % 60;
        ui.set_load_peak_unit(format!("kW · {:02}:{:02}", pk_h, pk_m).into());
        ui.set_load_avg_num(format!("{:.2}", inv.load_avg_ckw as f32 / 100.0).into());

        let cols = state.load_history.normalized_columns::<LOAD_CURVE_COLS>(8000);
        let end_y = cols[LOAD_CURVE_COLS - 1];
        ui.set_load_curve(build_curve_model(&cols));
        ui.set_load_end_y(end_y);

        // Generator
        let gen = &state.generator;
        ui.set_gen_state(if gen.running { "Running" } else { "Standby" }.into());
        ui.set_gen_kw(fmt_kw_2(gen.output_w as u32));
        ui.set_gen_volts(format!("{} V", gen.voltage_v).into());
        ui.set_gen_last_run_days(gen.last_run_days_ago.to_string().into());
        ui.set_gen_last_run_ago(format!("Last run {} days ago", gen.last_run_days_ago).into());
        ui.set_gen_last_run_dur(fmt_duration_hm(gen.last_run_minutes));
        ui.set_gen_total_runtime(format!("{} h", gen.total_runtime_hours).into());
        ui.set_gen_starts_count(gen.total_starts.to_string().into());
        let gen_cols = interpolate_slice::<GEN_CURVE_COLS>(&GEN_LAST_RUN_SHAPE);
        ui.set_gen_curve(build_curve_model(&gen_cols));
    }

    // Battery bank & 10 packs
    if packs_stale {
        ui.set_soc_pct(0);
        ui.set_soc_text("—".into());
        ui.set_batt_kw_status("stale".into());
        ui.set_batt_live_v("— V".into());
        ui.set_batt_live_v_num("—".into());
        ui.set_batt_amps("—".into());
        ui.set_batt_rem_kwh("—".into());

        let stale_packs: Vec<PackItem> = (0..NUM_PACKS)
            .map(|i| PackItem {
                index: i as i32,
                label: format!("P{}", i + 1).into(),
                soc_pct: 0,
                soc_text: "—%".into(),
                voltage_text: "— V".into(),
                temp_text: "—°C".into(),
                cycles_text: "—".into(),
                health_text: "Stale".into(),
                dev_norm: 0.0,
                dev_state: -1,
            })
            .collect();
        ui.set_packs_left(ModelRc::new(VecModel::from(stale_packs[0..5].to_vec())));
        ui.set_packs_right(ModelRc::new(VecModel::from(stale_packs[5..10].to_vec())));
    } else {
        let inv = &state.inverter;
        ui.set_soc_pct(inv.bank_soc_pct.min(100) as i32);
        ui.set_soc_text(inv.bank_soc_pct.to_string().into());
        let sign = if inv.batt_power_w >= 0 { "+" } else { "-" };
        let verb = if inv.batt_power_w >= 0 {
            "charging"
        } else {
            "discharging"
        };
        ui.set_batt_kw_status(
            format!("{sign}{} kW {verb}", fmt_kw_2(inv.batt_power_w.unsigned_abs())).into(),
        );
        let live_v_num = fmt_deci_1(inv.batt_voltage_dv);
        ui.set_batt_live_v(format!("{live_v_num} V").into());
        ui.set_batt_live_v_num(live_v_num);
        let amp_sign = if inv.batt_current_a >= 0 { "+" } else { "" };
        ui.set_batt_amps(format!("{amp_sign}{}", inv.batt_current_a).into());
        ui.set_batt_rem_kwh(fmt_deci_1(inv.energy_remaining_dkwh()));

        let packs: Vec<PackItem> = state
            .packs
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let (dev_norm, dev_state) = p.voltage_deviation();
                PackItem {
                    index: i as i32,
                    label: format!("P{}", i + 1).into(),
                    soc_pct: p.soc_pct.min(100) as i32,
                    soc_text: format!("{}%", p.soc_pct).into(),
                    voltage_text: format!("{} V", fmt_deci_1(p.voltage_dv.max(0) as u16)).into(),
                    temp_text: format!("{}°C", p.temp_c).into(),
                    cycles_text: p.cycles.to_string().into(),
                    health_text: p.health_str().into(),
                    dev_norm,
                    dev_state,
                }
            })
            .collect();
        ui.set_packs_left(ModelRc::new(VecModel::from(packs[0..5].to_vec())));
        ui.set_packs_right(ModelRc::new(VecModel::from(packs[5..10].to_vec())));
    }
}

/// Bind all Slint callbacks to the controller & shared state.
pub fn wire_callbacks<F>(
    ui: &AppWindow,
    state: Arc<Mutex<MonitorState>>,
    controller: Rc<std::cell::RefCell<UiController<F>>>,
) where
    F: Fn(&PersistentSettings) + 'static,
{
    {
        let ctrl = Rc::clone(&controller);
        ui.on_button_chirp(move || {
            audio::play_chirp(ctrl.borrow().settings.sound_on);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&controller);
        ui.on_toggle_sound(move || {
            let mut c = ctrl.borrow_mut();
            c.settings.sound_on = !c.settings.sound_on;
            let on = c.settings.sound_on;
            c.persist();
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_sound_on(on);
            }
            if on {
                audio::play_chirp(true);
            }
        });
    }

    {
        let ctrl = Rc::clone(&controller);
        ui.on_toggle_theme(move || {
            let mut c = ctrl.borrow_mut();
            c.settings.light_theme = !c.settings.light_theme;
            c.persist();
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&controller);
        ui.on_gen_start_soc_changed(move |v| {
            let mut c = ctrl.borrow_mut();
            c.settings.gen.set_start_soc(v.clamp(0, 100) as u8);
            let gen = c.settings.gen;
            c.persist();
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_gen_start_soc(gen.start_soc_pct as i32);
                ui.set_gen_stop_soc(gen.stop_soc_pct as i32);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&controller);
        ui.on_gen_stop_soc_changed(move |v| {
            let mut c = ctrl.borrow_mut();
            c.settings.gen.set_stop_soc(v.clamp(0, 100) as u8);
            let gen = c.settings.gen;
            c.persist();
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_gen_start_soc(gen.start_soc_pct as i32);
                ui.set_gen_stop_soc(gen.stop_soc_pct as i32);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&controller);
        ui.on_gen_min_run_changed(move |v| {
            let mut c = ctrl.borrow_mut();
            c.settings.gen.set_min_run_hours(v.clamp(1, 4) as u8);
            let hours = c.settings.gen.min_run_hours;
            c.persist();
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_gen_min_run_hours(hours as i32);
            }
        });
    }

    // Manual Start / Stop: gated by compile-time + live-link safety lock (PLAN.md §7).
    {
        let st = Arc::clone(&state);
        ui.on_gen_request_start(move || {
            let guard = st.lock().unwrap();
            let _ = authorize_generator_command(GeneratorCommand::Start, guard.modbus_link_live, false);
        });
    }
    {
        let st = Arc::clone(&state);
        ui.on_gen_request_stop(move || {
            let guard = st.lock().unwrap();
            let _ = authorize_generator_command(GeneratorCommand::Stop, guard.modbus_link_live, false);
        });
    }

    // Settings: DHCP toggle
    {
        let ui_weak = ui.as_weak();
        let st = Arc::clone(&state);
        let ctrl = Rc::clone(&controller);
        ui.on_toggle_dhcp(move || {
            let mut c = ctrl.borrow_mut();
            c.settings.dhcp_enabled = !c.settings.dhcp_enabled;
            if !c.settings.dhcp_enabled {
                c.ip_draft.active_idx = 0;
            }
            c.persist();
            let active_ip = st.lock().unwrap().network.active_ip;
            if let Some(ui) = ui_weak.upgrade() {
                sync_settings_to_ui(&ui, &c.settings, &c.ip_draft, active_ip, None);
            }
        });
    }

    // Settings: select static IP field
    {
        let ui_weak = ui.as_weak();
        let st = Arc::clone(&state);
        let ctrl = Rc::clone(&controller);
        ui.on_select_ip_field(move |idx| {
            let mut c = ctrl.borrow_mut();
            if !c.settings.dhcp_enabled {
                c.ip_draft.active_idx = (idx.clamp(0, 3)) as usize;
                let active_ip = st.lock().unwrap().network.active_ip;
                if let Some(ui) = ui_weak.upgrade() {
                    sync_settings_to_ui(&ui, &c.settings, &c.ip_draft, active_ip, None);
                }
            }
        });
    }

    // Settings: on-screen numeric keypad
    {
        let ui_weak = ui.as_weak();
        let st = Arc::clone(&state);
        let ctrl = Rc::clone(&controller);
        ui.on_keypad_press(move |key| {
            let mut c = ctrl.borrow_mut();
            if c.settings.dhcp_enabled {
                return;
            }
            let note = if key == "apply" {
                let mut next = c.settings;
                match c.ip_draft.apply_to(&mut next) {
                    Ok(()) => {
                        c.settings = next;
                        c.persist();
                        Some("Static Ethernet settings validated and saved.")
                    }
                    Err(msg) => Some(msg),
                }
            } else {
                c.ip_draft.press(key.as_str());
                None
            };
            let active_ip = st.lock().unwrap().network.active_ip;
            if let Some(ui) = ui_weak.upgrade() {
                sync_settings_to_ui(&ui, &c.settings, &c.ip_draft, active_ip, note);
            }
        });
    }
}
