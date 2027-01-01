//! Scroll style's edge controls and tab picker. The fades cover the tabs
//! visually. Only the strip between them accepts tab interactions.

use egui::{Color32, Direction, Popup, Rect, Sense, Shape, Stroke, Ui, vec2};

use super::{GAP, TAB_H, TabBarModel, paint_pill};
use crate::chrome::ChromeColors;
use crate::command::Command;
use crate::hover::Hover as _;
use crate::menus::{menu_row_height, opens_at_row, opens_upward, popup_wanted};

pub(super) const PICKER_WIDTH: f32 = TAB_H + GAP;

/// Keep a usable strip between the arrows even in a narrow window.
pub(super) fn edge_width(width: f32) -> f32 {
    TAB_H.min(width * 0.25)
}

/// Reuse the gradient meshes while the strip and colour scheme stay put.
#[derive(Default)]
pub(super) struct Fades([Option<(Rect, Color32, Shape)>; 2]);

/// The part of the scrolling row that can take clicks and drops. The
/// content starts at the cursor, already translated by the scroll area.
pub(super) fn uncovered(ui: &Ui, widths: &[f32], wrap: bool) -> (Rect, f32) {
    let mut view = ui.clip_rect();
    if wrap {
        return (view, 0.0);
    }
    let width = edge_width(view.width());
    let start = ui.cursor().left();
    if start < view.left() - 0.5 {
        view.min.x += width;
    }
    if start + widths.iter().sum::<f32>() > view.right() + 0.5 {
        view.max.x -= width;
    }
    // Allow for either arrow when scrolling a selected tab into view.
    (view, width)
}

impl Fades {
    pub(super) fn draw(&mut self, ui: &Ui, clear: Rect, colors: &ChromeColors) {
        let clip = ui.clip_rect();
        let y = ui.min_rect().y_range();
        for (i, (x, name, sign, direction)) in [
            (
                clip.left()..=clear.left(),
                "Scroll tabs left",
                -1.0,
                Direction::LeftToRight,
            ),
            (
                clear.right()..=clip.right(),
                "Scroll tabs right",
                1.0,
                Direction::RightToLeft,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let rect = Rect::from_x_y_ranges(x, y);
            if !rect.is_positive() {
                continue;
            }
            let response = ui.interact(rect, ui.scope_id().with(name), Sense::CLICK | Sense::DRAG);
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
            let center = rect.center() + vec2(sign * rect.width() * 0.15, 0.0);
            let fill = if response.hovered() {
                colors.tab_hover
            } else {
                colors.well
            };
            let mut fade = rect;
            if i == 0 {
                fade.min.x += rect.width() * 0.55;
            } else {
                fade.max.x -= rect.width() * 0.55;
            }
            let solid = Rect::from_x_y_ranges(
                if i == 0 {
                    rect.left()..=fade.left()
                } else {
                    fade.right()..=rect.right()
                },
                y,
            );
            let painter = ui.painter();
            painter.rect_filled(solid, 0.0, fill);
            let cached = &mut self.0[i];
            if cached
                .as_ref()
                .is_some_and(|(r, c, _)| *r != fade || *c != fill)
            {
                *cached = None;
            }
            let (_, _, gradient) = cached.get_or_insert_with(|| {
                (
                    fade,
                    fill,
                    Shape::gradient_rect(fade, direction, [fill, Color32::TRANSPARENT]),
                )
            });
            painter.add(gradient.clone());
            let ink = if response.hovered() {
                colors.tab_text
            } else {
                colors.text
            };
            chevron(painter, center, vec2(sign, 0.0), ink);
            if response.clicked() {
                ui.scroll_with_delta(vec2(-sign * clear.width() * 0.8, 0.0));
            }
        }
    }
}

fn chevron(painter: &egui::Painter, at: egui::Pos2, dir: egui::Vec2, ink: Color32) {
    for side in [-1.0, 1.0] {
        painter.line_segment(
            [at + dir * 2.5, at - dir * 2.5 + dir.rot90() * side * 5.0],
            Stroke::new(1.7, ink),
        );
    }
}

/// The down arrow before "+ New". Long lists scroll inside the window,
/// upward from a bottom tab bar. Only visible rows build widgets.
pub(super) fn picker(ui: &mut Ui, model: &TabBarModel<'_>) -> Option<Command> {
    let (rect, button) = ui.allocate_exact_size(vec2(TAB_H, TAB_H), Sense::click());
    ui.add_space(GAP);
    let id = Popup::default_response_id(&button);
    let open = Popup::is_id_open(ui.ctx(), id);
    paint_pill(
        ui.painter(),
        rect,
        false,
        button.hovered() || open,
        model.colors,
    );
    chevron(
        ui.painter(),
        rect.center(),
        vec2(0.0, 1.0),
        model.colors.tab_text,
    );
    button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "All tabs"));
    let button = button.hover_ui(|ui| {
        ui.label("All tabs");
    });
    if !popup_wanted(&button, id) {
        return None;
    }
    let window = ui.ctx().content_rect();
    let (align, room) = if opens_upward(rect, window) {
        (egui::RectAlign::TOP_END, rect.top() - window.top())
    } else {
        (egui::RectAlign::BOTTOM_END, window.bottom() - rect.bottom())
    };
    let mut picked = None;
    let popup = crate::chrome::menu_styles(ui.ctx(), model.colors).popup;
    Popup::menu(&button)
        .align(align)
        .align_alternatives(&[])
        .style(popup)
        .width(300.0_f32.min(window.width()))
        .show(|ui| {
            let row = menu_row_height(ui);
            let height = (room - row).max(0.0);
            ui.set_max_height(height);
            ui.set_min_width(ui.available_width());
            let row_height = row - ui.spacing().item_spacing.y;
            let list = egui::ScrollArea::vertical()
                .max_height(height)
                .min_scrolled_height(0.0);
            opens_at_row(ui, list, height, model.active).show_rows(
                ui,
                row_height,
                model.tabs.len(),
                |ui, rows| {
                    for i in rows {
                        let tab = &model.tabs[i];
                        let title = if tab.title.is_empty() {
                            "Terminal"
                        } else {
                            &tab.title
                        };
                        let entry = egui::Button::selectable(i == model.active, title).truncate();
                        if ui
                            .add_sized(vec2(ui.available_width(), row_height), entry)
                            .clicked()
                        {
                            picked = Some(Command::SelectTab(tab.id));
                            ui.close();
                        }
                    }
                },
            );
        });
    picked
}
