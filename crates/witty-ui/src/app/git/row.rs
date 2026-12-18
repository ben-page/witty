//! Shared feedback for selectable Git rows. Each line has its own room for an ellipsis.
use crate::{chrome::ChromeColors, line_text};
use egui::{Color32, FontId, Response, Ui, vec2};

pub(super) fn background(ui: &Ui, r: &Response, active: bool, c: &ChromeColors) {
    if active || r.hovered() || r.has_focus() {
        ui.painter()
            .rect_filled(r.rect, 3.0, if active { c.active } else { c.hover });
    }
    if active {
        let mut mark = r.rect.shrink2(vec2(0.0, 4.0));
        mark.set_width(2.5);
        ui.painter().rect_filled(mark, 1.0, c.accent);
    }
    if r.has_focus() {
        ui.painter().rect_stroke(
            r.rect,
            3.0,
            egui::Stroke::new(1.0, c.accent),
            egui::StrokeKind::Inside,
        );
    }
}

pub(super) fn navigation(
    ui: &mut Ui,
    title: &str,
    detail: &str,
    active: bool,
    c: &ChromeColors,
) -> Response {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 44.0), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        background(ui, &response, active, c);
        let text = |s: &str, y, font, color| {
            line_text::paint(
                ui.painter(),
                s,
                rect.left() + 10.0,
                rect.right() - 6.0,
                rect.center().y + y,
                (&font, color),
            );
        };
        text(title, -8.0, FontId::proportional(13.0), c.strong);
        text(
            detail,
            8.0,
            FontId::proportional(12.0),
            if active { c.link_text } else { c.text },
        );
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            ui.is_enabled(),
            format!("{title}, {detail}"),
        )
    });
    response
}

pub(super) fn file(
    ui: &Ui,
    response: &Response,
    active: bool,
    code: char,
    name: &str,
    color: Color32,
    c: &ChromeColors,
) {
    background(ui, response, active, c);
    let cell = response.rect.shrink2(vec2(9.0, 0.0));
    let y = cell.center().y;
    let status = code.to_string();
    line_text::paint(
        ui.painter(),
        &status,
        cell.left(),
        cell.left() + 18.0,
        y,
        (&FontId::monospace(12.0), color),
    );
    line_text::paint(
        ui.painter(),
        name,
        cell.left() + 21.0,
        cell.right(),
        y,
        (
            &FontId::proportional(13.0),
            if active { c.strong } else { c.text },
        ),
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            ui.is_enabled(),
            format!("{code} {name}"),
        )
    });
}
