//! Paging controls and visible rows for directories and comparisons.
use super::{ChromeColors, line_text, row};
use egui::{Align, Color32, FontId, Layout, ScrollArea, Sense, Ui, vec2};

pub(super) fn pager(ui: &mut Ui, page: u16, more: bool) -> Option<u16> {
    if page == 0 && !more {
        return None;
    }
    ui.horizontal(|ui| {
        let previous = ui.add_enabled(page > 0, egui::Button::new("Previous"));
        ui.label(format!("Page {}", u32::from(page) + 1));
        let next = ui.add_enabled(more, egui::Button::new("Next"));
        if previous.clicked() {
            page.checked_sub(1)
        } else if next.clicked() {
            page.checked_add(1)
        } else {
            None
        }
    })
    .inner
}

pub(super) fn list(
    ui: &mut Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    count: usize,
    mut draw: impl FnMut(&mut Ui, usize),
) {
    let height = ui.spacing().interact_size.y.max(28.0);
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.spacing_mut().button_padding.y = 2.0;
    ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink(false)
        .show_rows(ui, height, count, |ui, visible| {
            for i in visible {
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), height),
                    Layout::left_to_right(Align::Center),
                    |ui| draw(ui, i),
                );
            }
        });
}

pub(super) fn listing(
    ui: &mut Ui,
    (kind, ink): (&str, Color32),
    name: &str,
    detail: &str,
    c: &ChromeColors,
) -> egui::Response {
    let width = (ui.available_width() - 72.0).max(12.0);
    let (rect, r) = ui.allocate_exact_size(vec2(width, ui.available_height()), Sense::click());
    row::background(ui, &r, false, c);
    let y = rect.center().y;
    let paint = |text: &str, from, to, font, color| {
        line_text::paint(ui.painter(), text, from, to, y, (&font, color));
    };
    let start = rect.left() + (width * 0.38).min(88.0);
    let end = if width > 430.0 {
        rect.right() - 142.0
    } else {
        rect.right()
    };
    paint(
        kind,
        rect.left() + 5.0,
        start - 6.0,
        FontId::proportional(12.0),
        ink,
    );
    paint(name, start, end, FontId::proportional(13.0), c.strong);
    if end < rect.right() {
        paint(
            detail,
            end + 8.0,
            rect.right(),
            FontId::monospace(12.0),
            c.dim,
        );
    }
    r.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            ui.is_enabled(),
            format!("{kind} {name}, {detail}"),
        )
    });
    r
}
