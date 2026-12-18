//! Git tab layout. The navigation column collapses on small screens. Changes and history
//! use the same patch pane, with a list-to-preview switch when the window is narrow.
//! Actions for each comparison are in `detail`.
//! The `picker` collects approval. The `navigation` module connects worktrees and terminals.

use super::{
    Action, graph,
    review::Intent,
    row,
    state::{Board, Group, View},
};
use crate::chrome::ChromeColors;
use egui::{Button, Frame, Label, Margin, Panel, RichText, ScrollArea, Ui};
use witty_protocol::{GitOpen, GitPageView, GitQuery, GitSnapshot, TabId};

mod detail;
mod navigation;
mod picker;

use navigation::Navigation;
pub(super) use navigation::{Lists, Sidebar};

const COMPACT: f32 = 595.0;
const SIDEBAR: f32 = 875.0;

fn frame(fill: egui::Color32) -> Frame {
    Frame::new()
        .fill(fill)
        .inner_margin(Margin::symmetric(10, 8))
}

pub(super) fn draw(
    ui: &mut Ui,
    mirror: &crate::mirror::Mirror,
    tab: TabId,
    view: &mut View,
    c: &ChromeColors,
) -> Option<Action> {
    ui.painter().rect_filled(ui.max_rect(), 0.0, c.well);
    let style = ui.style_mut();
    style.visuals.override_text_color = Some(c.text);
    style.visuals.widgets.inactive.bg_fill = c.button;
    style.visuals.widgets.hovered.bg_fill = c.button_hover;
    style.visuals.selection.bg_fill = c.selection;
    style.visuals.extreme_bg_color = c.field;
    style.spacing.button_padding = egui::vec2(8.0, 5.0);
    if view.board.is_none() {
        if view.authorized && view.error.is_none() {
            ui.centered_and_justified(Ui::spinner);
            return None;
        }
        return picker::draw(ui, mirror.workspace()?, tab, view, c);
    }
    let action = toolbar(ui, mirror, tab, view, c);
    contents(ui, tab, view, c, ui.available_width() < COMPACT).or(action)
}

fn more_actions(ui: &mut Ui, data: &GitSnapshot, action: &mut Option<Action>) {
    ui.menu_button("More", |ui| {
        if ui.button("Open Folder…").clicked() {
            *action = Some(Action::Open(GitOpen::Picker, false));
            ui.close();
        }
        if ui.button("Open in Another Tab").clicked() {
            *action = Some(Action::Open(GitOpen::Folder(data.root.clone()), true));
            ui.close();
        }
        if ui.button("New Terminal Here").clicked() {
            *action = Some(Action::Shell(data.root.clone()));
            ui.close();
        }
        if ui.button("Copy Path").clicked() {
            ui.ctx().copy_text(data.root.to_string());
            ui.close();
        }
    });
}

fn summary(ui: &mut Ui, data: &GitSnapshot, error: Option<&str>, c: &ChromeColors) {
    ui.horizontal_wrapped(|ui| {
        ui.colored_label(c.link_text, RichText::new(data.branch.as_str()).strong());
        if let Some(operation) = data.operation {
            use witty_protocol::GitOperationView;
            let label = match operation {
                GitOperationView::Merge => "Merge in progress",
                GitOperationView::Rebase => "Rebase paused",
                GitOperationView::CherryPick => "Cherry-pick paused",
                GitOperationView::Revert => "Revert paused",
            };
            ui.colored_label(c.warn_text, label);
        }
        if let Some((upstream, ahead, behind)) = &data.upstream {
            ui.label(format!("{upstream}   ·   {ahead} ahead   {behind} behind"));
        }
        ui.colored_label(c.dim, RichText::new("Local · read only").size(12.0));
        ui.add(Label::new(RichText::new(data.root.as_str()).color(c.dim).size(12.0)).truncate())
            .on_hover_text(data.root.as_str());
    });
    if let Some(err) = error {
        ui.colored_label(c.error_text, err);
    }
    if data.incomplete {
        ui.colored_label(c.warn_text, "Some repository entries could not be shown.");
    }
}

