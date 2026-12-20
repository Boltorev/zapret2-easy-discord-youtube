use crate::theme::{self, *};
use eframe::egui::{
    self, Color32, CornerRadius, FontId, Id, Margin, Pos2, Rect, Response, Sense, Stroke,
    StrokeKind, Ui, Vec2,
};
use std::hash::Hash;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HAlign {
    Left,
    Center,
    Right,
}

pub fn line_height(font: &FontId) -> f32 {
    (font.size * 1.32).ceil()
}

pub fn text_in(ui: &Ui, rect: Rect, text: &str, font: FontId, color: Color32, align: HAlign) {
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, color);
    let size = galley.size();
    let x = match align {
        HAlign::Left => rect.left(),
        HAlign::Center => rect.center().x - size.x * 0.5,
        HAlign::Right => rect.right() - size.x,
    };
    let y = rect.center().y - size.y * 0.5;
    ui.painter().galley(Pos2::new(x, y), galley, color);
}

pub fn text_in_clipped(
    ui: &Ui,
    rect: Rect,
    text: &str,
    font: FontId,
    color: Color32,
    align: HAlign,
) {
    let clipped = ui.painter().with_clip_rect(rect);
    let galley = clipped.layout_no_wrap(text.to_owned(), font, color);
    let size = galley.size();
    let x = match align {
        HAlign::Left => rect.left(),
        HAlign::Center => rect.center().x - size.x * 0.5,
        HAlign::Right => rect.right() - size.x,
    };
    let y = rect.center().y - size.y * 0.5;
    clipped.galley(Pos2::new(x.max(rect.left()), y), galley, color);
}

/// One-line text occupying the full available width.
pub fn label_n(ui: &mut Ui, text: &str, font: FontId, color: Color32, align: HAlign) -> Response {
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font.clone(), color);
    let size = galley.size();
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), size.y.max(font.size * 1.25)),
        Sense::hover(),
    );
    let x = match align {
        HAlign::Left => rect.left(),
        HAlign::Center => rect.center().x - size.x * 0.5,
        HAlign::Right => rect.right() - size.x,
    };
    let y = rect.center().y - size.y * 0.5;
    ui.painter().galley(Pos2::new(x, y), galley, color);
    response
}

/// Multi-line wrapping text with exact allocation and a compact line height.
pub fn paragraph(ui: &mut Ui, text: &str, font: FontId, color: Color32) -> f32 {
    let width = ui.available_width();
    let job = egui::text::LayoutJob::simple(text.to_owned(), font, color, width);
    let galley = ui.fonts(|f| f.layout_job(job));
    let h = galley.size().y;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, h), Sense::hover());
    ui.painter().galley(rect.min, galley, color);
    h
}

pub fn card_frame(radius: u8, padding: i8) -> egui::Frame {
    egui::Frame::new()
        .fill(CARD)
        .corner_radius(CornerRadius::same(radius))
        .stroke(Stroke::new(1.0_f32, OUTLINE))
        .inner_margin(Margin::same(padding))
}

pub fn card_bordered(radius: u8, padding: i8, stroke: Color32) -> egui::Frame {
    egui::Frame::new()
        .fill(CARD)
        .corner_radius(CornerRadius::same(radius))
        .stroke(Stroke::new(1.0_f32, stroke))
        .inner_margin(Margin::same(padding))
}

pub fn section_label(ui: &mut Ui, text: &str) {
    label_n(ui, text, theme::medium(11.0), TEXT_SECONDARY, HAlign::Left);
}

pub fn toast_area(ctx: &egui::Context, text: &str) {
    egui::Area::new(Id::new("toast_overlay"))
        .order(egui::Order::Tooltip)
        .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -96.0])
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(Color32::from_rgb(48, 56, 51))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::symmetric(18, 12))
                .show(ui, |ui| {
                    ui.set_max_width(340.0);
                    let galley = ui.painter().layout(
                        text.to_owned(),
                        theme::regular(13.0),
                        Color32::from_rgb(240, 246, 242),
                        330.0,
                    );
                    let (rect, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
                    ui.painter().galley(rect.min, galley, Color32::WHITE);
                });
        });
}

pub fn text_width(ui: &Ui, text: &str, font: FontId) -> f32 {
    ui.painter()
        .layout_no_wrap(text.to_owned(), font, Color32::WHITE)
        .size()
        .x
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    Text,
    Filled,
    Tonal,
    Outlined,
}

