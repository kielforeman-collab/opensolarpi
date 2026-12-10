//! Split out of `layout_render.rs` — moved verbatim.

use super::power_flow::draw_dashed_polyline;
use super::power_flow::flow_anim_offset;
use super::power_flow::flow_arrow_size;
use super::power_flow::flow_dash_pattern;
use super::shapes::path_fill;
use super::text::text;
use super::text::text_bold;
use super::text::text_mono;
use super::text::typo;
use super::text::CHAR_W;
use super::Ctx;
use crate::layout::ColorToken;
use crate::layout::Face;
use crate::layout::LayoutDoc;
use crate::layout::Widget;
use egui::Align2;
use egui::Painter;
use egui::Pos2;
use egui::Rect;
use egui::Vec2;

/// Group frame: only when the group opts in (`showFrameInPreview`,
/// default off — the frame is an editing aid). The frame is derived
/// from the children's bounding box.
pub(crate) fn draw_group(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect, doc: &LayoutDoc) {
    if !w.show_frame_in_preview.unwrap_or(false) {
        return;
    }
    let s = ctx.s;
    let primary = ctx.token(w.color);
    let mut frame = rect;
    if let Some(children) = &w.group_children {
        let mut min: Option<Pos2> = None;
        let mut max: Option<Pos2> = None;
        for child in children {
            if let Some(cw) = doc.widget(child) {
                let r = ctx.geom.widget_rect(cw);
                let r = (ctx.map)(r);
                min = Some(match min {
                    Some(m) => Pos2::new(m.x.min(r.min.x), m.y.min(r.min.y)),
                    None => r.min,
                });
                max = Some(match max {
                    Some(m) => Pos2::new(m.x.max(r.max.x), m.y.max(r.max.y)),
                    None => r.max,
                });
            }
        }
        if let (Some(a), Some(b)) = (min, max) {
            frame = Rect::from_min_max(
                a - Vec2::new(6.0 * s, 6.0 * s),
                b + Vec2::new(6.0 * s, 6.0 * s),
            );
        }
    }
    p.rect_stroke(
        frame,
        10.0 * s,
        egui::Stroke::new((2.0 * s).max(1.0), primary),
        egui::StrokeKind::Middle,
    );
    let label = format!(
        "{} · {}",
        if w.label.is_empty() {
            "GROUP"
        } else {
            &w.label
        },
        w.group_children.as_ref().map(|c| c.len()).unwrap_or(0)
    );
    let label_size = (14.0 * s).max(11.0 * s);
    let lw = label.chars().count() as f32 * label_size * CHAR_W + 16.0 * s;
    let tab = Rect::from_min_size(
        Pos2::new(frame.min.x + 12.0 * s, frame.min.y - 11.0 * s),
        Vec2::new(lw, 22.0 * s),
    );
    p.rect_filled(tab, 4.0 * s, ctx.pal.background);
    p.rect_stroke(
        tab,
        4.0 * s,
        egui::Stroke::new(1.0 * s, primary),
        egui::StrokeKind::Middle,
    );
    text_bold(
        p,
        tab.center(),
        Align2::CENTER_CENTER,
        &label,
        label_size,
        primary,
    );
}

/// Heading / blockquote: label + body text.
pub(crate) fn draw_text_block(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    let primary = ctx.token(w.color);
    if !w.label.is_empty() {
        text_bold(
            p,
            Pos2::new(rect.min.x, rect.min.y + 4.0 * s),
            Align2::LEFT_TOP,
            &w.label,
            t.label * s,
            primary,
        );
    }
    if let Some(body) = &w.body_text {
        text(
            p,
            Pos2::new(rect.min.x, rect.min.y + t.label * s + 10.0 * s),
            Align2::LEFT_TOP,
            body,
            t.value * s,
            ctx.pal.text_on_dark,
        );
    }
}

/// A live clock (HH:MM:SS).
pub(crate) fn draw_clock(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    if !w.label.is_empty() {
        text_bold(
            p,
            Pos2::new(rect.min.x, rect.min.y),
            Align2::LEFT_TOP,
            &w.label,
            t.label * s,
            ctx.token(w.color),
        );
    }
    text_mono(
        p,
        rect.center(),
        Align2::CENTER_CENTER,
        &ctx.data.clock,
        t.value * s,
        ctx.pal.text_on_dark,
    );
}

