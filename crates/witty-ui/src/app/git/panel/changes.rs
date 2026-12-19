//! Each pane has its own scroll position and a fixed header. A partially staged path
//! gets two independent rows with different comparisons and staging commands.
//! The `tree` module flattens expanded folders for virtual scrolling.
//! The `selection` module tracks the visible range and selected paths.
mod selection;
mod tree;
use super::super::{
    manage, row, stage,
    state::{Board, Change, Group},
};
use super::{Action, detail, write};
use egui::{Align, Layout, Panel, Ui};
use selection::{Pane, Selection};
pub(in crate::app::git) use tree::Tree;

#[derive(Default)]
pub(in crate::app::git) struct Paths {
    panes: [Pane; 2],
    selection: Selection,
    filter: String,
    flat: bool,
}

pub(super) fn draw(
    ui: &mut Ui,
    b: &Board,
    cx: &write::Context<'_>,
    state: &mut write::State,
    paths: &mut Paths,
) -> Option<Action> {
    let split = b
        .changes
        .partition_point(|change| change.group != Group::Staged);
    let (unstaged, staged) = b.changes.split_at(split);
    ui.spacing_mut().item_spacing.y = 0.;
    let mut changed = false;
    if ui.available_height() > 200. || !paths.filter.is_empty() {
        egui::Frame::new().inner_margin(6.).show(ui, |ui| {
            ui.horizontal(|ui| {
                changed = ui
                    .add(
                        egui::TextEdit::singleline(&mut paths.filter)
                            .hint_text("Filter files…")
                            .desired_width((ui.available_width() - 64.).max(48.)),
                    )
                    .changed();
                if ui
                    .button(if paths.flat { "Tree" } else { "List" })
                    .clicked()
                {
                    paths.flat = !paths.flat;
                    changed = true;
                }
            });
        });
    }
    let filter = paths.filter.trim().to_lowercase();
    let selection = &mut paths.selection;
    for (i, (pane, rows)) in paths.panes.iter_mut().zip([unstaged, staged]).enumerate() {
        if changed {
            pane.tree.invalidate();
        }
        if pane.load(cx, rows, &filter, paths.flat, i == 1) && selection.pane() == i {
            selection.reconcile(cx.data, &pane.order);
        }
    }
    if selection.modified
        && !state.active()
        && !egui::Popup::is_any_open(ui.ctx())
        && ui.input(|i| i.key_pressed(egui::Key::Escape))
    {
        selection.clear();
    }
    let height = ui.available_height();
    let mut picked = None;
    let split = Panel::top(("unstaged", cx.tab))
        .resizable(true)
        .default_size(height * 0.5)
        .size_range(70.0..=(height - 102.0).max(70.0))
        .frame(egui::Frame::NONE)
        .show(ui, |ui| {
            ui.set_min_height(ui.available_height());
            picked = pane(
                ui,
                cx,
                state,
                unstaged,
                false,
                &mut paths.panes[0],
                selection,
            );
        });
    let edge = split.response.rect;
    let hover = ui.rect_contains_pointer(egui::Rect::from_x_y_ranges(
        edge.x_range(),
        edge.bottom() - 5. ..=edge.bottom() + 5.,
    ));
    ui.painter().hline(
        edge.x_range(),
        edge.bottom(),
        egui::Stroke::new(2., if hover { cx.c.accent } else { cx.c.button_edge }),
    );
    pane(ui, cx, state, staged, true, &mut paths.panes[1], selection).or(picked)
}

