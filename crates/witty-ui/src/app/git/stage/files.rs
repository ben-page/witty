//! Per-row commands, bulk staging and a board-scoped picker for mixed working files.

use super::{Context, Intent, Request, State};
use crate::hover::Hover as _;
use egui::{Button, Label, ScrollArea, Ui};
use std::collections::BTreeSet;
use witty_core::git::stage::Action as Operation;
use witty_protocol::{GitFile, GitSnapshot, WireVec, review::PathKey, write::stage::Action};

fn accepts(file: &GitFile, action: Action) -> bool {
    !file.is_untracked_directory() && Operation::from(action).accepts(file.xy, file.conflict)
}

pub(super) fn count(data: &GitSnapshot, action: Action) -> usize {
    data.files
        .iter()
        .filter(|file| accepts(file, action))
        .count()
}

fn send(generation: u64, action: Action, rows: impl Iterator<Item = usize>) -> Option<Intent> {
    let paths = rows
        .map(|r| Some(PathKey::status(generation, u32::try_from(r).ok()?, false)))
        .collect::<Option<Vec<_>>>()?;
    if paths.is_empty() {
        return None;
    }
    Some(Intent::Stage(Request::Files {
        action,
        paths: WireVec::try_new(paths).ok()?,
    }))
}

fn matching(data: &GitSnapshot, action: Action) -> impl Iterator<Item = (usize, &GitFile)> {
    data.files
        .iter()
        .enumerate()
        .filter(move |(_, f)| accepts(f, action))
}

pub(super) struct Picker {
    generation: u64,
    action: Action,
    checked: BTreeSet<usize>,
}

impl Picker {
    fn new(generation: u64) -> Self {
        Self {
            generation,
            action: Action::Stage,
            checked: BTreeSet::new(),
        }
    }

    fn tabs(&mut self, ui: &mut Ui) {
        let before = self.action;
        ui.horizontal_wrapped(|ui| {
            for (action, title) in [
                (Action::Stage, "Stage"),
                (Action::Unstage, "Unstage"),
                (Action::Discard, "Discard edits"),
                (Action::Delete, "Delete untracked"),
            ] {
                super::super::write::mode(ui, &mut self.action, action, title);
            }
        });
        if self.action != before {
            self.checked.clear();
        }
    }

    fn rows(&mut self, ui: &mut Ui, data: &GitSnapshot) {
        let choices = matching(data, self.action).collect::<Vec<_>>();
        if choices.is_empty() {
            ui.label("No eligible files in this group.");
            return;
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("Select all").clicked() {
                self.checked.extend(choices.iter().map(|(i, _)| *i));
            }
            if ui.button("Clear").clicked() {
                self.checked.clear();
            }
            ui.label(format!(
                "{} of {} selected",
                self.checked.len(),
                choices.len()
            ));
        });
        let height = ui.spacing().interact_size.y;
        ScrollArea::vertical().max_height(290.0).show_rows(
            ui,
            height,
            choices.len(),
            |ui, visible| {
                for &(i, file) in &choices[visible] {
                    let mut on = self.checked.contains(&i);
                    ui.horizontal(|ui| {
                        let changed = ui.checkbox(&mut on, "").changed();
                        let path = if let Some(original) = &file.original {
                            format!("{original} → {}", file.path)
                        } else {
                            file.path.to_string()
                        };
                        let label = ui
                            .add(Label::new(&path).truncate().sense(egui::Sense::click()))
                            .hover_text(path);
                        if label.clicked() {
                            on = !on;
                        }
                        if changed || label.clicked() {
                            if on {
                                self.checked.insert(i);
                            } else {
                                self.checked.remove(&i);
                            }
                        }
                    });
                }
            },
        );
    }

    pub(super) fn draw(
        &mut self,
        ui: &mut Ui,
        cx: &Context<'_>,
        footer: &mut super::Footer<'_, ()>,
    ) {
        ui.heading("Choose files");
        if self.generation != cx.generation {
            ui.colored_label(
                cx.c.warn_text,
                "The working copy changed. Reopen the file picker.",
            );
            return;
        }
        self.tabs(ui);
        if matches!(self.action, Action::Delete | Action::Discard) {
            let text = if self.action == Action::Delete {
                "Move the selected untracked files to desktop Trash."
            } else {
                "Replace unstaged edits with the indexed files."
            };
            ui.colored_label(cx.c.warn_text, text);
        }
        ui.add_space(6.);
        self.rows(ui, cx.data);
        ui.add_space(6.);
        let label = match self.action {
            Action::Stage => "Stage selected",
            Action::Unstage => "Unstage selected",
            Action::Discard | Action::Delete | Action::DeleteFolder(_) => "Review selection",
        };
        footer.review(label, (!self.checked.is_empty()).then_some(()));
    }

    pub(super) fn submit(&self) -> Option<Intent> {
        send(self.generation, self.action, self.checked.iter().copied())
    }
}