fn toolbar(
    ui: &mut Ui,
    mirror: &crate::mirror::Mirror,
    tab: TabId,
    view: &mut View,
    c: &ChromeColors,
) -> Option<Action> {
    let board = view.board.as_ref()?;
    let data = &board.data;
    let mut action = None;
    let width = ui.available_width();
    let nav = Navigation {
        data,
        lists: &board.lists,
        marked: view.review.marked.as_ref(),
        tab,
        page: view.page(),
        mirror,
        c,
    };
    // Allocate the full height first. All repository status and actions belong
    // to the remaining content column, even when the summary wraps.
    let wide = width >= SIDEBAR;
    if wide && view.sidebar.visible {
        if view.sidebar.popup {
            view.sidebar.dismiss();
        }
        Panel::left(("git-sidebar", tab))
            .default_size(220.0)
            .size_range(184.0..=(width * 0.32))
            .resizable(true)
            .frame(frame(c.card))
            .show(ui, |ui| {
                action = nav.draw(ui, &mut view.sidebar);
            });
    }
    let compact = ui.available_width() < COMPACT;
    let preferred = nav.source();
    Panel::top(("git-toolbar", tab))
        .resizable(false)
        .frame(frame(c.card_header))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if wide {
                    if ui
                        .selectable_label(view.sidebar.visible, "Sidebar")
                        .clicked()
                    {
                        view.sidebar.visible = !view.sidebar.visible;
                        view.sidebar.dismiss();
                    }
                } else if let Some(a) = nav.popup(ui, &mut view.sidebar) {
                    action = Some(a);
                }
                if ui
                    .add_enabled(view.review.can_go(true), Button::new("Back"))
                    .clicked()
                {
                    action = Some(Action::Review(Intent::Back));
                }
                if ui
                    .add_enabled(view.review.can_go(false), Button::new("Forward"))
                    .clicked()
                {
                    action = Some(Action::Review(Intent::Forward));
                }
                if let Some(t) = preferred
                    && ui.button("Go to Terminal").clicked()
                {
                    action = Some(Action::Focus(t));
                }
                if ui.button("Refresh").clicked() {
                    action = Some(Action::Review(Intent::Refresh));
                }
                if view.pending.is_some() || view.preparing.is_some() {
                    ui.spinner();
                }
                if compact
                    && ui
                        .button(if view.compact_patch {
                            "Show list"
                        } else {
                            "Show diff"
                        })
                        .clicked()
                {
                    view.compact_patch = !view.compact_patch;
                }
                more_actions(ui, data, &mut action);
            });
            summary(ui, data, view.error.as_deref(), c);
            if view.review.moved && nav.page == GitPageView::History {
                ui.colored_label(
                    c.warn_text,
                    "Repository refs changed. Choose Refresh to see the latest history.",
                );
            }
        });
    action
}