fn pane(
    ui: &mut Ui,
    cx: &write::Context<'_>,
    state: &mut write::State,
    rows: &[Change],
    staged: bool,
    pane: &mut Pane,
    selection: &mut Selection,
) -> Option<Action> {
    let title = if staged { "Staged" } else { "Unstaged" };
    let mut picked = None;
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(8, 5))
        .fill(cx.c.card_header)
        .stroke(egui::Stroke::new(1., cx.c.divider))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                let heading = egui::RichText::new(format!("{title}   {}", rows.len()))
                    .color(cx.c.strong)
                    .strong()
                    .size(14.);
                ui.add(egui::Label::new(heading).sense(egui::Sense::click()))
                    .context_menu(|ui| {
                        if selection.active(staged)
                            && !state.active()
                            && let Some(intent) = stage::State::bulk(ui, cx, staged)
                        {
                            picked = Some(intent.into());
                            ui.close();
                        }
                        if ui
                            .add_enabled(!state.active(), egui::Button::new("Choose files…"))
                            .clicked()
                        {
                            state.stage.choose(cx);
                            ui.close();
                        }
                    });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    picked = ui
                        .add_enabled_ui(!state.active(), |ui| {
                            if selection.active(staged) {
                                selection.button(ui, cx, true)
                            } else {
                                stage::State::bulk(ui, cx, staged)
                            }
                        })
                        .inner
                        .map(Action::from)
                        .or(picked.take());
                });
            });
        });
    ui.add_space(3.);
    if rows.is_empty() {
        ui.weak(if cx.data.files.is_empty() && !staged {
            "Working tree clean"
        } else if staged {
            "No staged files"
        } else {
            "No unstaged files"
        });
        return picked;
    }
    let path = |index: usize| cx.data.files[rows[index].row as usize].path.as_str();
    let mut list = List {
        cx,
        state,
        order: &pane.order,
        selection,
    };
    pane.tree.show(
        ui,
        ("files", cx.tab, title),
        cx.c,
        path,
        |ui, index, rect, leaf| {
            picked = list.file(ui, &rows[index], rect, leaf).or(picked.take());
        },
    );
    picked
}

struct List<'a, 'b> {
    cx: &'a write::Context<'b>,
    state: &'a mut write::State,
    order: &'a [u32],
    selection: &'a mut Selection,
}

impl List<'_, '_> {
    fn menu(&mut self, ui: &mut Ui, row: u32, staged: bool) -> Option<Action> {
        let cx = self.cx;
        let path = cx.data.files[row as usize].path.as_str();
        let multiple = self.selection.multiple(staged, path);
        if !multiple {
            if let Some(action) = detail::working(ui, cx.data, cx.generation, row, None) {
                return Some(action);
            }
            ui.separator();
        }
        if let Some(intent) = self.selection.file_actions(ui, self.state, cx, row, staged) {
            return Some(intent.into());
        }
        if !multiple && !self.state.active() && !cx.data.files[row as usize].conflict {
            ui.separator();
            if let Some(intent) = stage::State::bulk(ui, cx, staged) {
                return Some(intent.into());
            }
        }
        ui.separator();
        let labels = if multiple {
            ["Copy relative paths", "Copy full paths"]
        } else {
            ["Copy relative path", "Copy full path"]
        };
        for (full, label) in [false, true].into_iter().zip(labels) {
            if ui.button(label).clicked() {
                let format_path = |p: &str| {
                    if full {
                        format!("{}/{}", cx.data.root.trim_end_matches('/'), p)
                    } else {
                        p.to_owned()
                    }
                };
                let text = if multiple {
                    self.order
                        .iter()
                        .map(|&r| cx.data.files[r as usize].path.as_str())
                        .filter(|p| self.selection.includes(staged, p))
                        .map(format_path)
                        .collect::<Vec<_>>()
                        .join("\n")
                } else {
                    format_path(path)
                };
                ui.ctx().copy_text(text);
                ui.close();
            }
        }
        None
    }

