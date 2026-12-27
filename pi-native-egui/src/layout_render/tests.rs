//! Split out of `layout_render.rs` — moved verbatim.

use super::lists::status_row_center;
use super::lists::trapezoid_strips;
use super::power_flow::enforce_vertical_gaps;
use super::power_flow::flow_anim_offset;
use super::power_flow::inverter_spec_lines;
use super::power_flow::node_box_height;
use super::power_flow::wrap_spec_lines;
use super::power_flow::PACK_STRIP_H;
use super::shapes::elbow_pieces;
use super::text::fit_to_width;
use super::text::CHAR_W;
use super::theme::theme_id_for_label;
use crate::layout;
use crate::layout::PowerFlowNodeKind;
use egui::Color32;
use egui::Pos2;
use egui::Rect;
use egui::Vec2;

/// Point-in-polygon (ray casting) for the elbow-piece tests.
fn contains(poly: &[Pos2], pt: Pos2) -> bool {
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[j]);
        if (a.y > pt.y) != (b.y > pt.y) {
            let x = a.x + (pt.y - a.y) * (b.x - a.x) / (b.y - a.y);
            if pt.x < x {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

fn in_any(pieces: &[Vec<Pos2>], pt: Pos2) -> bool {
    pieces.iter().any(|p| contains(p, pt))
}

/// Point-in-triangle (inclusive of edges), for the tessellation tests.
fn in_tri(p: Pos2, a: Pos2, b: Pos2, c: Pos2) -> bool {
    let s = |p1: Pos2, p2: Pos2, p3: Pos2| {
        (p1.x - p3.x) * (p2.y - p3.y) - (p2.x - p3.x) * (p1.y - p3.y)
    };
    let (d1, d2, d3) = (s(p, a, b), s(p, b, c), s(p, c, a));
    let neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
    let pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
    !(neg && pos)
}

#[test]
fn stacked_nodes_keep_a_grid_gap() {
    // Shipped Power Flow geometry (s=1): the solar box is tall
    // (4 string bars) and its y=0.22 anchor clamps it to the top
    // of the diagram, leaving ~3 px to the generator below.
    let bounds = Rect::from_min_size(Pos2::new(172.0, 50.0), Vec2::new(852.0, 344.0));
    let mut rects = vec![
        Rect::from_min_size(Pos2::new(193.0, 52.0), Vec2::new(230.0, 172.0)),
        Rect::from_min_size(Pos2::new(193.0, 227.0), Vec2::new(230.0, 114.0)),
    ];
    assert!((rects[1].min.y - rects[0].max.y - 3.0).abs() < 0.01);
    enforce_vertical_gaps(&mut rects, bounds, 6.0, 2.0);
    assert!((rects[1].min.y - rects[0].max.y - 6.0).abs() < 0.01);
    // Solar unmoved (generator had room below); both still
    // inside the diagram.
    assert!((rects[0].min.y - 52.0).abs() < 0.01);
    assert!(rects[1].max.y <= bounds.max.y - 2.0);
    // The real Power Flow has a third box (the inverter) sitting
    // between them in y order but in another column — an
    // adjacent-only pass silently did nothing there. The gap
    // must still be enforced with it present.
    let mut with_inverter = vec![
        Rect::from_min_size(Pos2::new(193.0, 52.0), Vec2::new(230.0, 172.0)),
        Rect::from_min_size(Pos2::new(193.0, 227.0), Vec2::new(230.0, 114.0)),
        Rect::from_min_size(Pos2::new(482.8, 106.8), Vec2::new(230.0, 196.0)),
    ];
    enforce_vertical_gaps(&mut with_inverter, bounds, 6.0, 2.0);
    assert!((with_inverter[1].min.y - with_inverter[0].max.y - 6.0).abs() < 0.01);
    assert!((with_inverter[2].min.y - 106.8).abs() < 0.01);
    // Boxes in different columns are left alone.
    let mut apart = vec![
        Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(100.0, 100.0)),
        Rect::from_min_size(Pos2::new(200.0, 50.0), Vec2::new(100.0, 100.0)),
    ];
    enforce_vertical_gaps(&mut apart, bounds, 6.0, 2.0);
    assert_eq!(apart[1].min.y, 50.0);
}

#[test]
fn elbow_pieces_cover_the_elbow_but_not_the_notch() {
    // Shipped elbow geometry: bar 28, pillar 88, outer 44, inner 22.
    let rect = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(166.0, 94.0));
    let pieces = elbow_pieces(rect, layout::ElbowCorner::TopLeft, 28.0, 88.0, 44.0, 22.0);
    assert_eq!(pieces.len(), 3);
    // Bar and pillar interiors are covered.
    assert!(in_any(&pieces, Pos2::new(120.0, 14.0)));
    assert!(in_any(&pieces, Pos2::new(44.0, 60.0)));
    // The inner corner is curved, not a diagonal: the notch point
    // the old fan fill covered (120, 45) must be in no piece...
    assert!(!in_any(&pieces, Pos2::new(120.0, 45.0)));
    // ...while a point just outside the inner arc, in the corner
    // square, is part of the fillet lens.
    assert!(in_any(&pieces, Pos2::new(90.0, 30.0)));
    // The rounded outer corner cuts the top-left square: the bar
    // is on the arc-centre side, so (10, 5) is cut away while
    // (30, 10) is inside the bar.
    assert!(!in_any(&pieces, Pos2::new(10.0, 5.0)));
    assert!(in_any(&pieces, Pos2::new(30.0, 10.0)));
    // Mirrored corner: same claims, mirrored in x.
    let mirrored = elbow_pieces(rect, layout::ElbowCorner::TopRight, 28.0, 88.0, 44.0, 22.0);
    assert!(!in_any(&mirrored, Pos2::new(46.0, 45.0)));
    assert!(in_any(&mirrored, Pos2::new(76.0, 30.0)));
    assert!(in_any(&mirrored, Pos2::new(46.0, 14.0)));
    // The outer arc must run the full 90° into the pillar's
    // edge: the sliver between the clipped arc and the full arc
    // (e.g. (1, 30) / (0, 36) — inside the old plain-rect
    // pillar, outside the true two-arc shape) stays empty, or
    // the elbow kinks where the arc meets the bar's edge. Same
    // claim, mirrored, for every corner.
    assert!(!in_any(&pieces, Pos2::new(1.0, 30.0)));
    assert!(!in_any(&pieces, Pos2::new(0.0, 36.0)));
    assert!(in_any(&pieces, Pos2::new(1.0, 40.0)));
    assert!(!in_any(&mirrored, Pos2::new(165.0, 30.0)));
    assert!(!in_any(&mirrored, Pos2::new(166.0, 36.0)));
    let bottom = elbow_pieces(
        rect,
        layout::ElbowCorner::BottomLeft,
        28.0,
        88.0,
        44.0,
        22.0,
    );
    assert!(!in_any(&bottom, Pos2::new(1.0, 64.0)));
    assert!(!in_any(&bottom, Pos2::new(0.0, 58.0)));
    assert!(in_any(&bottom, Pos2::new(1.0, 54.0)));
    // Bottom inner corner: same curvature claims, mirrored in y.
    assert!(!in_any(&bottom, Pos2::new(120.0, 49.0)));
    assert!(in_any(&bottom, Pos2::new(90.0, 64.0)));
    let bottom_right = elbow_pieces(
        rect,
        layout::ElbowCorner::BottomRight,
        28.0,
        88.0,
        44.0,
        22.0,
    );
    assert!(!in_any(&bottom_right, Pos2::new(165.0, 64.0)));
    assert!(!in_any(&bottom_right, Pos2::new(166.0, 58.0)));
    assert!(!in_any(&bottom_right, Pos2::new(46.0, 49.0)));
    assert!(in_any(&bottom_right, Pos2::new(76.0, 64.0)));
}