pub fn button_in_rect(
    ui: &mut Ui,
    rect: Rect,
    id_source: impl Hash,
    text: &str,
    kind: ButtonKind,
    font_size: f32,
    radius: u8,
    enabled: bool,
    align_left: bool,
) -> Response {
    let id = ui.make_persistent_id(("btn", id_source));
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let response = ui.interact(rect, id, sense);
    let painter = ui.painter();
    let hovered = enabled && response.hovered();
    let pressed = enabled && response.is_pointer_button_down_on();
    let alpha = if enabled { 1.0 } else { 0.38 };

    let text_color = match kind {
        ButtonKind::Text => BRAND_GREEN,
        ButtonKind::Filled => WHITE,
        ButtonKind::Tonal => BRAND_ON_CONTAINER,
        ButtonKind::Outlined => BRAND_GREEN,
    };
    match kind {
        ButtonKind::Text => {
            if hovered || pressed {
                let r = rect.shrink2(Vec2::new(0.0, 2.0));
                painter.rect_filled(
                    r,
                    CornerRadius::same(radius.max(16)),
                    Color32::from_rgba_unmultiplied(30, 142, 90, if pressed { 34 } else { 20 }),
                );
            }
        }
        ButtonKind::Filled => {
            let fill = if pressed {
                Color32::from_rgb(22, 113, 71)
            } else if hovered {
                Color32::from_rgb(27, 132, 84)
            } else {
                BRAND_GREEN
            };
            painter.rect_filled(rect, CornerRadius::same(radius), fill);
        }
        ButtonKind::Tonal => {
            let fill = if pressed {
                Color32::from_rgb(190, 230, 208)
            } else if hovered {
                Color32::from_rgb(202, 238, 218)
            } else {
                BRAND_GREEN_CONTAINER
            };
            painter.rect_filled(rect, CornerRadius::same(radius), fill);
        }
        ButtonKind::Outlined => {
            let fill = if pressed {
                Color32::from_rgba_unmultiplied(30, 142, 90, 30)
            } else if hovered {
                Color32::from_rgba_unmultiplied(30, 142, 90, 14)
            } else {
                CARD
            };
            painter.rect_filled(rect, CornerRadius::same(radius), fill);
            painter.rect_stroke(
                rect,
                CornerRadius::same(radius),
                Stroke::new(1.0_f32, OUTLINE),
                StrokeKind::Inside,
            );
        }
    }
    let color = text_color.gamma_multiply(alpha);
    let font = theme::medium(font_size);
    let text_rect = if align_left {
        rect.shrink2(Vec2::new(12.0, 0.0))
    } else {
        rect
    };
    text_in(
        ui,
        text_rect,
        text,
        font,
        color,
        if align_left {
            HAlign::Left
        } else {
            HAlign::Center
        },
    );
    if enabled && response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

pub fn filled_button(
    ui: &mut Ui,
    id_source: impl Hash + Clone,
    text: &str,
    height: f32,
    radius: u8,
    enabled: bool,
) -> Response {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, height), Sense::hover());
    button_in_rect(
        ui,
        rect,
        id_source,
        text,
        ButtonKind::Filled,
        if height >= 44.0 { 14.0 } else { 13.0 },
        radius,
        enabled,
        false,
    )
}

pub fn tonal_button(
    ui: &mut Ui,
    id_source: impl Hash + Clone,
    text: &str,
    height: f32,
    radius: u8,
    enabled: bool,
) -> Response {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, height), Sense::hover());
    button_in_rect(
        ui,
        rect,
        id_source,
        text,
        ButtonKind::Tonal,
        13.0,
        radius,
        enabled,
        false,
    )
}

pub fn text_row_button(
    ui: &mut Ui,
    id_source: impl Hash + Clone,
    text: &str,
    height: f32,
    enabled: bool,
) -> Response {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, height), Sense::hover());
    button_in_rect(
        ui,
        rect,
        id_source,
        text,
        ButtonKind::Text,
        14.0,
        20,
        enabled,
        true,
    )
}

