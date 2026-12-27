//! Split from `warp.rs` (Phase 2.2) — moved verbatim;
//! visibility widened to pub(crate) where siblings need it.

#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
use crate::lcars::{self, AlertMode, Palette};
use crate::sample::Sample;
use crate::View;
use egui::{Align2, Color32, Painter, Pos2, Rect, Vec2};

/// Top frame (site `.top-wrapper`): the left column in the theme's
/// structure gray (the first three nav buttons are drawn on it by
/// `draw_shell_nav`), and the information area on the right — app
/// heading + site name, four stat pills, the status table beside the
/// gauge bank, and the big PV NOW total. The nav buttons' fills are
/// the SDK default (light gray) for every button; only the active view
/// takes the accent fill.
pub fn draw_shell_top_frame(
    p: &Painter,
    origin: Pos2,
    s: f32,
    sample: &Sample,
    site_name: &str,
    pal: &Palette,
) {
    let m = Map { origin, s };
    // Left column + elbows, ONE continuous shape (site
    // `.top-display-left` + `.bar-elbow`): the top-left corner rounds
    // TOP_ELBOW_R (the top elbow, fully visible above the nav) and the
    // bottom-left corner rounds SEP_H (the bottom elbow, turning the
    // corner into the separator bar row). No black foot strip: the old
    // strip severed the bottom elbow from the column, so the elbow
    // read as a grey slab floating in black. The arc cuts are the
    // elbow curves — nothing covers any part of either one.
    let mut col_pts: Vec<Pos2> = vec![
        m.p(NAV_X + TOP_ELBOW_R, 8.0),
        m.p(NAV_X + NAV_W, 8.0),
        m.p(NAV_X + NAV_W, SEP_Y + SEP_H),
        m.p(NAV_X + SEP_H, SEP_Y + SEP_H),
    ];
    arc_pts(
        &mut col_pts,
        m.p(NAV_X + SEP_H, SEP_Y),
        SEP_H * s,
        std::f32::consts::PI / 2.0,
        std::f32::consts::PI,
    );
    col_pts.push(m.p(NAV_X, 8.0 + TOP_ELBOW_R));
    arc_pts(
        &mut col_pts,
        m.p(NAV_X + TOP_ELBOW_R, 8.0 + TOP_ELBOW_R),
        TOP_ELBOW_R * s,
        std::f32::consts::PI,
        3.0 * std::f32::consts::PI / 2.0,
    );
    path_fill(p, col_pts, pal.quaternary);
    text_bold(
        &p,
        m.p(CONTENT_X, 10.0),
        Align2::LEFT_TOP,
        "OPEN SOLAR PI",
        m.fs(15.0),
        pal.text_number,
    );
    text(
        &p,
        m.p(CONTENT_X, 28.0),
        Align2::LEFT_TOP,
        &site_name.to_uppercase(),
        m.fs(11.0),
        pal.text_dim,
    );

    let batt_dir = if sample.batt_w > 50.0 {
        "CHARGING"
    } else if sample.batt_w < -50.0 {
        "DISCHARGING"
    } else {
        "IDLE"
    };
    let gen_running = sample.generator_w > 50.0;
    let strings_online = sample
        .strings
        .iter()
        .filter(|(_, pw, _)| *pw > 50.0)
        .count();
    let n_str = sample.strings.len();

    // ---- Stat pills (SDK `.pill` — fully round, default light-gray
    // fill, black text; the quantities are told apart by their labels,
    // not by fill colour, as on the site) ----
    let pill_w = (CONTENT_W - 3.0 * lcars::GAP) / 4.0;
    let pv_str = fmt_w(sample.pv_w);
    let (pv_num, pv_unit) = split_w_str(&pv_str);
    stat_pill(
        &p,
        &m,
        CONTENT_X,
        pill_w,
        NAV_TOP_Y,
        pal.light_gray,
        "PV PRODUCTION",
        pv_num,
        pv_unit,
        &format!("{:.1} kWh today", sample.pv_today_kwh.unwrap_or(0.0)),
        pal,
    );
    let load_str = fmt_w(sample.load_w);
    let (load_num, load_unit) = split_w_str(&load_str);
    stat_pill(
        &p,
        &m,
        CONTENT_X + (pill_w + lcars::GAP),
        pill_w,
        NAV_TOP_Y,
        pal.light_gray,
        "HOME CONSUMPTION",
        load_num,
        load_unit,
        &format!("{:.1} kWh today", sample.load_today_kwh.unwrap_or(0.0)),
        pal,
    );
    stat_pill(
        &p,
        &m,
        CONTENT_X + 2.0 * (pill_w + lcars::GAP),
        pill_w,
        NAV_TOP_Y,
        pal.light_gray,
        "BATTERY",
        &format!("{:.0}", sample.soc),
        "%",
        &format!("{} · {}", batt_dir, fmt_w(sample.batt_w)),
        pal,
    );
    let gen_str = fmt_w(sample.generator_w);
    let (gen_num, gen_unit) = split_w_str(&gen_str);
    stat_pill(
        &p,
        &m,
        CONTENT_X + 3.0 * (pill_w + lcars::GAP),
        pill_w,
        NAV_TOP_Y,
        pal.light_gray,
        "GENERATOR",
        gen_num,
        gen_unit,
        if gen_running {
            "RUNNING"
        } else {
            "STANDBY · AUTO-START ARMED"
        },
        pal,
    );

    // ---- Status table (left) + gauge bank (right) ----
    let table_rows: [(&str, String, &str, Color32); 6] = [
        (
            "PV ARRAY",
            fmt_w(sample.pv_w),
            if sample.pv_w > 50.0 {
                "NOMINAL"
            } else {
                "IDLE"
            },
            pal.text_on_dark,
        ),
        (
            "BATTERY BANK",
            format!("{:.0}% · {:.1} V", sample.soc, sample.batt_v),
            batt_dir,
            pal.text_on_dark,
        ),
        (
            if sample.inv_name.contains("SUNON") {
                "SUNON 12 INVERTER"
            } else {
                "RX-12K INVERTER"
            },
            "97.2% EFF".to_string(),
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
        (
            "HOME LOAD",
            fmt_w(sample.load_w),
            "NOMINAL",
            pal.text_on_dark,
        ),
        (
            "GENERATOR",
            fmt_w(sample.generator_w),
            if gen_running { "RUNNING" } else { "STANDBY" },
            if gen_running {
                pal.text_on_dark
            } else {
                pal.text_dim
            },
        ),
        (
            "SOLAR STRINGS",
            if n_str == 0 {
                "—".to_string()
            } else {
                format!("{} / {}", strings_online, n_str)
            },
            if n_str == 0 {
                "NO DATA"
            } else if strings_online == n_str {
                "ONLINE"
            } else {
                "PARTIAL"
            },
            pal.text_on_dark,
        ),
    ];
    for (i, (label, value, state, state_color)) in table_rows.iter().enumerate() {
        status_row(
            &p,
            &m,
            CONTENT_X,
            544.0,
            110.0 + i as f32 * 17.0,
            &format!("{:02}", i + 1),
            label,
            value,
            state,
            *state_color,
            pal,
        );
    }
    text(
        &p,
        m.p(745.0, 110.0),
        Align2::LEFT_TOP,
        "OUTPUT",
        m.fs(11.0),
        pal.text_on_dark,
    );
    gauge_row(
        &p,
        &m,
        745.0,
        271.0,
        122.0,
        "SOLAR",
        (sample.pv_w / 17100.0) as f32,
        &fmt_w_short(sample.pv_w),
        lcars::accent(),
        pal,
    );
    gauge_row(
        &p,
        &m,
        745.0,
        271.0,
        140.0,
        "BATTERY",
        (sample.soc / 100.0) as f32,
        &format!("{:.0}%", sample.soc),
        lcars::blue(),
        pal,
    );
    gauge_row(
        &p,
        &m,
        745.0,
        271.0,
        158.0,
        "LOAD",
        (sample.load_w / 11400.0) as f32,
        &fmt_w_short(sample.load_w),
        lcars::orange_red(),
        pal,
    );
    gauge_row(
        &p,
        &m,
        745.0,
        271.0,
        176.0,
        "GEN",
        (sample.generator_w / 11400.0) as f32,
        &fmt_w_short(sample.generator_w),
        lcars::med_dark_blue(),
        pal,
    );
    // PV NOW — the live total, below the gauge bank.
    text(
        &p,
        m.p(880.0, 196.0),
        Align2::RIGHT_TOP,
        "PV NOW",
        m.fs(10.0),
        pal.text_dim,
    );
    text_bold(
        &p,
        m.p(CONTENT_R, 190.0),
        Align2::RIGHT_TOP,
        &fmt_w(sample.pv_w),
        m.fs(22.0),
        pal.text_number,
    );
}

/// The separator bar row dividing the top frame from the bottom frame
/// (site `.top-display-bottom`): five segmented bars (22 px, 8 px black
/// gaps) in the SDK's bar colours (bar-1 primary-gray, bar-2 ghost-gray,
/// bar-3 medium-dark gray, bar-4 light-gray, bar-5 medium-dark-gray).
/// The bar-elbow itself is NOT drawn here any more: it is part of the
/// left column shape in `draw_shell_top_frame` (one continuous shape,
/// so the elbow joins the frame instead of floating as a separate
/// slab). Bar-1 starts at x 204, not 196: a 16 px clear black gap from
/// the elbow's right edge, not the old 8 px near-touch in the same
/// #6d748c that read as one overlapping shape at the joint. The
/// current view's name sits right-aligned on the ghost-gray bar, black
/// on light, like an SDK button label. No diagonal piece: the old
/// footer elbow's outer arc started at 3π/4 and left a straight
/// diagonal chord where it met the bar — this elbow's arc runs the
/// full quarter, π/2 to π.
pub fn draw_shell_separator(p: &Painter, origin: Pos2, s: f32, label: &str, pal: &Palette) {
    let m = Map { origin, s };
    // Segmented bars (site `.bar-1`..`.bar-5`), 22 px tall, 8 px gaps.
    let bars: [(f32, f32, Color32); 5] = [
        (204.0, 88.0, pal.quaternary),
        (300.0, 216.0, pal.ghost_gray),
        (524.0, 96.0, pal.med_dark_gray),
        (628.0, 216.0, pal.light_gray),
        (852.0, 164.0, pal.med_dark_gray),
    ];
    for (x, w, c) in bars {
        p.rect_filled(m.r(x, 253.0, w, 22.0), 0.0, c);
    }
    // View label, right-aligned on the ghost-gray bar.
    text_bold(
        &p,
        Pos2::new(m.p(516.0, 0.0).x - 8.0 * s, m.p(0.0, 264.0).y),
        Align2::RIGHT_CENTER,
        label,
        m.fs(13.0),
        pal.text_on_light,
    );
}

/// Left nav, split across the two frames exactly as the site splits
/// its left column (site `.top-display-left` nav + `.left-frame`
/// buttons): three square sidebar buttons on the top frame's column —
/// below the top elbow, so the mirrored elbow pair (top elbow above the
/// nav, bottom elbow below it) stays fully visible — and three flatside
/// buttons on the bottom frame's column, between its own mirrored
/// elbow pair (top elbow above CONTROLS, bottom elbow below SETTINGS,
/// turning into the baseboard). All buttons take the SDK default fill
/// (light gray) with the orange-red side bar; only the active view
/// takes the accent fill, plus a toggle-tab line. Returns a navigation
/// target on click.
pub fn draw_shell_nav(
    p: &Painter,
    ui: &mut egui::Ui,
    origin: Pos2,
    s: f32,
    current: View,
    pal: &Palette,
) -> Option<View> {
    let m = Map { origin, s };
    let mut nav: Option<View> = None;
    let col: [(View, &str); 6] = [
        (View::WarpCore, "POWER FLOW"),
        (View::Energy, "ENERGY"),
        (View::Devices, "DEVICES"),
        (View::Controls, "CONTROLS"),
        (View::Alerts, "ALERTS"),
        (View::Settings, "SETTINGS"),
    ];
    // Bottom frame's left column: ONE continuous shape, mirroring the
    // top column. Top-left corner rounds BOT_ELBOW_R (the top elbow,
    // fully visible above CONTROLS) and the bottom-left corner rounds
    // BOT_ELBOW_R (the bottom elbow, turning the corner into the
    // baseboard). The old shape rounded only the top-left corner at
    // 80 px, and its arc cut straight across the CONTROLS button;
    // there was no bottom elbow at all. The arc cuts are the elbow
    // curves — nothing covers any part of either one.
    let mut frame_pts = vec![
        m.p(NAV_X + BOT_ELBOW_R, BOT_Y),
        m.p(NAV_X + NAV_W, BOT_Y),
        m.p(NAV_X + NAV_W, BOT_END),
        m.p(NAV_X + BOT_ELBOW_R, BOT_END),
    ];
    arc_pts(
        &mut frame_pts,
        m.p(NAV_X + BOT_ELBOW_R, BOT_END - BOT_ELBOW_R),
        BOT_ELBOW_R * s,
        std::f32::consts::PI / 2.0,
        std::f32::consts::PI,
    );
    frame_pts.push(m.p(NAV_X, BOT_Y + BOT_ELBOW_R));
    arc_pts(
        &mut frame_pts,
        m.p(NAV_X + BOT_ELBOW_R, BOT_Y + BOT_ELBOW_R),
        BOT_ELBOW_R * s,
        std::f32::consts::PI,
        3.0 * std::f32::consts::PI / 2.0,
    );
    path_fill(p, frame_pts, pal.quaternary);
    for (i, (target, label)) in col.iter().enumerate() {
        // Top frame holds buttons 0-2, bottom frame 3-5. All six are
        // 50 px (site `.sidebar-nav button`, min-height 2.25rem): the
        // top three start at NAV_TOP_Y, below the top elbow, and the
        // bottom three start at BOT_Y + BOT_ELBOW_R + GAP, between
        // the bottom column's two elbows — 58 px buttons leave no
        // room for two elbows in the 254 px column. All six are
        // square (`BtnShape::Sidebar`: the site rule has no
        // border-radius) — the rounded Flatside end overlapped the
        // elbow curves. The bottom three get a black separator line
        // in the gap below each button but the last, so each reads
        // as its own rectangle inside the column.
        let (y, h) = if i < 3 {
            (NAV_TOP_Y + i as f32 * (NAV_BTN_H + lcars::GAP), NAV_BTN_H)
        } else {
            (
                BOT_Y + BOT_ELBOW_R + lcars::GAP + (i - 3) as f32 * (NAV_BTN_H + lcars::GAP),
                NAV_BTN_H,
            )
        };
        let rect = m.r(NAV_X, y, NAV_W, h);
        let active = *target == current;
        // Active view is the accent fill; every inactive button is the
        // SDK default light-gray fill. No white outlines.
        let fill = if active { pal.primary } else { pal.light_gray };
        let shape = BtnShape::Sidebar;
        if shape_btn(
            p,
            ui,
            rect,
            fill,
            pal.brick,
            shape,
            label,
            m.fs(16.0),
            pal.text_on_light,
        ) {
            nav = Some(*target);
        }
        if i >= 3 && i < 5 {
            // Black separator line in the gap below this button, so
            // each bottom button reads as its own rectangle inside
            // the column.
            let sep = Rect::from_min_size(
                Pos2::new(rect.min.x, rect.max.y),
                Vec2::new(rect.width(), lcars::GAP * s),
            );
            p.rect_filled(sep, 0.0, Color32::BLACK);
        }
        if active {
            // Toggle-tab line along the flat top, full width — all
            // six buttons are square now.
            let line = Rect::from_min_size(
                Pos2::new(rect.min.x, rect.min.y),
                Vec2::new(rect.width(), 3.0 * s),
            );
            p.rect_filled(line, 0.0, pal.text_on_dark);
        }
    }
    // No filler slabs below the last button: the bottom elbow
    // occupies that space now, and the slabs showed no information.
    nav
}

/// Baseboard (site `.baseboard`): a straight structure-gray bar, square
/// ends, the real clock right-aligned and ONE alert pill. No leg, no
/// arc, no diagonal.
pub fn draw_shell_bottom(
    p: &Painter,
    origin: Pos2,
    s: f32,
    clock: &str,
    mode: AlertMode,
    pal: &Palette,
    now: f32,
) {
    let m = Map { origin, s };
    p.rect_filled(m.r(NAV_X, BASE_Y, 1008.0, BASE_H), 0.0, pal.quaternary);
    // Real clock, right-aligned.
    text_bold(
        &p,
        Pos2::new(m.p(880.0, 0.0).x, m.p(0.0, 566.0).y),
        Align2::RIGHT_CENTER,
        clock,
        m.fs(13.0),
        pal.text_number,
    );
    // One alert pill, pulsing while the mode is not nominal.
    let pill_rect = m.r(890.0, 556.0, 80.0, 20.0);
    let pill_rect = if mode == AlertMode::Green || lcars::reduced_motion() {
        pill_rect
    } else {
        scaled_rect(pill_rect, lcars::pulse_scale(now))
    };
    pill(p, pill_rect, mode.pill_color(pal));
    text_bold(
        &p,
        pill_rect.center(),
        Align2::CENTER_CENTER,
        mode.label(),
        m.fs(11.0),
        pal.text_on_light,
    );
}