#[test]
fn status_rows_stay_inside_a_short_box() {
    // The Devices detail panel: 3 rows in a 2-row-high box.
    let body_h = 64.0;
    let n = 3;
    for i in 0..n {
        let c = status_row_center(0.0, body_h, n, i);
        // A 16 px line centred on the row centre stays inside.
        assert!(c - 8.0 >= 0.0);
        assert!(c + 8.0 <= body_h);
    }
    assert!((status_row_center(0.0, 64.0, 3, 2) - 53.3333).abs() < 0.01);
}

#[test]
fn flow_offset_decreases_with_time() {
    // Duration 1 s, period 12 px: t=0 → 0, t=0.25 → 9, t=0.5 → 6.
    assert!((flow_anim_offset(0.0, 1.0, 12.0) - 0.0).abs() < 1e-6);
    assert!((flow_anim_offset(0.25, 1.0, 12.0) - 9.0).abs() < 1e-6);
    assert!((flow_anim_offset(0.5, 1.0, 12.0) - 6.0).abs() < 1e-6);
    assert!((flow_anim_offset(1.0, 1.0, 12.0) - 0.0).abs() < 1e-6);
}

#[test]
fn theme_labels_map_to_ids() {
    for (label, id) in [
        ("Picard", "picard"),
        ("Classic", "classic"),
        ("Nemesis Blue", "nemesis-blue"),
        ("Lower Decks", "lower-decks"),
        ("Lower Decks PADD", "lower-decks-padd"),
        ("Voyager", "voyager"),
    ] {
        assert_eq!(theme_id_for_label(label), Some(id));
    }
    assert_eq!(theme_id_for_label("Red Alert"), None);
    assert_eq!(theme_id_for_label(""), None);
}

