//! Split out of `main.rs` — moved verbatim.

use egui::Color32;
use egui::FontFamily;
use egui::FontId;
use egui::RichText;

/// A Picard `Standard` button: sharp rectangle, orange-red side bar +
/// black strip at the far left, label right-aligned and vertically
/// centred. Wraps `crate::warp::shape_btn`.
pub(crate) fn lcars_button(ui: &mut egui::Ui, label: &str, color: Color32, w: f32, h: f32) -> bool {
    lcars_button_enabled(ui, label, color, w, h, true)
}

/// Same, but greyed out and unclickable when disabled — drawn directly,
/// never through `shape_btn`, so a disabled button can neither sound
/// nor fire.
pub(crate) fn lcars_button_enabled(
    ui: &mut egui::Ui,
    label: &str,
    color: Color32,
    w: f32,
    h: f32,
    enabled: bool,
) -> bool {
    if !enabled {
        // Disabled: the same Standard shape, desaturated fill + bar —
        // drawn directly (shape_static), never through shape_btn, so a
        // disabled button can neither sound nor fire.
        let (rect, _) = ui.allocate_exact_size(egui::Vec2::new(w, h), egui::Sense::hover());
        let p = ui.painter().clone();
        let fs = (h * 0.38).max(9.0);
        crate::warp::shape_static(
            &p,
            rect,
            crate::lcars::desaturate(color, 0.85),
            crate::lcars::desaturate(crate::lcars::orange_red(), 0.85),
            crate::warp::BtnShape::Standard,
            label,
            fs,
            crate::lcars::TEXT_ON_LIGHT,
        );
        return false;
    }
    // Enabled: reserve the rect in the layout flow, then draw the real
    // LCARS button through shape_btn (hover glow, tap bounce, sounds).
    // NOTE: this used to call lcars_button() again — infinite mutual
    // recursion that hung every sub-view on its first frame.
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::new(w, h), egui::Sense::click());
    let p = ui.painter().clone();
    let fs = (h * 0.38).max(9.0);
    crate::warp::shape_btn(
        &p,
        ui,
        rect,
        color,
        crate::lcars::orange_red(),
        crate::warp::BtnShape::Standard,
        label,
        fs,
        crate::lcars::TEXT_ON_LIGHT,
    )
}

/// A `bar-label` section heading: a coloured bar, text on black breaking
/// the bar, bottom-right (LCARdS `bar-label-*`).
pub(crate) fn bar_label(ui: &mut egui::Ui, text: &str, color: Color32, s: f32) {
    let w = ui.available_width();
    let h = 20.0 * s;
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::new(w, h), egui::Sense::hover());
    let p = ui.painter().clone();
    p.rect_filled(rect, 0.0, color);
    p.text(
        egui::Pos2::new(rect.max.x - 8.0 * s, rect.max.y - 3.0 * s),
        egui::Align2::RIGHT_BOTTOM,
        text,
        FontId::new(
            (12.0 * s).max(9.0),
            FontFamily::Name(crate::lcars::FONT_ANTONIO_BOLD.into()),
        ),
        crate::lcars::TEXT_ON_LIGHT,
    );
    ui.add_space(4.0 * s);
}

/// A readings-table row: label left, value right-aligned, on black.
pub(crate) fn readings_row(ui: &mut egui::Ui, label: &str, value: &str, s: f32) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(label)
                .font(FontId::new(
                    (12.0 * s).max(9.0),
                    FontFamily::Name(crate::lcars::FONT_ANTONIO.into()),
                ))
                .color(crate::lcars::text()),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(value)
                    .font(FontId::new(
                        (12.0 * s).max(9.0),
                        FontFamily::Name(crate::lcars::FONT_ANTONIO_BOLD.into()),
                    ))
                    .color(crate::lcars::text_number()),
            );
        });
    });
}

/// An LCARS gauge bank: level fill on black, square corners, no rounded
/// outline. Label + value ride on the right, in Antonio.
pub(crate) fn gauge_bar(ui: &mut egui::Ui, frac: f32, text: &str, color: Color32, s: f32) {
    let w = ui.available_width();
    let h = 20.0 * s;
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::new(w, h), egui::Sense::hover());
    let p = ui.painter().clone();
    p.rect_filled(rect, 0.0, crate::lcars::dark());
    let fill_w = rect.width() * frac.clamp(0.0, 1.0);
    if fill_w > 1.0 {
        p.rect_filled(
            egui::Rect::from_min_size(rect.min, egui::Vec2::new(fill_w, rect.height())),
            0.0,
            color,
        );
    }
    p.text(
        egui::Pos2::new(rect.max.x - 8.0 * s, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        text,
        FontId::new(
            (12.0 * s).max(9.0),
            FontFamily::Name(crate::lcars::FONT_ANTONIO_BOLD.into()),
        ),
        crate::lcars::TEXT_ON_LIGHT,
    );
}

/// An LCARS text field: black field, tan text; a 1 px quaternary edge
/// only while focused.
pub(crate) fn lcars_text_edit(
    ui: &mut egui::Ui,
    text: &mut String,
    width: f32,
    s: f32,
) -> egui::Response {
    let resp = ui.add(
        egui::TextEdit::singleline(text)
            .desired_width(width)
            .font(FontId::new(
                (13.0 * s).max(9.0),
                FontFamily::Name(crate::lcars::FONT_ANTONIO.into()),
            ))
            .text_color(crate::lcars::text()),
    );
    if resp.has_focus() {
        let p = ui.painter().clone();
        p.rect_stroke(
            resp.rect,
            0.0,
            egui::Stroke::new(1.0 * s, crate::lcars::primary_gray()),
            egui::StrokeKind::Middle,
        );
    }
    resp
}