    fn file(
        &mut self,
        ui: &mut Ui,
        change: &Change,
        cell: egui::Rect,
        leaf: &str,
    ) -> Option<Action> {
        let mut picked = None;
        let cx = self.cx;
        let (selected, c) = (cx.selected.as_ref(), cx.c);
        let group = change.group;

        let staged = group == Group::Staged;
        let file = &cx.data.files[change.row as usize];
        let code = if file.conflict {
            'U'
        } else {
            char::from(file.xy[usize::from(group != Group::Staged)])
        };
        let q = change.query();
        let name = file.original.as_ref().map_or_else(
            || file.path.to_string(),
            |from| format!("{from} to {}", file.path),
        );
        let color = match code {
            'A' | '?' => c.status_text.done,
            'U' | 'D' => c.error_text,
            _ => c.text,
        };
        let id = ui.scope_id().with((group.label(), file.path.as_str()));
        let response = ui.interact(cell, id, egui::Sense::click());
        row::file(
            ui,
            &response,
            self.selection
                .highlighted(staged, &file.path, selected == Some(&q)),
            code,
            if file.original.is_some() { &name } else { leaf },
            color,
            c,
        );
        response.context_menu(|ui| {
            super::super::context::popup(ui, |ui| {
                picked = self.menu(ui, change.row, staged);
                if picked.is_some() {
                    ui.close();
                }
            });
        });
        let response = response.on_hover_ui(|ui| {
            ui.label(name);
            if !file.conflict {
                ui.weak("Ctrl/Cmd-click to toggle. Shift-click to select a range.");
                ui.weak(if staged {
                    "Enter to unstage."
                } else {
                    "Enter to stage. Delete to review discard or deletion."
                });
            }
        });
        if response.has_focus() && !self.state.active() && !egui::Popup::is_any_open(ui.ctx()) {
            use egui::{Key, Modifiers};
            if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::A)) {
                self.selection.all(cx, self.order, staged);
            }
            for key in [Key::Enter, Key::Delete] {
                if ui.input_mut(|i| i.consume_key(Modifiers::NONE, key)) {
                    return self
                        .selection
                        .shortcut(cx, change.row, staged, key == Key::Delete)
                        .map(Action::from);
                }
            }
        }
        if response.clicked() {
            response.request_focus();
            let mods = ui.input(|i| i.modifiers);
            let query = self
                .selection
                .click(cx, self.order, change.row, staged, mods);
            if response.double_clicked()
                && !self.selection.modified
                && !self.state.active()
                && !file.conflict
            {
                return stage::State::toggle(cx, change.row, staged).map(Action::from);
            }
            return Some(Action::Read(query));
        }
        picked
    }
}

impl Paths {
    pub(super) fn selecting(&self) -> bool {
        self.selection.modified
    }

    pub(super) fn file_actions(
        &self,
        ui: &mut Ui,
        state: &mut write::State,
        cx: &write::Context<'_>,
        row: u32,
        staged: bool,
    ) -> Option<write::Intent> {
        self.selection.file_actions(ui, state, cx, row, staged)
    }
}

pub(super) fn footer(
    ui: &mut Ui,
    cx: &write::Context<'_>,
    state: &mut write::State,
) -> Option<Action> {
    let mut picked = None;
    let conflicts = cx.data.files.iter().any(|f| f.conflict);
    ui.add_enabled_ui(!state.active(), |ui| {
        let tall = ui.available_height() >= 112.;
        state.stage.message(ui, cx, tall);
        ui.horizontal(|ui| {
            state.stage.amend(ui, cx);
            if ui.available_width() > 305. && ui.button("Choose files…").clicked() {
                state.stage.choose(cx);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = state.stage.commit_label(cx);
                if ui
                    .add_enabled(
                        !conflicts,
                        egui::Button::new(egui::RichText::new(label).color(cx.c.accent_text))
                            .fill(cx.c.accent),
                    )
                    .on_disabled_hover_text("Resolve conflicts before committing.")
                    .clicked()
                {
                    picked = state.stage.compose().map(Action::from);
                }
                if ui
                    .add_enabled(!conflicts, egui::Button::new("Stash…"))
                    .clicked()
                {
                    state.manage.open(cx, manage::Page::Save, None);
                }
            });
        });
    });
    picked
}