/// Bulleted list: oval pill bullets + text (Studio `bullet-list`).
pub(crate) fn draw_bullet_list(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    let mut y = rect.min.y + 4.0 * s;
    if !w.label.is_empty() {
        text_bold(
            p,
            Pos2::new(rect.min.x, y),
            Align2::LEFT_TOP,
            &w.label,
            t.label * s,
            ctx.token(w.color),
        );
        y += t.label * s + 8.0 * s;
    }
    let items = w.bullet_items.as_deref().unwrap_or(&[]);
    let row_h = if items.is_empty() {
        0.0
    } else {
        ((rect.max.y - y) / items.len() as f32).max(14.0 * s)
    };
    for item in items {
        let cy = y + row_h / 2.0;
        let bullet = Rect::from_center_size(
            Pos2::new(rect.min.x + 17.0 * s, cy),
            Vec2::new(34.0 * s, 18.0 * s),
        );
        p.rect_filled(bullet, 9.0 * s, ctx.token(item.color));
        text(
            p,
            Pos2::new(rect.min.x + 44.0 * s, cy),
            Align2::LEFT_CENTER,
            &item.text,
            t.label * s,
            ctx.pal.text_on_dark,
        );
        y += row_h;
    }
}

/// A standalone flow line: an overlay spanning its two endpoint
/// widgets (Studio mini-plan Phase 2). Drawn after the widgets, in
/// the source widget's colour, animated like a power-flow edge.
pub(crate) fn draw_flow_line(p: &Painter, ctx: &Ctx, doc: &LayoutDoc, w: &Widget) {
    let s = ctx.s;
    let Some(from_id) = &w.flow_line_from else {
        return;
    };
    let Some(to_id) = &w.flow_line_to else { return };
    let Some(fw) = doc.widget(from_id) else {
        return;
    };
    let Some(tw) = doc.widget(to_id) else { return };
    let from_rect = ctx.rect(fw);
    let to_rect = ctx.rect(tw);
    let face_point = |r: Rect, face: Option<Face>| -> Pos2 {
        match face {
            Some(Face::Top) => Pos2::new(r.center().x, r.min.y),
            Some(Face::Bottom) => Pos2::new(r.center().x, r.max.y),
            Some(Face::Left) => Pos2::new(r.min.x, r.center().y),
            Some(Face::Right) => Pos2::new(r.max.x, r.center().y),
            None => r.center(),
        }
    };
    let start = face_point(from_rect, w.flow_line_from_face);
    let end = face_point(to_rect, w.flow_line_to_face);
    let width = (3.0 + w.flow_line_width_extra.unwrap_or(0.0) as f32) * s;
    let color = w
        .flow_line_color
        .map(|t| ctx.token(t))
        .unwrap_or_else(|| ctx.token(fw.color));
    let alt = w
        .flow_line_alt_color
        .map(|t| ctx.token(t))
        .unwrap_or_else(|| ctx.token(ColorToken::Highlight));
    let pts = vec![start, end];
    p.add(egui::Shape::line(
        pts.clone(),
        egui::Stroke::new(width, color),
    ));
    let duration =
        w.flow_line_duration.unwrap_or(1.0) as f32 / w.flow_line_speed.unwrap_or(1.0) as f32;
    let (dash, gap, period) = flow_dash_pattern(width);
    let offset = flow_anim_offset(ctx.data.time, duration.max(0.2), period);
    if w.flow_line_alternate_colors.unwrap_or(true) {
        draw_dashed_polyline(p, &pts, width, alt, dash, gap, offset);
    } else {
        draw_dashed_polyline(p, &pts, width, color, dash, gap, offset);
    }
    if w.flow_line_show_arrow.unwrap_or(true) {
        let size = flow_arrow_size(width);
        let dir = (end - start).normalized();
        let base = end - dir * size;
        let perp = Vec2::new(-dir.y, dir.x) * (size * 0.5);
        path_fill(p, vec![end, base + perp, base - perp], color);
    }
}
