//! Split out of `layout_render.rs` — moved verbatim.

use super::text::alpha;
use super::text::fit_size;
use super::text::text_bold;
use super::text::text_mono;
use super::text::truncate;
use super::text::typo;
use super::theme::PANEL_BG;
use super::Ctx;
use crate::layout;
use crate::layout::ThemePalette;
use crate::layout::Widget;
use egui::Align2;
use egui::Color32;
use egui::Painter;
use egui::Pos2;
use egui::Rect;
use egui::Vec2;

/// Rounded-rect outline as a point path, independent radius per corner
/// (nw/ne/se/sw, live px). Same sampling approach as warp.rs.
pub(crate) fn rr_path(rect: Rect, nw: f32, ne: f32, se: f32, sw: f32) -> Vec<Pos2> {
    use std::f32::consts::PI;
    // One allocation sized to the arcs (was a growing Vec + fresh
    // trig per frame for every rounded rect on screen).
    let cap: usize = [nw, ne, se, sw]
        .iter()
        .map(|r| {
            if *r <= 0.0 {
                1
            } else {
                ((r * (PI / 2.0) / 3.0).ceil() as usize).clamp(4, 64) + 1
            }
        })
        .sum();
    let mut pts = Vec::with_capacity(cap);
    let arc = |pts: &mut Vec<Pos2>, cx: f32, cy: f32, r: f32, a0: f32, a1: f32| {
        if r <= 0.0 {
            // Square corner: emit the corner point itself. Without
            // this, an all-square rect produces zero points and
            // `path_fill` draws nothing (nav buttons and bar fills
            // were invisible because of it).
            pts.push(Pos2::new(cx, cy));
            return;
        }
        let span = (a1 - a0).abs();
        let n = ((r * span / 3.0).ceil() as usize).clamp(4, 64);
        for i in 0..=n {
            let a = a0 + (a1 - a0) * (i as f32 / n as f32);
            pts.push(Pos2::new(cx + r * a.cos(), cy + r * a.sin()));
        }
    };
    arc(
        &mut pts,
        rect.min.x + nw,
        rect.min.y + nw,
        nw,
        PI,
        3.0 * PI / 2.0,
    );
    arc(
        &mut pts,
        rect.max.x - ne,
        rect.min.y + ne,
        ne,
        -PI / 2.0,
        0.0,
    );
    arc(
        &mut pts,
        rect.max.x - se,
        rect.max.y - se,
        se,
        0.0,
        PI / 2.0,
    );
    arc(&mut pts, rect.min.x + sw, rect.max.y - sw, sw, PI / 2.0, PI);
    pts
}

pub(crate) fn path_fill(p: &Painter, pts: Vec<Pos2>, color: Color32) {
    if pts.len() < 3 {
        return;
    }
    p.add(egui::Shape::Path(egui::epaint::PathShape {
        points: pts,
        closed: true,
        fill: color,
        stroke: egui::Stroke::NONE.into(),
    }));
}

pub(crate) fn rect_fill_r(p: &Painter, rect: Rect, radius: f32, color: Color32) {
    if radius <= 0.0 {
        p.rect_filled(rect, 0.0, color);
    } else {
        path_fill(p, rr_path(rect, radius, radius, radius, radius), color);
    }
}

/// A panel header strip: rounded top corners, square bottom (drawn as
/// a rounded rect with its lower half squared off).
pub(crate) fn header_strip(p: &Painter, rect: Rect, radius: f32, color: Color32) {
    path_fill(p, rr_path(rect, radius, radius, radius, radius), color);
    let mid = rect.center().y;
    p.rect_filled(
        Rect::from_min_max(Pos2::new(rect.min.x, mid), rect.max),
        0.0,
        color,
    );
}

/// The Studio's panel: #050507 fill, 2 px border, 14 px radius,
/// header strip in `primary` with the label in text-on-block.
pub(crate) fn panel(
    p: &Painter,
    rect: Rect,
    pal: &ThemePalette,
    primary: Color32,
    label: &str,
    label_size: f32,
    s: f32,
) -> Rect {
    let r = 14.0 * s;
    path_fill(p, rr_path(rect, r, r, r, r), PANEL_BG);
    p.rect_stroke(
        rect,
        r,
        egui::Stroke::new((2.0 * s).max(1.0), primary),
        egui::StrokeKind::Middle,
    );
    let header_h = (label_size * 1.6 + 4.0 * s).max(18.0 * s);
    let header = Rect::from_min_size(rect.min, Vec2::new(rect.width(), header_h));
    header_strip(p, header, r, primary);
    text_bold(
        p,
        Pos2::new(rect.min.x + 12.0 * s, header.center().y),
        Align2::LEFT_CENTER,
        &truncate(label, rect.width() - 20.0 * s, label_size),
        label_size,
        pal.text_on_block,
    );
    Rect::from_min_max(
        Pos2::new(rect.min.x, header.max.y),
        Pos2::new(rect.max.x, rect.max.y),
    )
}

