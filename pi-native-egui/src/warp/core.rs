//! Split from `warp.rs` (Phase 2.2) — moved verbatim;
//! visibility widened to pub(crate) where siblings need it.

#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
use crate::lcars::{self, AlertMode, Palette};
use crate::sample::Sample;
use crate::View;
use egui::{Align2, Color32, Pos2};

/// Draw the power-flow main screen into the whole central panel.
/// The LCARS-26 SDK site layout (picard.html), in the 1024x600 design
/// space: a top frame (information — stat pills, status table, gauge
/// bank), an elbow bar row dividing top from bottom, and a bottom frame
/// holding the main power distribution as a tight four-node overview —
/// solar array (single node) at the right, battery bank (single node)
/// at centre, RX-12K inverter to its right, generator and home load
/// — with the subsystems summary on the right. Per-string, per-pack and
/// inverter detail live one tap away on Devices; the output chart and
/// today's stats live on Energy. No salmon enclosure round the
/// schematic: the bottom frame IS the container. Returns a navigation
/// target when a left-column button is clicked. The frame (top frame,
/// nav, separator, baseboard) is the shared shell.
pub fn draw_warp_core(
    ui: &mut egui::Ui,
    sample: &Sample,
    site_name: &str,
    clock: &str,
    pal: &Palette,
    mode: AlertMode,
) -> Option<View> {
    let avail = ui.available_rect_before_wrap();
    let (origin, s) = shell_scale(avail);
    let m = Map { origin, s };
    let p = ui.painter().clone();
    let now = ui.input(|i| i.time) as f32;

    // Background: black.
    p.rect_filled(avail, 0.0, lcars::BLACK);

    // ---- Shared shell ----
    draw_shell_top_frame(&p, origin, s, sample, site_name, pal);
    let nav = draw_shell_nav(&p, ui, origin, s, View::WarpCore, pal);
    draw_shell_separator(&p, origin, s, "POWER FLOW", pal);
    draw_shell_bottom(&p, origin, s, clock, mode, pal, now);

    // Bottom frame: x 196..1016, y 286..540 (design space).
    let batt_dir = if sample.batt_w > 50.0 {
        "CHARGING"
    } else if sample.batt_w < -50.0 {
        "DISCHARGING"
    } else {
        "IDLE"
    };
    let gen_running = sample.generator_w > 50.0;
    let n_str = sample.strings.len();

    // ---- Bottom frame: bar-runner (site `.bar-runner`, bars 6-10) ----
    let runner: [(f32, f32, Color32); 5] = [
        (196.0, 96.0, pal.quaternary),
        (300.0, 216.0, pal.ghost_gray),
        (524.0, 96.0, pal.med_dark_gray),
        (628.0, 325.0, pal.quaternary),
        (961.0, 55.0, pal.med_dark_gray),
    ];
    for (x, w, c) in runner {
        p.rect_filled(m.r(x, BOT_Y, w, 22.0), 0.0, c);
    }

    // ---- Solar node (single): total PV only. Per-string MPPT detail
    // lives one tap away on Devices, not on the overview. Upper left:
    // power flows left to right — solar and the generator are the
    // inputs, the inverter is centre, the battery is lower right.
    let solar_rect = m.r(196.0, 316.0, 204.0, 76.0);
    p.rect_filled(solar_rect, 0.0, pal.dark);
    text(
        &p,
        Pos2::new(solar_rect.min.x + 8.0 * s, solar_rect.min.y + 5.0 * s),
        Align2::LEFT_TOP,
        "SOLAR ARRAY",
        m.fs(11.0),
        pal.text_on_dark,
    );
    text_bold(
        &p,
        Pos2::new(solar_rect.min.x + 8.0 * s, solar_rect.min.y + 18.0 * s),
        Align2::LEFT_TOP,
        &fmt_w(sample.pv_w),
        m.fs(22.0),
        pal.text_number,
    );
    text(
        &p,
        Pos2::new(solar_rect.min.x + 8.0 * s, solar_rect.max.y - 3.0 * s),
        Align2::LEFT_BOTTOM,
        &if n_str > 0 {
            format!("{} MPPT strings", n_str)
        } else {
            "NO STRING DATA".to_string()
        },
        m.fs(9.0),
        pal.text_dim,
    );
    // Flow: solar -> inverter, left to right into the inverter head
    // pill. Dashes march right (+1) while the array produces.
    flow_pipe(
        &p,
        m.p(400.0, 0.0).x,
        m.p(480.0, 0.0).x,
        m.p(0.0, 340.0).y,
        1.0,
        sample.pv_w,
        17100.0,
        now,
        s,
        lcars::bright_blue(),
    );

    // ---- Battery bank node (single): the 10-pack rack lives on
    // Devices; the overview shows the bank as one node. Lower right.
    let bank_online = sample.batt_v > 1.0;
    // Battery bank — bottom-justified with the generator and home load:
    // all three blocks share the same bottom edge (y 540 in design space).
    let bank_rect = m.r(780.0, 430.0, 236.0, 110.0);
    p.rect_filled(bank_rect, 0.0, pal.dark);
    text(
        &p,
        Pos2::new(bank_rect.min.x + 8.0 * s, bank_rect.min.y + 5.0 * s),
        Align2::LEFT_TOP,
        "BATTERY BANK",
        m.fs(11.0),
        pal.text_on_dark,
    );
    text_bold(
        &p,
        Pos2::new(bank_rect.min.x + 8.0 * s, bank_rect.min.y + 18.0 * s),
        Align2::LEFT_TOP,
        &format!("{:.0}%", sample.soc),
        m.fs(22.0),
        pal.text_number,
    );
    text(
        &p,
        Pos2::new(bank_rect.min.x + 8.0 * s, bank_rect.min.y + 48.0 * s),
        Align2::LEFT_TOP,
        &if !sample.packs.is_empty() {
            format!(
                "RX-LFP48100 × {} · {:.1} V",
                sample.packs.len(),
                sample.batt_v
            )
        } else if bank_online {
            format!("{:.1} V", sample.batt_v)
        } else {
            "NO BATTERY DATA".to_string()
        },
        m.fs(10.0),
        pal.text_on_dark,
    );
    text(
        &p,
        Pos2::new(bank_rect.min.x + 8.0 * s, bank_rect.max.y - 3.0 * s),
        Align2::LEFT_BOTTOM,
        &if !bank_online {
            "OFFLINE".to_string()
        } else {
            format!(
                "{:.1} kWh available · {}",
                sample.batt_remaining_kwh.unwrap_or(0.0),
                batt_dir
            )
        },
        m.fs(9.0),
        pal.text_dim,
    );

    // ---- Inverter node (minimal): model + live throughput only. The
    // readings table, manual limits and LEDs live on Devices. Centre
    // of the diagram.
    let inv_x = 480.0;
    let inv_w = 140.0;
    let head = m.r(inv_x, 330.0, inv_w, 20.0);
    pill(&p, head, pal.blue);
    text_bold(
        &p,
        Pos2::new(head.max.x - 8.0 * s, head.max.y - 4.0 * s),
        Align2::RIGHT_BOTTOM,
        &short_model(&sample.inv_name),
        m.fs(13.0),
        pal.text_on_light,
    );
    text(
        &p,
        m.p(inv_x, 354.0),
        Align2::LEFT_TOP,
        if sample.inv_name.contains("RX-12K") {
            "SPLIT-PHASE HYBRID"
        } else {
            "HYBRID INVERTER"
        },
        m.fs(9.0),
        pal.text_on_dark,
    );
    let mut iy = 370.0;
    for (label, value) in [
        ("PV", fmt_w(sample.pv_w)),
        ("LOAD", format!("{:.0}%", sample.load_pct)),
    ] {
        text(
            &p,
            m.p(inv_x, iy),
            Align2::LEFT_TOP,
            label,
            m.fs(10.0),
            pal.text_on_dark,
        );
        text_bold(
            &p,
            m.p(inv_x + inv_w, iy),
            Align2::RIGHT_TOP,
            &value,
            m.fs(10.0),
            pal.text_number,
        );
        iy += 12.0;
    }
    let mode_short = sample
        .mode
        .split(" (")
        .next()
        .unwrap_or(sample.mode.as_str());
    text(
        &p,
        m.p(inv_x, iy),
        Align2::LEFT_TOP,
        "MODE",
        m.fs(10.0),
        pal.text_on_dark,
    );
    text_bold(
        &p,
        m.p(inv_x + inv_w, iy),
        Align2::RIGHT_TOP,
        mode_short,
        m.fs(10.0),
        pal.text_number,
    );

    // Flow: inverter <-> battery bank, left to right. Charging flows
    // right, into the bank (+1); discharging flows left, back out
    // toward the inverter and loads (-1). The bank is bottom-justified
    // at y 430..540, so the pipe enters its left edge mid-bank at y 460.
    let batt_dir_flow = if sample.batt_w > 50.0 { 1.0 } else { -1.0 };
    flow_pipe(
        &p,
        m.p(620.0, 0.0).x,
        m.p(780.0, 0.0).x,
        m.p(0.0, 460.0).y,
        batt_dir_flow,
        sample.batt_w.abs(),
        10_000.0,
        now,
        s,
        lcars::blue(),
    );

    // ---- Generator node (lower left, under the solar array: it is
    // an input alongside solar, feeding up into the inverter's bottom
    // edge) ----
    let gen_rect = m.r(196.0, 464.0, 204.0, 76.0);
    p.rect_filled(gen_rect, 0.0, pal.dark);
    text(
        &p,
        Pos2::new(gen_rect.min.x + 6.0 * s, gen_rect.min.y + 4.0 * s),
        Align2::LEFT_TOP,
        "GENERATOR",
        m.fs(10.0),
        pal.text_on_dark,
    );
    text_bold(
        &p,
        Pos2::new(gen_rect.min.x + 6.0 * s, gen_rect.min.y + 13.0 * s),
        Align2::LEFT_TOP,
        &fmt_w(sample.generator_w),
        m.fs(18.0),
        pal.text_number,
    );
    text(
        &p,
        Pos2::new(gen_rect.min.x + 6.0 * s, gen_rect.max.y - 2.0 * s),
        Align2::LEFT_BOTTOM,
        if gen_running {
            "RUNNING"
        } else {
            "STANDBY · AGS ARMED"
        },
        m.fs(9.0),
        pal.text_dim,
    );
    // Flow: generator -> inverter, up out of the generator's top
    // edge, then right along y 410 and up into the inverter's bottom
    // edge. Dashes march in the flow direction while it runs; dim
    // and still while on standby.
    let gen_cx = 196.0 + 204.0 / 2.0; // centre of the generator node
    flow_pipe_v(
        &p,
        m.p(0.0, 410.0).y,
        m.p(0.0, 464.0).y,
        m.p(gen_cx, 0.0).x,
        -1.0,
        sample.generator_w,
        11400.0,
        now,
        s,
        lcars::med_dark_blue(),
    );
    flow_pipe(
        &p,
        m.p(gen_cx, 0.0).x,
        m.p(550.0, 0.0).x,
        m.p(0.0, 410.0).y,
        1.0,
        sample.generator_w,
        11400.0,
        now,
        s,
        lcars::med_dark_blue(),
    );
    flow_pipe_v(
        &p,
        m.p(0.0, 394.0).y,
        m.p(0.0, 410.0).y,
        m.p(550.0, 0.0).x,
        -1.0,
        sample.generator_w,
        11400.0,
        now,
        s,
        lcars::med_dark_blue(),
    );

    // ---- Home load node (below-right of the inverter, clear of the
    // battery node) ----
    let load_rect = m.r(650.0, 484.0, 120.0, 56.0);
    p.rect_filled(load_rect, 0.0, pal.dark);
    text(
        &p,
        Pos2::new(load_rect.min.x + 6.0 * s, load_rect.min.y + 4.0 * s),
        Align2::LEFT_TOP,
        "HOME LOAD",
        m.fs(10.0),
        pal.text_on_dark,
    );
    text_bold(
        &p,
        Pos2::new(load_rect.min.x + 6.0 * s, load_rect.min.y + 13.0 * s),
        Align2::LEFT_TOP,
        &fmt_w(sample.load_w),
        m.fs(18.0),
        pal.text_number,
    );
    text(
        &p,
        Pos2::new(load_rect.min.x + 6.0 * s, load_rect.max.y - 2.0 * s),
        Align2::LEFT_BOTTOM,
        &format!("{:.0}% OF 11.4 kW", sample.load_pct),
        m.fs(9.0),
        pal.text_dim,
    );
    // Flow: inverter -> home load (drop from the inverter's bottom,
    // then the bus right into the load node). Dashes march down, then
    // right (+1).
    flow_pipe_v(
        &p,
        m.p(0.0, 410.0).y,
        m.p(0.0, 512.0).y,
        m.p(590.0, 0.0).x,
        1.0,
        sample.load_w,
        11400.0,
        now,
        s,
        lcars::orange_red(),
    );
    flow_pipe(
        &p,
        m.p(590.0, 0.0).x,
        m.p(650.0, 0.0).x,
        m.p(0.0, 512.0).y,
        1.0,
        sample.load_w,
        11400.0,
        now,
        s,
        lcars::orange_red(),
    );

    // ---- Subsystems summary (right column, above the battery
    // bank) ----
    text(
        &p,
        m.p(780.0, 316.0),
        Align2::LEFT_TOP,
        "SUBSYSTEMS",
        m.fs(13.0),
        pal.text_on_dark,
    );
    text_bold(
        &p,
        m.p(1016.0, 316.0),
        Align2::RIGHT_TOP,
        if sample.fault { "FAULT" } else { "ALL NOMINAL" },
        m.fs(11.0),
        if sample.fault {
            lcars::orange_red()
        } else {
            pal.sky
        },
    );
    let subs: [(&str, Color32, &str, String, &str, Color32); 4] = [
        (
            "A",
            pal.primary,
            "PV ARRAY",
            format!("Strings 1–{} · {}", n_str, fmt_w(sample.pv_w)),
            "ONLINE",
            pal.text_on_dark,
        ),
        (
            "B",
            pal.tertiary,
            "STORAGE",
            format!(
                "{:.1} kWh available",
                sample.batt_remaining_kwh.unwrap_or(0.0)
            ),
            batt_dir,
            pal.text_on_dark,
        ),
        (
            "C",
            pal.sky,
            "GENERATOR",
            "Auto-start armed".to_string(),
            if gen_running { "RUNNING" } else { "STANDBY" },
            if gen_running {
                pal.text_on_dark
            } else {
                pal.text_dim
            },
        ),
        (
            "D",
            pal.brick,
            if sample.inv_name.contains("SUNON") {
                "SUNON 12 INVERTER"
            } else {
                "RX-12K INVERTER"
            },
            "11.4 kW max".to_string(),
            if sample.inv_online {
                "ONLINE"
            } else {
                "OFFLINE"
            },
            if sample.inv_online {
                pal.text_on_dark
            } else {
                lcars::orange_red()
            },
        ),
    ];
    for (i, (badge, badge_color, name, detail, state, state_color)) in subs.iter().enumerate() {
        subsystem_row(
            &p,
            &m,
            780.0,
            236.0,
            334.0 + i as f32 * 24.0,
            badge,
            *badge_color,
            name,
            detail,
            state,
            *state_color,
            pal,
        );
    }

    nav
}
