//! Range selection follows the displayed tree order. Keep paths across refreshes but
//! resolve them to fresh status handles only when the user requests an index edit.
use super::{Change, Tree, stage, write};
use egui::{Modifiers, Ui};
use std::collections::BTreeSet;
use witty_core::git::stage::Action;
use witty_protocol::{GitQuery, GitSnapshot};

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
                action.accepts(file.xy, file.conflict)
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
            return self.button(ui, cx, false);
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
        if ui
            .button(title)
            .on_hover_text(format!("{verb} selected files"))
            .clicked()
        {
            return stage::State::selected_files(cx, self.staged, &self.names);
        }
        None
    }
}