/// Points along a circular arc (inclusive of both ends), in screen
/// coords (y down). `n` scales with arc length so tight curves stay
/// smooth without flooding the path.
pub(crate) fn arc_points(cx: f32, cy: f32, r: f32, a0: f32, a1: f32) -> Vec<Pos2> {
    if r <= 0.0 {
        return Vec::new();
    }
    let span = (a1 - a0).abs();
    let n = ((r * span / 3.0).ceil() as usize).clamp(4, 64);
    (0..=n)
        .map(|i| {
            let a = a0 + (a1 - a0) * (i as f32 / n as f32);
            Pos2::new(cx + r * a.cos(), cy + r * a.sin())
        })
        .collect()
}

/// Signed area with epaint's `cw_signed_area` sign convention
/// (tessellator.rs): the tessellator reverses a filled path whose
/// area is negative, which also moves its vertex 0.
pub(crate) fn signed_area(pts: &[Pos2]) -> f32 {
    let mut area = 0.0f32;
    let mut prev = match pts.last() {
        Some(p) => *p,
        None => return 0.0,
    };
    for p in pts {
        area += prev.x * p.y - p.x * prev.y;
        prev = *p;
    }
    area
}

/// Give a piece the winding the tessellator wants (positive signed
/// area) without moving vertex 0: the tessellator fans a filled path
/// from vertex 0 and reverses the list when its winding is wrong, and
/// the fan hub matters — for the lens it must be the corner (below),
/// and for the tabbed bar it must be the outer corner, from which the
/// fan stays inside the piece. Reversing only the tail flips the
/// winding while keeping vertex 0.
pub(crate) fn with_preferred_winding(mut pts: Vec<Pos2>) -> Vec<Pos2> {
    if signed_area(&pts) < 0.0 {
        pts[1..].reverse();
    }
    pts
}

/// Overlap (points) between abutting same-colour elbow pieces. Each
/// fill is shrunk by half a feather-width from its boundary, so two
/// pieces that merely abut leave a ~75%-coverage seam line along
/// their shared edge; a 2 pt overlap makes the shared edge interior
/// to one piece, whose solid fill then covers the seam.
pub(crate) const ELBOW_SEAM_BLEED: f32 = 2.0;