fn contents(
    ui: &mut Ui,
    tab: TabId,
    view: &mut View,
    c: &ChromeColors,
    compact: bool,
) -> Option<Action> {
    let board = view.board.as_ref()?;
    let data = &board.data;
    let page = view.page();
    let selection = view.selected();
    let mut picked = None;
    if !compact || !view.compact_patch {
        let mut list = |ui: &mut Ui| {
            if page == GitPageView::History {
                if matches!(selection, Some(GitQuery::History(_))) {
                    if view.error.is_none() {
                        ui.spinner();
                    }
                    return;
                }
                let input = graph::Input {
                    data,
                    page: view.review.page.as_deref(),
                    selected: view.review.here.commit.as_deref(),
                    marked: view.review.marked.as_deref(),
                    reveal: std::mem::take(&mut view.reveal),
                };
                picked = graph::draw(ui, &mut view.history, input, c).map(Action::Review);
            } else {
                picked = changes(ui, board, view.generation, selection.as_ref(), c);
            }
        };
        if compact {
            egui::CentralPanel::default()
                .frame(frame(c.well))
                .show(ui, list);
        } else if page == GitPageView::History {
            let h = ui.available_height();
            Panel::top(("git-history", tab))
                .resizable(true)
                .default_size(h * 0.44)
                .size_range(76.0..=(h - 184.0).max(76.0))
                .frame(frame(c.field))
                .show(ui, |ui| {
                    // The spinner, an empty search and a full page all keep the user's divider.
                    ui.set_min_height(ui.available_height());
                    list(ui);
                });
        } else {
            Panel::left(("git-paths", tab))
                .resizable(true)
                .default_size(260.0)
                .size_range(170.0..=(ui.available_width() * 0.54).max(170.0))
                .frame(frame(c.field))
                .show(ui, list);
        }
    }
    if !compact || view.compact_patch {
        egui::CentralPanel::default()
            .frame(frame(c.well))
            .show(ui, |ui| {
                if let Some(action) = detail::draw(ui, view, selection.as_ref(), c) {
                    picked = Some(action);
                }
            });
    }
    if matches!(picked, Some(Action::Read(_))) {
        view.compact_patch = true;
    }
    picked
}

fn changes(
    ui: &mut Ui,
    b: &Board,
    generation: u64,
    selected: Option<&GitQuery>,
    c: &ChromeColors,
) -> Option<Action> {
    if b.changes.is_empty() {
        ui.strong("Working tree clean");
        ui.label("Select History to inspect a commit.");
        return None;
    }
    let mut picked = None;
    ScrollArea::vertical().id_salt("git-files").show(ui, |ui| {
        let mut offset = 0;
        for group in [Group::Conflicts, Group::Unstaged, Group::Staged] {
            let count = b.changes[offset..]
                .iter()
                .take_while(|change| change.group == group)
                .count();
            if count == 0 {
                continue;
            }
            ui.strong(format!("{}   {count}", group.label()));
            ui.add_space(5.0);
            let row_height = 26.0;
            let step = row_height + ui.spacing().item_spacing.y;
            let top = ui.next_widget_position().y;
            let (rect, _) = ui.allocate_exact_size(
                egui::vec2(
                    ui.available_width(),
                    f32::from(u16::try_from(count).unwrap_or_default()) * step,
                ),
                egui::Sense::hover(),
            );
            for (i, change) in b.changes[offset..offset + count].iter().enumerate() {
                let mut cell = rect;
                cell.set_top(top + f32::from(u16::try_from(i).unwrap_or_default()) * step);
                cell.set_height(row_height);
                if !ui.is_rect_visible(cell) {
                    continue;
                }
                let file = &b.data.files[change.row as usize];
                let code = if file.conflict {
                    'U'
                } else {
                    char::from(file.xy[usize::from(group != Group::Staged)])
                };
                let q = change.query();
                let name = file.original.as_ref().map_or_else(
                    || file.path.to_string(),
                    |from| format!("{from} → {}", file.path),
                );
                let color = match code {
                    'A' | '?' => c.status_text.done,
                    'U' | 'D' => c.error_text,
                    _ => c.text,
                };
                let id = ui.scope_id().with((group.label(), file.path.as_str()));
                let response = ui.interact(cell, id, egui::Sense::click());
                row::file(ui, &response, selected == Some(&q), code, &name, color, c);
                response.context_menu(|ui| {
                    if let Some(action) = detail::working(ui, &b.data, generation, change.row, None)
                    {
                        picked = Some(action);
                        ui.close();
                    }
                });
                if response.on_hover_text(name).clicked() {
                    picked = Some(Action::Read(q));
                }
            }
            offset += count;
            ui.add_space(10.0);
        }
    });
    picked
}