#[test]
fn fit_to_width_shrinks_only_when_needed() {
    // "28.4 kWh" at 36 px measured ~179 px, panel allows ~150.
    assert!((fit_to_width(36.0, 178.6, 149.6, 10.0) - 30.16).abs() < 0.05);
    assert_eq!(fit_to_width(36.0, 100.0, 149.6, 10.0), 36.0);
    assert_eq!(fit_to_width(36.0, 0.0, 149.6, 10.0), 36.0);
    assert_eq!(fit_to_width(12.0, 500.0, 100.0, 10.0), 10.0);
}

#[test]
fn battery_node_grows_for_pack_gauges() {
    let plain = node_box_height(PowerFlowNodeKind::Battery, 0, 30.0, 14.0, 0, 0, 1.0);
    let with_packs = node_box_height(PowerFlowNodeKind::Battery, 0, 30.0, 14.0, 0, 10, 1.0);
    assert!((with_packs - plain - PACK_STRIP_H).abs() < 1e-6);
    // Other kinds ignore the pack count.
    let solar = node_box_height(PowerFlowNodeKind::Solar, 0, 30.0, 14.0, 0, 10, 1.0);
    let solar_plain = node_box_height(PowerFlowNodeKind::Solar, 0, 30.0, 14.0, 0, 0, 1.0);
    assert!((solar - solar_plain).abs() < 1e-6);
}

#[test]
fn node_box_height_covers_drawn_content_at_any_scale() {
    // Regression: the height used unscaled design constants while
    // the draw code laid the contents out scaled, so at s > 1 the
    // solar string bars spilled out the bottom of the box, the
    // generator's value ran into its state line, and the pack
    // strip was clipped. The box must cover the drawn stack —
    // header + value + secondary + extras + the state line's room
    // at the bottom — at every scale the app runs at.
    for s in [1.0f32, 1.8, 2.4] {
        let value_size = 30.0 * s;
        let sublabel_size = 14.0 * s;
        let state_room = (sublabel_size - 2.0 * s) + 8.0 * s;
        let base_stack = 24.0 * s + value_size * 1.15 + sublabel_size * 1.5;
        // Solar, 4 strings: the last row ends at
        // base + 4s + 4*13s and the state line needs its room.
        let solar = node_box_height(
            PowerFlowNodeKind::Solar,
            0,
            value_size,
            sublabel_size,
            4,
            0,
            s,
        );
        assert!(
            solar >= base_stack + (4.0 * s + 4.0 * 13.0 * s) + state_room,
            "s={s} solar box {solar} too short for its strings"
        );
        // Generator (plain load node): value and state must not meet.
        let gen = node_box_height(
            PowerFlowNodeKind::Load,
            0,
            value_size,
            sublabel_size,
            0,
            0,
            s,
        );
        assert!(
            gen >= base_stack + state_room,
            "s={s} generator box {gen} too short for value + state"
        );
        // Battery, 10 packs: the strip ends 4s + 42.5s below the
        // secondary (number 9s, bar at +13s, % at +31s).
        let batt = node_box_height(
            PowerFlowNodeKind::Battery,
            0,
            value_size,
            sublabel_size,
            0,
            10,
            s,
        );
        assert!(
            batt >= base_stack + (4.0 * s + 42.5 * s) + state_room,
            "s={s} battery box {batt} too short for its pack strip"
        );
        // Inverter, 4 wrapped spec lines: icon + value +
        // secondary + 4 spec lines + state room.
        let inv = node_box_height(
            PowerFlowNodeKind::Inverter,
            4,
            value_size,
            sublabel_size,
            0,
            0,
            s,
        );
        assert!(
            inv >= base_stack + 36.0 * s + 4.0 * sublabel_size * 1.5 + state_room,
            "s={s} inverter box {inv} too short for 4 spec lines"
        );
    }
}

