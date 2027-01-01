//! File Tree preferences stay visible below the scrolling rows.
use super::{Branches, ChromeColors};
use crate::app::icons::Icon;
use crate::hover::Hover as _;
use egui::{Align2, Color32, Id, Pos2, Sense, Stroke, StrokeKind, Ui, vec2};

pub(super) fn draw(ui: &mut Ui, branches: &mut Branches, c: &ChromeColors) {
    let mut sort = branches.sort();
    egui::Panel::bottom("file-tree-sort")
        .resizable(false)
        .exact_size(28.)
        .show_separator_line(false)
        .frame(egui::Frame::new().inner_margin(egui::Margin {
            top: 4,
            ..Default::default()
        }))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.;
                let (mid, ink) = toggle(ui, c, "Ignore case", &mut sort.ignore_case);
                ui.painter().text(
                    mid,
                    Align2::CENTER_CENTER,
                    "Aa",
                    crate::chrome::medium(13.),
                    ink,
                );

                let (mid, ink) = toggle(ui, c, "Folders first", &mut sort.folders_first);
                Icon::Folder.paint(ui, mid - vec2(4., 0.), ink);
                arrow(ui, mid + vec2(8., 0.), ink, -1.);

                let (mid, ink) = toggle(ui, c, "Reverse order", &mut sort.reverse);
                for (letter, y) in [("Z", -4.5), ("A", 4.5)] {
                    ui.painter().text(
                        mid + vec2(-4., y),
                        Align2::CENTER_CENTER,
                        letter,
                        crate::chrome::medium(9.),
                        ink,
                    );
                }
                arrow(ui, mid + vec2(5., 0.), ink, 1.);
            });
        });
    branches.set_sort(sort);
}

fn toggle(
    ui: &mut Ui,
    c: &ChromeColors,
    label: &'static str,
    active: &mut bool,
) -> (Pos2, Color32) {
    let (_, rect) = ui.allocate_space(vec2(30., 24.));
    let response = ui.interact(rect, Id::unique(("tree-sort", label)), Sense::click());
    if response.clicked() {
        *active = !*active;
        ui.ctx().request_repaint();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), *active, label)
    });
    let (fill, ink) = if *active {
        (c.accent, c.accent_text)
    } else if response.hovered() {
        (c.button_hover, c.text)
    } else {
        (c.button, c.text)
    };
    let edge = if response.has_focus() || response.hovered() {
        c.link_text
    } else {
        c.button_edge
    };
    ui.painter()
        .rect(rect, 5., fill, Stroke::new(1., edge), StrokeKind::Inside);
    response.hover_text(label);
    (rect.center(), ink)
}

fn arrow(ui: &Ui, mid: Pos2, ink: Color32, direction: f32) {
    let offset = vec2(0., 6. * direction);
    let tip = mid + offset;
    let stroke = Stroke::new(1.3, ink);
    ui.painter().line_segment([mid - offset, tip], stroke);
    for x in [-3., 3.] {
        ui.painter()
            .line_segment([tip, tip + vec2(x, -3. * direction)], stroke);
    }
}
