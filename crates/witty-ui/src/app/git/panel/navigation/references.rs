//! Index snapshot rows once per refresh. The labels are never interpreted as Git arguments.

use egui::{FontId, Id, Sense, Ui, vec2};
use std::collections::{BTreeMap, BTreeSet};
use witty_protocol::{GitOpen, GitRefKind, GitSnapshot};

use super::super::Intent;
use super::{Action, Navigation, row};
use crate::line_text;
use witty_protocol::review::{Oid, history};

#[derive(Default)]
pub(in crate::app::git) struct Lists {
    branches: Vec<u32>,
    remotes: BTreeMap<String, Vec<u32>>,
    tags: Vec<u32>,
    stashes: Vec<u32>,
}

impl Lists {
    pub fn new(data: &GitSnapshot) -> Self {
        let mut lists = Self::default();
        for r in &data.references {
            if r.kind == GitRefKind::Remote {
                lists.remotes.entry(r.name.to_string()).or_default();
            }
        }
        for (i, r) in (0_u32..).zip(data.references.iter()) {
            match r.kind {
                GitRefKind::Branch => lists.branches.push(i),
                GitRefKind::Remote => {}
                GitRefKind::RemoteBranch => {
                    // A remote name can itself contain slashes. Prefer the longest
                    // configured prefix and still show orphaned tracking branches.
                    let name = r.name.as_str();
                    let remote = name
                        .rmatch_indices('/')
                        .map(|(at, _)| &name[..at])
                        .find(|prefix| lists.remotes.contains_key(*prefix))
                        .or_else(|| name.split_once('/').map(|p| p.0))
                        .unwrap_or("Other");
                    lists.remotes.entry(remote.to_owned()).or_default().push(i);
                }
                GitRefKind::Tag => lists.tags.push(i),
                GitRefKind::Stash => lists.stashes.push(i),
            }
        }
        lists
    }
}

#[allow(clippy::struct_excessive_bools)] // Each group expands independently.
pub(super) struct Sections {
    branches: bool,
    remotes: bool,
    folded: BTreeSet<String>,
    tags: bool,
    stashes: bool,
    submodules: bool,
}

impl Default for Sections {
    fn default() -> Self {
        Self {
            branches: true,
            remotes: false,
            folded: BTreeSet::new(),
            tags: false,
            stashes: false,
            submodules: false,
        }
    }
}