#[test]
fn inverter_spec_lines_wrap_to_the_box() {
    // The two RX-12K nameplate lines are wider than the box, so
    // they must wrap (never truncate) onto more lines inside a
    // taller box.
    for s in [1.0f32, 1.8] {
        let max_w = 230.0 * s - 16.0 * s;
        let wrapped = wrap_spec_lines(&inverter_spec_lines(Some("RX-12K"), None), max_w, 14.0 * s);
        assert!(
            wrapped.len() > 2,
            "s={s} spec lines did not wrap: {wrapped:?}"
        );
        for line in &wrapped {
            assert!(
                line.chars().count() as f32 * 14.0 * s * CHAR_W <= max_w,
                "s={s} wrapped line still too wide: {line:?}"
            );
        }
        // Nothing is lost: the wrapped lines rejoin to the originals.
        let original = inverter_spec_lines(Some("RX-12K"), None);
        assert_eq!(wrapped.join(" · "), original.join(" · "));
    }
    // A line that already fits is left alone.
    let short = wrap_spec_lines(&["BATT 228 A".to_string()], 214.0, 14.0);
    assert_eq!(short, vec!["BATT 228 A".to_string()]);
}

/// Regression test: the elbow pieces must tessellate cleanly.
/// Two separate bugs painted a stray triangle across the notch
/// (the inner "diagonal"): duplicate consecutive vertices, and a
/// 180° spike where the outer arc doubled back up the bar's left
// edge, whose miter join exploded into a feathered vertex ~30 px
// out. Both are caught here: no NaN mesh vertices, no triangle
/// covering a point that must stay empty, no duplicate vertices.
#[test]
fn elbow_tessellation_has_no_stray_triangles() {
    use egui::epaint::{PathShape, TessellationOptions, Tessellator};
    // All four corners, at the 1024x600 design scale and at a
    // maximized-laptop scale (s=1.8), and at pixel ratios 1 and 2:
    // the bottom corners are y-mirrored (reversed winding), and a
    // tessellator fault that only shows up mirrored or scaled is
    // exactly the kind of thing that ships while the s=1 top-left
    // screenshot looks fine.
    let corners = [
        layout::ElbowCorner::TopLeft,
        layout::ElbowCorner::TopRight,
        layout::ElbowCorner::BottomLeft,
        layout::ElbowCorner::BottomRight,
    ];
    for corner in corners {
        for s in [1.0f32, 1.8] {
            let rect = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(166.0 * s, 94.0 * s));
            let pieces = elbow_pieces(rect, corner, 28.0 * s, 88.0 * s, 44.0 * s, 22.0 * s);
            // Notch probes: points inside the inner quarter-disk
            // (must stay empty) for each corner, scaled.
            let mx = matches!(
                corner,
                layout::ElbowCorner::TopRight | layout::ElbowCorner::BottomRight
            );
            let my = matches!(
                corner,
                layout::ElbowCorner::BottomLeft | layout::ElbowCorner::BottomRight
            );
            let probe_base = [
                Pos2::new(100.0, 40.0),
                Pos2::new(110.0, 42.0),
                Pos2::new(120.0, 35.0),
                Pos2::new(92.0, 45.0),
            ];
            let probe: Vec<Pos2> = probe_base
                .iter()
                .map(|p| {
                    Pos2::new(
                        if mx { 166.0 - p.x } else { p.x } * s,
                        if my { 94.0 - p.y } else { p.y } * s,
                    )
                })
                .collect();
            for pixel_ratio in [1.0f32, 2.0] {
                let mut tess = Tessellator::new(
                    pixel_ratio,
                    TessellationOptions::default(),
                    [1024, 1024],
                    Vec::new(),
                );
                for (pi, piece) in pieces.iter().enumerate() {
                    for w in piece.windows(2) {
                        assert!(
                            (w[0] - w[1]).length() > 1e-4,
                            "{corner:?} s={s} px={pixel_ratio} piece {pi} has duplicate consecutive vertices {w:?}"
                        );
                    }
                    let shape = PathShape {
                        points: piece.clone(),
                        closed: true,
                        fill: Color32::WHITE,
                        stroke: Default::default(),
                    };
                    let mut mesh = egui::epaint::Mesh::default();
                    tess.tessellate_shape(egui::Shape::Path(shape), &mut mesh);
                    for v in &mesh.vertices {
                        assert!(
                            v.pos.x.is_finite() && v.pos.y.is_finite(),
                            "{corner:?} s={s} px={pixel_ratio} piece {pi} tessellated to a non-finite vertex {v:?}"
                        );
                    }
                    for t in mesh.indices.chunks_exact(3) {
                        let (a, b, c) = (
                            mesh.vertices[t[0] as usize].pos,
                            mesh.vertices[t[1] as usize].pos,
                            mesh.vertices[t[2] as usize].pos,
                        );
                        for pt in &probe {
                            assert!(
                                !in_tri(*pt, a, b, c),
                                "{corner:?} s={s} px={pixel_ratio} piece {pi} triangle ({a:?}, {b:?}, {c:?}) covers notch probe {pt:?}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn elbow_tessellation_has_no_stray_triangles_single() {
    use egui::epaint::{PathShape, TessellationOptions, Tessellator};
    let rect = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(166.0, 94.0));
    let pieces = elbow_pieces(rect, layout::ElbowCorner::TopLeft, 28.0, 88.0, 44.0, 22.0);
    let mut tess = Tessellator::new(
        1.0,
        TessellationOptions::default(),
        [1024, 1024],
        Vec::new(),
    );
    // Points in the notch (the empty square between bar and
    // pillar, inside the inner arc): must stay unpainted.
    let probe = [
        Pos2::new(100.0, 40.0),
        Pos2::new(110.0, 42.0),
        Pos2::new(120.0, 35.0),
        Pos2::new(92.0, 45.0),
    ];
    for (pi, piece) in pieces.iter().enumerate() {
        for w in piece.windows(2) {
            assert!(
                (w[0] - w[1]).length() > 1e-4,
                "piece {pi} has duplicate consecutive vertices {w:?}"
            );
        }
        let shape = PathShape {
            points: piece.clone(),
            closed: true,
            fill: Color32::WHITE,
            stroke: Default::default(),
        };
        let mut mesh = egui::epaint::Mesh::default();
        tess.tessellate_shape(egui::Shape::Path(shape), &mut mesh);
        for v in &mesh.vertices {
            assert!(
                v.pos.x.is_finite() && v.pos.y.is_finite(),
                "piece {pi} tessellated to a non-finite vertex {v:?}"
            );
        }
        for t in mesh.indices.chunks_exact(3) {
            let (a, b, c) = (
                mesh.vertices[t[0] as usize].pos,
                mesh.vertices[t[1] as usize].pos,
                mesh.vertices[t[2] as usize].pos,
            );
            for pt in probe {
                assert!(
                    !in_tri(pt, a, b, c),
                    "piece {pi} triangle ({a:?}, {b:?}, {c:?}) covers notch probe {pt:?}"
                );
            }
        }
    }
}

#[test]
fn elbow_inner_arc_stays_curved_at_all_scales() {
    // Regression: the bottom-left inner corner rendered as a
    // straight diagonal on the laptop (pixels_per_point 2) while
    // the VM (ppp 1) showed a true curve. The mirrored lens was
    // reversed by the tessellator, moving the fan hub to a cusp
    // arc endpoint whose miter normal explodes (~53 long); the
    // hub's displacement then cut a straight-edged crescent
    // across the inner arc, up to ~5 design px beyond it. The
    // crescent probes below sit inside the disk (the empty
    // cut-out, r < 22 from the arc centre), where no solid
    // triangle may ever reach — at either scale or pixel ratio,
    // for any corner. They sit on the diagonal band the displaced
    // fan paints across the inner arc: confirmed covered by the
    // pre-fix mesh and clear of the fixed mesh at ppp 2 (both
    // scales) and at s=1.8 ppp 1, and clear of the pillar (x > 90)
    // and the bar (y > 28).
    use egui::epaint::{PathShape, TessellationOptions, Tessellator};
    let corners = [
        layout::ElbowCorner::TopLeft,
        layout::ElbowCorner::TopRight,
        layout::ElbowCorner::BottomLeft,
        layout::ElbowCorner::BottomRight,
    ];
    // Probes in the top-left frame (arc centre (110,50), r=22):
    // (98,35) r=19.2, (100,33.5) r=19.3, (102,32) r=19.7.
    let probes = [
        Pos2::new(98.0, 35.0),
        Pos2::new(100.0, 33.5),
        Pos2::new(102.0, 32.0),
    ];
    for corner in corners {
        let mx = matches!(
            corner,
            layout::ElbowCorner::TopRight | layout::ElbowCorner::BottomRight
        );
        let my = matches!(
            corner,
            layout::ElbowCorner::BottomLeft | layout::ElbowCorner::BottomRight
        );
        // The lens fans from its corner vertex: piece 2, vertex 0.
        let corner_pt = Pos2::new(
            if mx { 166.0 - 88.0 } else { 88.0 },
            if my { 94.0 - 28.0 } else { 28.0 },
        );
        for s in [1.0f32, 1.8] {
            let rect = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(166.0 * s, 94.0 * s));
            let pieces = elbow_pieces(rect, corner, 28.0 * s, 88.0 * s, 44.0 * s, 22.0 * s);
            // The lens fans from its corner vertex: piece 2,
            // vertex 0. (Approximate: the mirrored corner is
            // computed through a different float path than
            // corner_pt * s, so exact equality fails at s=1.8.)
            let want = corner_pt * s;
            assert!(
                (pieces[2][0] - want).length() < 0.01,
                "{corner:?} s={s} lens does not fan from its corner: got {:?}, want {want:?}",
                pieces[2][0]
            );
            let probe: Vec<Pos2> = probes
                .iter()
                .map(|p| {
                    Pos2::new(
                        if mx { 166.0 - p.x } else { p.x },
                        if my { 94.0 - p.y } else { p.y },
                    ) * s
                })
                .collect();
            for pixel_ratio in [1.0f32, 2.0] {
                let mut tess = Tessellator::new(
                    pixel_ratio,
                    TessellationOptions::default(),
                    [1024, 1024],
                    Vec::new(),
                );
                for (pi, piece) in pieces.iter().enumerate() {
                    let shape = PathShape {
                        points: piece.clone(),
                        closed: true,
                        fill: Color32::WHITE,
                        stroke: Default::default(),
                    };
                    let mut mesh = egui::epaint::Mesh::default();
                    tess.tessellate_shape(egui::Shape::Path(shape), &mut mesh);
                    for t in mesh.indices.chunks_exact(3) {
                        let vs: [egui::epaint::Vertex; 3] = [
                            mesh.vertices[t[0] as usize],
                            mesh.vertices[t[1] as usize],
                            mesh.vertices[t[2] as usize],
                        ];
                        // Only the solid fill can paint the
                        // crescent; the feather fringe is transparent.
                        if !vs.iter().all(|v| v.color == Color32::WHITE) {
                            continue;
                        }
                        let (a, b, c) = (vs[0].pos, vs[1].pos, vs[2].pos);
                        for pt in &probe {
                            assert!(
                                !in_tri(*pt, a, b, c),
                                "{corner:?} s={s} px={pixel_ratio} piece {pi} solid triangle ({a:?}, {b:?}, {c:?}) covers crescent probe {pt:?}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn trapezoid_strips_fill_non_convex_series() {
    // Peak, deep dip, peak (y down): the dip segment must fill only
    // under itself, not under the convex hull of the whole series.
    let pts = vec![
        Pos2::new(0.0, 10.0),
        Pos2::new(10.0, 90.0),
        Pos2::new(20.0, 10.0),
    ];
    let strips = trapezoid_strips(&pts, 100.0);
    assert_eq!(strips.len(), 2);
    assert_eq!(
        strips[0],
        [
            Pos2::new(0.0, 10.0),
            Pos2::new(10.0, 90.0),
            Pos2::new(10.0, 100.0),
            Pos2::new(0.0, 100.0),
        ]
    );
    // A point under the dip but above the strip edge is outside;
    // a point inside the strip is inside.
    let polys: Vec<Vec<Pos2>> = strips.iter().map(|s| s.to_vec()).collect();
    assert!(in_any(&polys, Pos2::new(5.0, 80.0)));
    assert!(!in_any(&polys, Pos2::new(5.0, 20.0)));
    assert!(trapezoid_strips(&pts[..1], 100.0).is_empty());
}