/// True two-arc elbow as fan-safe pieces (Studio `buildElbowPaths`):
/// egui's `PathShape` fill is a triangle fan from vertex 0, which is
/// only correct for convex shapes — the single-polygon elbow is
/// concave at the inner corner, so the fan filled across the notch
/// and the inner curve rendered as a straight diagonal from the bar's
/// bottom edge to the pillar's bottom edge. The elbow is therefore
/// drawn as three pieces, each safe for a fan fill: the bar (a
/// rectangle with the rounded outer corner), the pillar below the
/// bar, and the fillet lens (fanned from its corner vertex, so the
/// inner arc renders curved). Their union is exactly the elbow
/// shape. Built in top-left local coords, then mirrored for the
/// other corners. `bar_h` / `pillar_w` are design px; `outer` /
/// `inner` are curve radii (unset = half the pillar / half the outer).
pub(crate) fn elbow_pieces(
    rect: Rect,
    corner: layout::ElbowCorner,
    bar_h: f32,
    pillar_w: f32,
    outer: f32,
    inner: f32,
) -> Vec<Vec<Pos2>> {
    use std::f32::consts::PI;
    let x = rect.min.x;
    let y = rect.min.y;
    let w = rect.width();
    let h = rect.height();
    // Bar: full-width strip with the rounded outer corner.
    // (arc_points already starts at (x+outer, y): do NOT push that
    // point first. A duplicate consecutive point corrupts the
    // tessellator's feathering normals.)
    let mut bar = vec![Pos2::new(x + w, y)];
    // Outer arc: centre (x+outer, y+outer), -90° → -180° — but
    // clipped at the bar's bottom edge. When the bar is shorter than
    // the outer radius the full arc dips below the bar and doubles
    // back up its left edge: a 180° spike whose miter join explodes
    // in the tessellator (normal / length_sq with near-cancelling
    // normals), throwing a feathered vertex ~30 px out and painting
    // a stray triangle across the notch — the inner "diagonal".
    // The bar piece therefore stops the arc where it crosses the
    // bar's bottom edge; the pillar piece below continues it.
    let arc_end = if bar_h < outer {
        // Angle where the arc crosses y = bar_h, on the left side.
        (-(outer - bar_h)).atan2(-(outer * outer - (outer - bar_h) * (outer - bar_h)).sqrt())
    } else {
        -PI
    };
    bar.extend(arc_points(x + outer, y + outer, outer, -PI / 2.0, arc_end));
    if bar_h >= outer {
        // Arc ends at (x, y+outer) heading down; continuing down to
        // the bar's bottom edge is a straight continuation, no spike.
        bar.push(Pos2::new(x, y + bar_h));
    }
    // Seam bleed: a tab down over the pillar's width only, so the
    // bar's bottom edge is interior to the bar where it meets the
    // pillar and the shared edge is covered by solid fill. The tab
    // stops at the pillar's edge: extending it across the notch
    // would paint a sliver into the notch where the inner arc starts.
    let tab_left = bar.last().map(|p| p.x).unwrap_or(x);
    bar.push(Pos2::new(tab_left, y + bar_h + ELBOW_SEAM_BLEED));
    bar.push(Pos2::new(x + pillar_w, y + bar_h + ELBOW_SEAM_BLEED));
    bar.push(Pos2::new(x + pillar_w, y + bar_h));
    bar.push(Pos2::new(x + w, y + bar_h));
    // Pillar: below the bar — but when the outer arc was clipped at
    // the bar's edge, the pillar's top-left corner must follow the
    // arc the rest of the way to (x, y+outer). A plain rect leaves
    // the clipped arc meeting the bar's edge ~69° off tangent: a
    // visible kink on the elbow's outside, on both left elbows (top
    // elbow at the bottom of its arc, bottom elbow at the bottom of
    // its pillar), plus a 3 px horizontal jog on the outline. The
    // Studio's true two-arc elbow — and the web renderer's
    // single-path elbow — run the full 90° arc tangentially into
    // the pillar's edge, so the pillar does the same here.
    let pillar = if bar_h < outer {
        let clip = Pos2::new(
            x + outer + outer * arc_end.cos(),
            y + outer + outer * arc_end.sin(),
        );
        let mut pts = vec![clip];
        // arc_points includes both ends; skip the first (= clip).
        pts.extend(
            arc_points(x + outer, y + outer, outer, arc_end, -PI)
                .into_iter()
                .skip(1),
        );
        pts.push(Pos2::new(x, y + h));
        pts.push(Pos2::new(x + pillar_w + ELBOW_SEAM_BLEED, y + h));
        pts.push(Pos2::new(x + pillar_w + ELBOW_SEAM_BLEED, y + bar_h));
        pts
    } else {
        vec![
            Pos2::new(x, y + bar_h),
            Pos2::new(x + pillar_w + ELBOW_SEAM_BLEED, y + bar_h),
            Pos2::new(x + pillar_w + ELBOW_SEAM_BLEED, y + h),
            Pos2::new(x, y + h),
        ]
    };
    // Fillet lens: the corner square minus the inner quarter-disk,
    // fanned from the corner vertex so the arc renders curved.
    let mut lens = vec![Pos2::new(x + pillar_w, y + bar_h)];
    if inner > 0.0 {
        // Seam bleed: a tab up into the bar over the lens's width,
        // so the shared edge with the bar is interior to the lens.
        // The tab stays inside the bar's strip (y < bar_h), never
        // reaching into the notch.
        lens.push(Pos2::new(x + pillar_w, y + bar_h - ELBOW_SEAM_BLEED));
        lens.push(Pos2::new(
            x + pillar_w + inner,
            y + bar_h - ELBOW_SEAM_BLEED,
        ));
        // Inner arc: centre (x+pillar+inner, y+bar+inner), 270° → 180°.
        // The arc already ends at (x+pillar, y+bar+inner): do NOT
        // push it again — same duplicate-point corruption (the mesh
        // even came out with NaN vertices).
        lens.extend(arc_points(
            x + pillar_w + inner,
            y + bar_h + inner,
            inner,
            3.0 * PI / 2.0,
            PI,
        ));
    }
    // Mirror into the requested corner.
    let (mx, my) = match corner {
        layout::ElbowCorner::TopLeft => (false, false),
        layout::ElbowCorner::TopRight => (true, false),
        layout::ElbowCorner::BottomLeft => (false, true),
        layout::ElbowCorner::BottomRight => (true, true),
        // Contained / open / diagonal-cap variants are not used by any
        // shipped layout; the plain corner is the honest fallback.
        _ => (false, false),
    };
    let mirror = |pts: Vec<Pos2>| {
        pts.into_iter()
            .map(|pt| {
                Pos2::new(
                    if mx {
                        rect.max.x - (pt.x - rect.min.x)
                    } else {
                        pt.x
                    },
                    if my {
                        rect.max.y - (pt.y - rect.min.y)
                    } else {
                        pt.y
                    },
                )
            })
            .collect()
    };
    let bar = with_preferred_winding(mirror(bar));
    let pillar = with_preferred_winding(mirror(pillar));
    // The fillet lens must fan from its corner vertex. A mirrored lens
    // has the wrong winding, so without the fix above the tessellator
    // reverses the list and moves vertex 0 to the arc end. That
    // endpoint is a cusp: the arc is tangent to the square's edges
    // there, so the two edges are ~180° apart and the miter normal
    // explodes (~53 long). The fan hub is then displaced by half a
    // feather-width times that miter, and the fan cuts a straight-edged
    // crescent across the inner arc — the "diagonal" that only shows
    // at pixels_per_point 2, where the displaced hub lands far enough
    // from the corner.
    let lens = with_preferred_winding(mirror(lens));
    vec![bar, pillar, lens]
}