impl Navigation<'_> {
    pub(super) fn references(&mut self, ui: &mut Ui, s: &mut Sections) -> Option<Action> {
        let mut action = None;
        let lists = self.lists;
        if row::section(
            ui,
            "Branches",
            lists.branches.len(),
            &mut s.branches,
            self.c,
        ) {
            action = self.items(ui, &lists.branches, None);
        }
        if row::section(ui, "Remotes", lists.remotes.len(), &mut s.remotes, self.c) {
            s.folded.retain(|name| lists.remotes.contains_key(name));
            for (name, indices) in &lists.remotes {
                let mut open = !s.folded.contains(name);
                ui.indent(("remote", name), |ui| {
                    if row::section(ui, name, indices.len(), &mut open, self.c) {
                        s.folded.remove(name);
                        if let Some(a) = self.items(ui, indices, Some(name)) {
                            action = Some(a);
                        }
                    } else {
                        s.folded.insert(name.clone());
                    }
                });
            }
        }
        for (heading, indices, open) in [
            ("Tags", &lists.tags, &mut s.tags),
            ("Stashes", &lists.stashes, &mut s.stashes),
        ] {
            if row::section(ui, heading, indices.len(), open, self.c) {
                action = self.items(ui, indices, None).or(action);
            }
        }
        if row::section(
            ui,
            "Submodules",
            self.data.submodules.len(),
            &mut s.submodules,
            self.c,
        ) {
            for path in &self.data.submodules {
                let id = ui.scope_id().with(("submodule", path.as_str()));
                let name = path
                    .strip_prefix(self.data.root.as_str())
                    .unwrap_or(path)
                    .trim_start_matches('/');
                if let Some(r) = self.entry(ui, id, name, false, true)
                    && r.on_hover_text(format!("Open submodule\n{path}")).clicked()
                {
                    action = Some(Action::Open(GitOpen::Folder(path.clone()), false));
                }
            }
        }
        action
    }

    fn items(&mut self, ui: &mut Ui, indices: &[u32], remote: Option<&str>) -> Option<Action> {
        let mut action = None;
        if indices.is_empty() {
            ui.colored_label(self.c.dim, "    None");
        }
        for &index in indices {
            let r = &self.data.references[index as usize];
            let name = remote
                .and_then(|prefix| r.name.strip_prefix(prefix)?.strip_prefix('/'))
                .unwrap_or(&r.name);
            let current = r.kind == GitRefKind::Branch
                && r.name == self.data.branch
                && r.oid == self.data.head;
            let id = ui
                .scope_id()
                .with(("ref", index, r.name.as_str(), r.oid.as_deref()));
            let Some(response) = self.entry(ui, id, name, current, r.oid.is_some()) else {
                continue;
            };
            if let Some(oid) = r.oid.as_ref() {
                response.context_menu(|ui| {
                    if let Some(i) = self.state.manage.reference(ui, self.commands, index) {
                        action = Some(i.into());
                    }
                    if let Some(intent) = self.ref_actions(ui, oid) {
                        action = Some(Action::Review(intent));
                        ui.close();
                    }
                });
                if response
                    .on_hover_text(format!("{}\n{oid}\nShow in History", r.name))
                    .clicked()
                {
                    action = Some(Action::Inspect(index));
                }
            } else {
                response.on_hover_text(format!("{}\nNo commit to show", r.name));
            }
        }
        action
    }

    fn ref_actions(&self, ui: &mut Ui, oid: &Oid) -> Option<Intent> {
        if ui.button("History from here").clicked() {
            return Some(Intent::History(history::Request::branch(oid.clone())));
        }
        if ui.button("Browse tree").clicked() {
            return Some(Intent::Tree {
                at: oid.clone(),
                folder: None,
            });
        }
        if ui
            .button(if self.marked == Some(oid) {
                "Clear comparison start"
            } else {
                "Mark for comparison"
            })
            .clicked()
        {
            return Some(Intent::Mark(oid.clone()));
        }
        if self.marked.is_some_and(|id| id != oid) {
            for (label, merge_base) in [
                ("Compare with marked", false),
                ("Compare from merge base", true),
            ] {
                if ui.button(label).clicked() {
                    return Some(Intent::Compare {
                        to: oid.clone(),
                        merge_base,
                    });
                }
            }
        }
        if ui.button("Copy commit ID").clicked() {
            ui.ctx().copy_text(oid.to_string());
            ui.close();
        }
        None
    }

    fn entry(
        &self,
        ui: &mut Ui,
        id: Id,
        name: &str,
        current: bool,
        enabled: bool,
    ) -> Option<egui::Response> {
        let (_, rect) = ui.allocate_space(vec2(ui.available_width(), 22.0));
        if !ui.is_rect_visible(rect) {
            return None;
        }
        let response = ui.interact(
            rect,
            id,
            if enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        let c = self.c;
        let color = if current {
            c.link_text
        } else if enabled {
            c.text
        } else {
            c.dim
        };
        if enabled {
            row::background(ui, &response, false, c);
        }
        if current {
            ui.painter()
                .circle_filled(rect.left_center() + vec2(17.0, 0.0), 3.0, color);
        }
        line_text::paint(
            ui.painter(),
            name,
            rect.left() + row::CHILD,
            rect.right() - 6.0,
            rect.center().y,
            (&FontId::proportional(13.0), color),
        );
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
        Some(response)
    }
}