pub fn switch_in_rect(ui: &mut Ui, rect: Rect, id_source: impl Hash, checked: &mut bool) -> bool {
    let id = ui.make_persistent_id(("switch", id_source));
    let response = ui.interact(rect, id, Sense::click());
    let changed = response.clicked();
    if changed {
        *checked = !*checked;
    }
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let t = ui.ctx().animate_bool_responsive(id.with("t"), *checked);
    let track_w = 52.0;
    let track_h = 32.0;
    let track_rect = Rect::from_center_size(
        Pos2::new(rect.right() - track_w * 0.5, rect.center().y),
        Vec2::new(track_w, track_h),
    );
    let track_color = lerp_color(SWITCH_OFF_TRACK, BRAND_GREEN, t);
    let border = lerp_color(Color32::from_rgb(190, 201, 193), BRAND_GREEN, t);
    ui.painter().rect_filled(track_rect, CornerRadius::same(16), track_color);
    if t < 0.5 {
        let a = (1.0 - t * 2.0).clamp(0.0, 1.0);
        ui.painter().rect_stroke(
            track_rect,
            CornerRadius::same(16),
            Stroke::new(1.5_f32, border.gamma_multiply(a)),
            StrokeKind::Inside,
        );
    }
    let thumb_size = 16.0 + 8.0 * t;
    let left_center = track_rect.left() + 16.0;
    let right_center = track_rect.right() - 16.0;
    let cx = left_center + (right_center - left_center) * t;
    let thumb_color = lerp_color(Color32::from_rgb(112, 126, 117), WHITE, t);
    ui.painter().circle_filled(
        Pos2::new(cx, track_rect.center().y),
        thumb_size * 0.5,
        thumb_color,
    );
    changed
}

pub fn switch_row(ui: &mut Ui, id_source: impl Hash, label: &str, checked: &mut bool) -> bool {
    let h = 36.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::hover());
    let label_rect = Rect::from_min_max(rect.min, Pos2::new(rect.right() - 60.0, rect.bottom()));
    text_in(ui, label_rect, label, theme::regular(14.0), TEXT_PRIMARY, HAlign::Left);
    switch_in_rect(ui, rect, id_source, checked)
}

pub fn radio_row(ui: &mut Ui, id_source: impl Hash, label: &str, selected: &mut Option<String>, value: &str) -> bool {
    let h = 40.0;
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::click());
    let mut changed = false;
    if response.clicked() {
        if selected.as_deref() != Some(value) {
            *selected = Some(value.to_string());
            changed = true;
        }
    }
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let _ = id_source;
    let is_selected = selected.as_deref() == Some(value);
    let center = Pos2::new(rect.left() + 12.0, rect.center().y);
    let outer = if is_selected { BRAND_GREEN } else { TEXT_SECONDARY };
    ui.painter().circle_stroke(center, 9.0, Stroke::new(2.0_f32, outer));
    if is_selected {
        ui.painter().circle_filled(center, 4.5, BRAND_GREEN);
    }
    let text_rect = Rect::from_min_max(
        Pos2::new(rect.left() + 34.0, rect.top()),
        Pos2::new(rect.right(), rect.bottom()),
    );
    text_in(ui, text_rect, label, theme::regular(14.0), TEXT_PRIMARY, HAlign::Left);
    changed
}

pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    Color32::from_rgb(
        (a.r() as f32 + (b.r() as f32 - a.r() as f32) * t).round() as u8,
        (a.g() as f32 + (b.g() as f32 - a.g() as f32) * t).round() as u8,
        (a.b() as f32 + (b.b() as f32 - a.b() as f32) * t).round() as u8,
    )
}

pub fn draw_power_icon(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    let scale = size / 24.0;
    let cx = center.x;
    let cy = center.y;
    let stroke = Stroke::new(2.0 * scale, color);
    painter.line_segment(
        [
            Pos2::new(cx, cy - 9.0 * scale),
            Pos2::new(cx, cy + 1.0 * scale),
        ],
        stroke,
    );
    let mut pts = Vec::new();
    let radius = 8.5 * scale;
    let start = -50.0_f32.to_radians();
    let end = 230.0_f32.to_radians();
    let steps = 48;
    for i in 0..=steps {
        let a = start + (end - start) * (i as f32 / steps as f32);
        pts.push(Pos2::new(
            cx + radius * a.cos(),
            cy + radius * a.sin(),
        ));
    }
    painter.add(egui::Shape::line(pts, stroke));
}

