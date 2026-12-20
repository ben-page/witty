//! Paging controls and visible rows for directories and comparisons.
use super::{ChromeColors, line_text, row};
use egui::{Align, FontId, Id, Layout, ScrollArea, Sense, Ui, vec2};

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
    let height = row::FILE;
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
    folder: Option<bool>,
    indent: f32,
    name: &str,
    id: Id,
    active: bool,
    c: &ChromeColors,
) -> egui::Response {
    use super::super::icons::Icon;
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), row::FILE));
    let r = ui.interact(rect, id, Sense::click());
    row::background(ui, &r, active, c);
    let cols = row::columns(rect, indent.min((rect.width() - 80.).max(0.)));
    let icon = if let Some(open) = folder {
        row::chevron(ui, cols.marker, open, c);
        Icon::Folder
    } else {
        Icon::File
    };
    icon.paint(
        ui,
        cols.icon,
        if folder.is_some() { c.link_text } else { c.dim },
    );
    line_text::paint(
        ui.painter(),
        name,
        cols.label,
        rect.right() - 4.,
        rect.center().y,
        (&FontId::proportional(13.), c.strong),
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name));
    r
}
