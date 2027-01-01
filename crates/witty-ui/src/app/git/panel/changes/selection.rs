//! Range selection follows the displayed tree order. Keep paths across refreshes but
//! resolve them to fresh status handles only when the user requests a file action.
use super::{Change, Tree, stage, write};
use crate::hover::Hover as _;
use egui::{Modifiers, Ui};
use std::collections::BTreeSet;
use witty_core::git::stage::Action;
use witty_protocol::{GitQuery, GitSnapshot, write::stage::Action as Edit};

#[derive(Default)]
pub(super) struct Pane {
    pub tree: Tree,
    pub order: Vec<u32>,
}

impl Pane {
    pub fn load(
        &mut self,
        cx: &write::Context<'_>,
        rows: &[Change],
        filter: &str,
        flat: bool,
        staged: bool,
    ) -> bool {
        let files = &cx.data.files;
        if !self.tree.load(
            rows.iter().map(|r| files[r.row as usize].path.as_str()),
            cx.generation,
            filter,
            flat,
        ) {
            return false;
        }
        let action = if staged {
            Action::Unstage
        } else {
            Action::Stage
        };
        self.order.clear();
        self.order
            .extend(self.tree.visible_files().map(|i| rows[i].row).filter(|&r| {
                let file = &files[r as usize];
                !file.is_untracked_directory() && action.accepts(file.xy, file.conflict)
            }));
        true
    }
}

#[derive(Default)]
pub(super) struct Selection {
    staged: bool,
    anchor: Option<String>,
    names: BTreeSet<String>,
    pub modified: bool,
    discard: usize,
    delete: usize,
}

impl Selection {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn reconcile(&mut self, data: &GitSnapshot, order: &[u32]) {
        if self.names.is_empty() {
            return;
        }
        let path = |r: u32| data.files[r as usize].path.as_str();
        let visible = order.iter().map(|&r| path(r)).collect::<BTreeSet<_>>();
        self.names.retain(|s| visible.contains(s.as_str()));
        if self.names.is_empty() {
            self.clear();
        } else if self
            .anchor
            .as_ref()
            .is_some_and(|s| !visible.contains(s.as_str()))
        {
            self.anchor = None;
        }
        self.recount(data);
    }

    // A mixed selection offers separate reviews. Keep the counts off the paint path.
    fn recount(&mut self, data: &GitSnapshot) {
        self.discard = 0;
        self.delete = 0;
        if self.staged || !self.modified || self.names.is_empty() {
            return;
        }
        for f in &data.files {
            if self.names.contains(f.path.as_str()) {
                self.discard += usize::from(Action::Discard.accepts(f.xy, f.conflict));
                self.delete += usize::from(Action::Delete.accepts(f.xy, f.conflict));
            }
        }
    }

    pub fn pane(&self) -> usize {
        usize::from(self.staged)
    }

    pub fn includes(&self, staged: bool, path: &str) -> bool {
        staged == self.staged && self.names.contains(path)
    }

    pub fn active(&self, staged: bool) -> bool {
        self.staged == staged && self.modified && !self.names.is_empty()
    }

    pub fn multiple(&self, staged: bool, path: &str) -> bool {
        self.names.len() > 1 && self.includes(staged, path)
    }

    pub fn highlighted(&self, staged: bool, path: &str, preview: bool) -> bool {
        if self.modified {
            self.includes(staged, path)
        } else {
            preview
        }
    }