#[derive(Clone, Copy)]
pub enum NavIcon {
    Home,
    Telegram,
    Settings,
    Logs,
}

pub fn draw_nav_icon(
    painter: &egui::Painter,
    kind: NavIcon,
    center: Pos2,
    color: Color32,
    background: Color32,
) {
    let s = 1.0_f32;
    let ox = center.x - 12.0 * s;
    let oy = center.y - 12.0 * s;
    let p = |x: f32, y: f32| Pos2::new(ox + x * s, oy + y * s);
    match kind {
        NavIcon::Home => {
            painter.add(egui::Shape::convex_polygon(
                vec![p(2.0, 12.0), p(12.0, 3.0), p(22.0, 12.0)],
                color,
                Stroke::NONE,
            ));
            painter.rect_filled(
                Rect::from_min_max(p(5.0, 12.0), p(19.0, 20.0)),
                CornerRadius::ZERO,
                color,
            );
            painter.rect_filled(
                Rect::from_min_max(p(10.0, 14.0), p(14.0, 20.5)),
                CornerRadius::ZERO,
                background,
            );
        }
        NavIcon::Telegram => {
            painter.add(egui::Shape::convex_polygon(
                vec![p(2.0, 3.0), p(23.0, 12.0), p(2.0, 21.0)],
                color,
                Stroke::NONE,
            ));
            painter.add(egui::Shape::convex_polygon(
                vec![p(2.0, 10.0), p(17.5, 12.0), p(2.0, 14.0)],
                background,
                Stroke::NONE,
            ));
        }
        NavIcon::Settings => {
            for i in 0..8 {
                let a = (i as f32) * std::f32::consts::TAU / 8.0 + 0.2;
                let r1 = 4.8;
                let r2 = 9.2;
                painter.line_segment(
                    [
                        p(12.0 + a.cos() * r1, 12.0 + a.sin() * r1),
                        p(12.0 + a.cos() * r2, 12.0 + a.sin() * r2),
                    ],
                    Stroke::new(3.2_f32, color),
                );
            }
            painter.circle_filled(p(12.0, 12.0), 6.8, color);
            painter.circle_filled(p(12.0, 12.0), 2.7, background);
        }
        NavIcon::Logs => {
            for y in [7.0_f32, 12.0, 17.0] {
                painter.rect_filled(
                    Rect::from_min_max(p(3.0, y - 1.2), p(5.4, y + 1.2)),
                    CornerRadius::same(1),
                    color,
                );
                painter.rect_filled(
                    Rect::from_min_max(p(8.0, y - 1.2), p(21.0, y + 1.2)),
                    CornerRadius::same(1),
                    color,
                );
            }
        }
    }
}

pub fn draw_back_icon(painter: &egui::Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(2.0_f32, color);
    painter.line_segment(
        [
            Pos2::new(center.x - 8.0, center.y),
            Pos2::new(center.x + 8.0, center.y),
        ],
        stroke,
    );
    painter.add(egui::Shape::line(
        vec![
            Pos2::new(center.x - 2.0, center.y - 6.0),
            Pos2::new(center.x - 8.0, center.y),
            Pos2::new(center.x - 2.0, center.y + 6.0),
        ],
        stroke,
    ));
}

pub fn measure_paragraph(ui: &Ui, text: &str, font: FontId, width: f32) -> f32 {
    let job = egui::text::LayoutJob::simple(text.to_owned(), font, Color32::WHITE, width);
    let galley = ui.fonts(|f| f.layout_job(job));
    galley.size().y
}

pub fn paragraph_centered(ui: &mut Ui, text: &str, font: FontId, color: Color32) -> f32 {
    let width = ui.available_width();
    let mut job = egui::text::LayoutJob::simple(text.to_owned(), font, color, width);
    job.halign = egui::Align::Center;
    let galley = ui.fonts(|f| f.layout_job(job));
    let h = galley.size().y;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, h), Sense::hover());
    // Centered text is laid out around x = 0, so anchor at the row center.
    ui.painter()
        .galley(Pos2::new(rect.center().x, rect.top()), galley, color);
    h
}

pub fn wrap_button_width(ui: &Ui, text: &str, font_size: f32) -> f32 {
    (text_width(ui, text, theme::medium(font_size)) + 48.0).min(ui.available_width())
}