pub(crate) fn draw_elbow(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let bar_h = (w.elbow_bar_size.map(|v| v as f32).unwrap_or(28.0)).clamp(16.0, 64.0) * s;
    let pillar_w = (w.elbow_pillar_size.map(|v| v as f32).unwrap_or(124.0)).clamp(64.0, 220.0) * s;
    let outer = w
        .elbow_outer_curve
        .map(|v| v as f32 * s)
        .unwrap_or(pillar_w / 2.0);
    let inner = w
        .elbow_inner_curve
        .map(|v| v as f32 * s)
        .unwrap_or(outer / 2.0);
    let corner = w.corner.unwrap_or(layout::ElbowCorner::TopLeft);
    let primary = ctx.token(w.color);
    for piece in elbow_pieces(rect, corner, bar_h, pillar_w, outer, inner) {
        path_fill(p, piece, primary);
    }
    if w.elbow_style == Some(layout::ElbowStyle::Segmented) {
        // No shipped layout uses segmented elbows; the simple path
        // above is drawn and the gap is not faked.
    }
    // Label lives in the pillar, bottom-aligned (Studio ElbowWidget);
    // code above it. Left pillar → right-aligned, right → left.
    // The label shrinks to fit the pillar rather than truncating
    // ("OPENSOLARPI" must not become "OPENSOLAR…").
    let t = typo(w);
    let pillar_w_f = pillar_w;
    let label_size = fit_size(
        &w.label,
        t.label * s,
        (pillar_w_f - 16.0 * s).max(20.0 * s),
        8.0 * s,
    );
    let sub_size = t.sublabel * s;
    let is_top = matches!(
        corner,
        layout::ElbowCorner::TopLeft
            | layout::ElbowCorner::TopRight
            | layout::ElbowCorner::HeaderContained
            | layout::ElbowCorner::HeaderOpen
    );
    let is_left = matches!(
        corner,
        layout::ElbowCorner::TopLeft
            | layout::ElbowCorner::BottomLeft
            | layout::ElbowCorner::HeaderContained
            | layout::ElbowCorner::FooterContained
            | layout::ElbowCorner::HeaderOpen
            | layout::ElbowCorner::FooterOpen
    );
    let pillar = if is_left {
        Rect::from_min_max(
            Pos2::new(
                rect.min.x,
                if is_top {
                    rect.min.y + bar_h
                } else {
                    rect.min.y
                },
            ),
            Pos2::new(
                rect.min.x + pillar_w,
                if is_top {
                    rect.max.y
                } else {
                    rect.max.y - bar_h
                },
            ),
        )
    } else {
        Rect::from_min_max(
            Pos2::new(
                rect.max.x - pillar_w,
                if is_top {
                    rect.min.y + bar_h
                } else {
                    rect.min.y
                },
            ),
            Pos2::new(
                rect.max.x,
                if is_top {
                    rect.max.y
                } else {
                    rect.max.y - bar_h
                },
            ),
        )
    };
    let (ax, align) = if is_left {
        (pillar.max.x - 10.0 * s, Align2::RIGHT_BOTTOM)
    } else {
        (pillar.min.x + 10.0 * s, Align2::LEFT_BOTTOM)
    };
    let baseline = Pos2::new(ax, pillar.max.y - 6.0 * s);
    if let Some(code) = &w.code {
        text_mono(
            p,
            Pos2::new(ax, baseline.y - label_size - 2.0 * s),
            align,
            code,
            sub_size,
            alpha(ctx.pal.text_on_block, 0.75),
        );
    }
    text_bold(
        p,
        baseline,
        align,
        &truncate(&w.label, pillar.width() - 16.0 * s, label_size),
        label_size,
        ctx.pal.text_on_block,
    );
    // (label_size was shrunk to fit above, so truncate is only a
    // safety net for pathological labels.)
}