impl State {
    pub(in crate::app::git) fn bulk(ui: &mut Ui, cx: &Context<'_>, staged: bool) -> Option<Intent> {
        let (action, label) = if staged {
            (Action::Unstage, "Unstage all")
        } else {
            (Action::Stage, "Stage all")
        };
        if ui
            .add_enabled(
                !cx.data.incomplete && count(cx.data, action) > 0,
                Button::new(label),
            )
            .hover_text("Includes all eligible files, even those hidden by the filter.")
            .disabled_hover_text("Requires a complete list of eligible files.")
            .clicked()
        {
            return Self::all(cx, staged);
        }
        None
    }

    pub(in crate::app::git) fn all(cx: &Context<'_>, staged: bool) -> Option<Intent> {
        if cx.data.incomplete || cx.data.bare {
            return None;
        }
        let action = if staged {
            Action::Unstage
        } else {
            Action::Stage
        };
        send(
            cx.generation,
            action,
            matching(cx.data, action).map(|(i, _)| i),
        )
    }

    pub(in crate::app::git) fn folder(
        ui: &mut Ui,
        cx: &Context<'_>,
        staged: bool,
        prefix: &str,
    ) -> Option<Intent> {
        ui.strong(prefix);
        if cx.data.incomplete {
            ui.weak("Incomplete list. Review individual files.");
            return None;
        }
        let actions = if staged {
            &[(Action::Unstage, "Unstage files")][..]
        } else {
            &[
                (Action::Stage, "Stage files"),
                (Action::Discard, "Discard tracked changes"),
                (
                    Action::DeleteFolder(u16::try_from(prefix.split('/').count()).ok()?),
                    "Delete untracked files",
                ),
            ][..]
        };
        let prefix = format!("{prefix}/");
        for &(action, title) in actions {
            let rows = matching(cx.data, action)
                .filter(|(_, file)| file.path.starts_with(&prefix))
                .map(|(i, _)| i)
                .collect::<Vec<_>>();
            if !rows.is_empty()
                && ui.button(format!("{title} ({})…", rows.len())).clicked()
                && let Some(Intent::Stage(request)) = send(cx.generation, action, rows.into_iter())
            {
                return Some(Intent::FolderFiles(request));
            }
        }
        ui.weak("Skips ignored files and nested repositories.");
        None
    }

    pub(in crate::app::git) fn choose(&mut self, cx: &Context<'_>) {
        self.picker = Some(Picker::new(cx.generation));
    }

    pub(in crate::app::git) fn selected_files(
        cx: &Context<'_>,
        action: Action,
        names: &BTreeSet<String>,
        expected: usize,
    ) -> Option<Intent> {
        let rows = matching(cx.data, action)
            .filter(|(_, file)| names.contains(file.path.as_str()))
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        if rows.len() != expected {
            return None;
        }
        send(cx.generation, action, rows.into_iter())
    }

    pub(in crate::app::git) fn toggle(cx: &Context<'_>, row: u32, staged: bool) -> Option<Intent> {
        let action = if staged {
            Action::Unstage
        } else {
            Action::Stage
        };
        Self::single(cx, row, action)
    }

    pub(in crate::app::git) fn single(
        cx: &Context<'_>,
        row: u32,
        action: Action,
    ) -> Option<Intent> {
        if !accepts(cx.data.files.get(row as usize)?, action) {
            return None;
        }
        send(cx.generation, action, std::iter::once(row as usize))
    }

    pub(in crate::app::git) fn trash_repository(cx: &Context<'_>, row: u32) -> Intent {
        Intent::Stage(Request::TrashRepository(PathKey::status(
            cx.generation,
            row,
            false,
        )))
    }

    pub(in crate::app::git) fn file(
        &mut self,
        ui: &mut Ui,
        cx: &Context<'_>,
        row: u32,
        staged: bool,
    ) -> Option<Intent> {
        if cx.data.bare || self.active() {
            return None;
        }
        let file = cx.data.files.get(row as usize)?;
        if file.is_untracked_directory() && !staged {
            let hint = "Review moving the repository, including its history and ignored files.";
            return ui
                .add(Button::new("Move repository to Trash…").shortcut_text("Delete"))
                .hover_text(hint)
                .clicked()
                .then(|| Self::trash_repository(cx, row));
        }
        for (action, label) in [
            (Action::Stage, "Stage file"),
            (Action::Unstage, "Unstage file"),
            (Action::Discard, "Discard file changes…"),
            (Action::Delete, "Delete file…"),
        ] {
            if (action == Action::Unstage) != staged || !accepts(file, action) {
                continue;
            }
            let mut button = Button::new(label);
            if egui::containers::menu::is_in_menu(ui) {
                button = button.shortcut_text(match action {
                    Action::Stage | Action::Unstage => "Enter",
                    Action::Discard | Action::Delete | Action::DeleteFolder(_) => "Delete",
                });
            }
            if ui.add(button).clicked() {
                return send(cx.generation, action, std::iter::once(row as usize));
            }
        }
        None
    }
}
