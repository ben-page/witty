//! Git tab layout. The navigation column collapses on small screens. Changes and history
//! use the same patch pane, with a list-to-preview switch when the window is narrow.
//! The `picker` collects approval. The `navigation` module connects worktrees and terminals.

use super::{
    Action, graph, row,
    state::{Board, Group, View},
};
use crate::chrome::ChromeColors;
use egui::{Button, Frame, Label, Margin, Panel, RichText, ScrollArea, TextEdit, Ui};
use witty_protocol::{
    GitOpen, GitPageView, GitQuery, GitSnapshot, TabContentView, TabId, WorkspaceView,
};

mod navigation;
mod picker;

use navigation::{matching, navigation};

const COMPACT: f32 = 595.0;
const SIDEBAR: f32 = 875.0;

fn frame(fill: egui::Color32) -> Frame {
    Frame::new()
        .fill(fill)
        .inner_margin(Margin::symmetric(10, 8))
}

pub(super) fn draw(
    ui: &mut Ui,
    ws: &WorkspaceView,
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
        return picker::draw(ui, ws, view, c);
    }
    let compact = ui.available_width() < COMPACT;
    let action = toolbar(ui, ws, tab, view, c);
    contents(ui, tab, view, c, compact).or(action)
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
        ui.add(Label::new(RichText::new(data.root.as_str()).color(c.dim).small()).truncate())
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
    ws: &WorkspaceView,
    tab: TabId,
    view: &mut View,
    c: &ChromeColors,
) -> Option<Action> {
    let board = view.board.as_ref()?;
    let data = &board.data;
    let mut action = None;
    let width = ui.available_width();
    let compact = width < COMPACT;
    let page = view.page();

    let source = ws
        .tabs
        .get(ws.active_tab as usize)
        .and_then(|t| match t.content {
            TabContentView::Git { source, .. } => source,
            TabContentView::Terminals { .. } => None,
        });
    let preferred = matching(ws, data)
        .find(|t| Some(t.id) == source)
        .map(|t| t.id);
    Panel::top(("git-toolbar", tab))
        .resizable(false)
        .frame(frame(c.card_header))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let label = format!("Changes  {}", data.files.len());
                if ui
                    .add_enabled(
                        !data.bare,
                        Button::selectable(page == GitPageView::Changes, label),
                    )
                    .clicked()
                {
                    action = Some(Action::Page(GitPageView::Changes));
                }
                if ui
                    .selectable_label(page == GitPageView::History, "History")
                    .clicked()
                {
                    action = Some(Action::Page(GitPageView::History));
                }
                ui.separator();
                if width >= SIDEBAR {
                    if ui.selectable_label(view.sidebar, "Worktrees").clicked() {
                        view.sidebar = !view.sidebar;
                    }
                } else {
                    ui.menu_button("Worktrees", |ui| {
                        ui.set_max_width(330.0);
                        if let Some(a) = navigation(ui, ws, data, preferred, c) {
                            action = Some(a);
                            ui.close();
                        }
                    });
                }
                if let Some(t) = preferred
                    && ui.button("Go to Terminal").clicked()
                {
                    action = Some(Action::Focus(t));
                }
                if ui.button("Refresh").clicked() {
                    action = Some(Action::Read(GitQuery::Refresh));
                }
                if view.pending.is_some() {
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
        });
    if width >= SIDEBAR && view.sidebar {
        Panel::left(("git-worktrees", tab))
            .default_size(200.0)
            .size_range(150.0..=(width * 0.32))
            .resizable(true)
            .frame(frame(c.card))
            .show(ui, |ui| {
                if let Some(a) = navigation(ui, ws, data, preferred, c) {
                    action = Some(a);
                }
            });
    }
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
        let list = |ui: &mut Ui| {
            if page == GitPageView::History {
                ui.horizontal(|ui| {
                    ui.strong(if data.more_commits {
                        "History · first 128"
                    } else {
                        "History"
                    });
                    ui.add(
                        TextEdit::singleline(&mut view.search)
                            .hint_text("Filter this page by message, author, ref or ID")
                            .desired_width(ui.available_width()),
                    );
                });
                ui.add_space(4.0);
                picked = graph::draw(ui, board, selection.as_ref(), &view.search, c);
            } else {
                picked = changes(ui, board, selection.as_ref(), c);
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
                .size_range(76.0..=(h - 100.0).max(76.0))
                .frame(frame(c.field))
                .show(ui, list);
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
                comparison(ui, view, board, selection.as_ref(), c);
            });
    }
    if picked.is_some() {
        view.compact_patch = true;
        return picked;
    }
    None
}

fn changes(
    ui: &mut Ui,
    b: &Board,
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

fn comparison(ui: &mut Ui, v: &View, b: &Board, choice: Option<&GitQuery>, c: &ChromeColors) {
    let (title, key) = match choice {
        Some(GitQuery::File { row, staged }) => {
            let file = &b.data.files[*row as usize];
            let base = if *staged {
                "HEAD → Index"
            } else if file.conflict {
                "Conflict"
            } else if file.xy == *b"??" {
                "New file"
            } else {
                "Index → Working tree"
            };
            (format!("{base}   ·   {}", file.path), file.path.as_str())
        }
        Some(GitQuery::Commit(row)) => {
            let commit = &b.data.commits[*row as usize];
            let merge = if commit.parents.len() > 1 {
                "   ·   first parent"
            } else {
                ""
            };
            (format!("{}{merge}", commit.subject), commit.oid.as_str())
        }
        _ => {
            ui.colored_label(c.dim, "Select a file or commit to inspect its changes.");
            return;
        }
    };
    ui.horizontal(|ui| {
        let copy = ui.add_enabled(v.preview.is_some(), Button::new("Copy"));
        if copy.clicked()
            && let Some(patch) = &v.preview
        {
            patch.copy(ui);
        }
        ui.add(Label::new(RichText::new(&title).strong()).truncate())
            .on_hover_text(title);
    });
    ui.separator();
    if let Some(patch) = &v.preview {
        patch.draw(
            ui,
            (
                "git-patch",
                key,
                matches!(choice, Some(GitQuery::File { staged: true, .. })),
            ),
            c,
        );
    } else if v.error.is_none() {
        ui.spinner();
    }
}