    pub fn click(
        &mut self,
        cx: &write::Context<'_>,
        order: &[u32],
        row: u32,
        staged: bool,
        mods: Modifiers,
    ) -> GitQuery {
        let path = |r: u32| cx.data.files[r as usize].path.as_str();
        let toggle = mods.command || mods.ctrl;
        if staged != self.staged || (!toggle && !mods.shift) {
            self.clear();
        }
        self.staged = staged;
        let Some(end) = order.iter().position(|&r| r == row) else {
            self.clear();
            return GitQuery::File { row, staged };
        };
        self.modified = toggle || mods.shift;
        if mods.shift {
            let anchor = self.anchor.as_deref().or_else(|| match cx.selected {
                Some(GitQuery::File { row: r, staged: s }) if s == staged => Some(path(r)),
                _ => None,
            });
            let start = order
                .iter()
                .position(|&r| Some(path(r)) == anchor)
                .unwrap_or(end);
            self.anchor = Some(path(order[start]).to_owned());
            if !toggle {
                self.names.clear();
            }
            self.names.extend(
                order[start.min(end)..=start.max(end)]
                    .iter()
                    .map(|&r| path(r).to_owned()),
            );
        } else {
            self.anchor = Some(path(row).to_owned());
            if toggle && self.names.remove(path(row)) {
                self.recount(cx.data);
                let remaining = order
                    .iter()
                    .copied()
                    .find(|&r| self.names.contains(path(r)))
                    .unwrap_or(row);
                return GitQuery::File {
                    row: remaining,
                    staged,
                };
            }
            self.names.insert(path(row).to_owned());
        }
        self.recount(cx.data);
        GitQuery::File { row, staged }
    }

    pub fn all(&mut self, cx: &write::Context<'_>, order: &[u32], staged: bool) {
        self.clear();
        self.staged = staged;
        self.names.extend(
            order
                .iter()
                .map(|&r| cx.data.files[r as usize].path.to_string()),
        );
        self.modified = !self.names.is_empty();
        self.recount(cx.data);
    }

    pub fn file_actions(
        &self,
        ui: &mut Ui,
        state: &mut write::State,
        cx: &write::Context<'_>,
        row: u32,
        staged: bool,
    ) -> Option<write::Intent> {
        if self.modified && self.includes(staged, &cx.data.files[row as usize].path) {
            if state.active() {
                return None;
            }
            let mut picked = self.button(ui, cx, false);
            for (action, count) in [(Edit::Discard, self.discard), (Edit::Delete, self.delete)] {
                if count == 0 {
                    continue;
                }
                let noun = if count == 1 { "file" } else { "files" };
                let title = if action == Edit::Discard {
                    format!("Discard changes in {count} {noun}…")
                } else {
                    format!("Delete {count} untracked {noun}…")
                };
                let mut button = egui::Button::new(title);
                if count == self.names.len() && egui::containers::menu::is_in_menu(ui) {
                    button = button.shortcut_text("Delete");
                }
                if ui.add(button).clicked() {
                    picked = stage::State::selected_files(cx, action, &self.names, count);
                }
            }
            return picked;
        }
        state.file(ui, cx, row, staged)
    }

    pub fn button(
        &self,
        ui: &mut Ui,
        cx: &write::Context<'_>,
        header: bool,
    ) -> Option<write::Intent> {
        let count = self.names.len();
        let verb = if self.staged { "Unstage" } else { "Stage" };
        let title = if header {
            format!("{verb} ({count})")
        } else if count == 1 {
            format!("{verb} file")
        } else {
            format!("{verb} {count} files")
        };
        let mut button = egui::Button::new(title);
        if !header && egui::containers::menu::is_in_menu(ui) {
            button = button.shortcut_text("Enter");
        }
        if ui
            .add(button)
            .hover_text(format!("{verb} selected files"))
            .clicked()
        {
            return self.submit(cx, false);
        }
        None
    }

    fn submit(&self, cx: &write::Context<'_>, destructive: bool) -> Option<write::Intent> {
        let count = self.names.len();
        let action = match (self.staged, destructive) {
            (true, false) => Edit::Unstage,
            (false, false) => Edit::Stage,
            (false, true) if self.discard == count => Edit::Discard,
            (false, true) if self.delete == count => Edit::Delete,
            _ => return None,
        };
        stage::State::selected_files(cx, action, &self.names, count)
    }

    pub fn shortcut(
        &self,
        cx: &write::Context<'_>,
        row: u32,
        staged: bool,
        destructive: bool,
    ) -> Option<write::Intent> {
        if self.modified {
            if !self.active(staged) {
                return None;
            }
            return self.submit(cx, destructive);
        }
        if !destructive {
            return stage::State::toggle(cx, row, staged);
        }
        if staged {
            return None;
        }
        if cx.data.files.get(row as usize)?.is_untracked_directory() {
            return Some(stage::State::trash_repository(cx, row));
        }
        stage::State::single(cx, row, Edit::Discard)
            .or_else(|| stage::State::single(cx, row, Edit::Delete))
    }
}
