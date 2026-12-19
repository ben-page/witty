//! Index snapshot rows once per refresh. The labels are never interpreted as Git arguments.

use egui::{FontId, Id, Sense, Ui, vec2};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use witty_protocol::{GitOpen, GitRefKind, GitSnapshot};

use super::{Action, Icon, Navigation, matches_filter, row};
use super::{Group, context};
use crate::line_text;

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
    folders: HashSet<Id>,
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
            folders: HashSet::new(),
            tags: false,
            stashes: false,
            submodules: false,
        }
    }
}

impl Navigation<'_> {
    pub(super) fn references(
        &mut self,
        ui: &mut Ui,
        s: &mut Sections,
        filter: &str,
    ) -> Option<Action> {
        let lists = self.lists;
        let mut action = self.section(
            ui,
            "Branches",
            lists.branches.len(),
            &mut s.branches,
            Group::Branches,
        );
        if s.branches || !filter.is_empty() {
            action = self
                .items(ui, &lists.branches, None, filter, &mut s.folders)
                .or(action);
        }
        action = self
            .section(
                ui,
                "Remotes",
                lists.remotes.len(),
                &mut s.remotes,
                Group::Remotes,
            )
            .or(action);
        if s.remotes || !filter.is_empty() {
            action = self.remote_rows(ui, s, filter).or(action);
        }
        for (heading, indices, open, group) in [
            ("Tags", &lists.tags, &mut s.tags, Group::Tags),
            ("Stashes", &lists.stashes, &mut s.stashes, Group::Stashes),
        ] {
            action = self
                .section(ui, heading, indices.len(), open, group)
                .or(action);
            if *open || !filter.is_empty() {
                action = self
                    .items(ui, indices, None, filter, &mut s.folders)
                    .or(action);
            }
        }
        action = self
            .section(
                ui,
                "Submodules",
                self.data.submodules.len(),
                &mut s.submodules,
                Group::Submodules,
            )
            .or(action);
        if s.submodules || !filter.is_empty() {
            for (index, path) in (0u32..).zip(&self.data.submodules) {
                if !matches_filter(path, filter) {
                    continue;
                }
                let id = ui.scope_id().with(("submodule", path.as_str()));
                let name = path
                    .strip_prefix(self.data.root.as_str())
                    .unwrap_or(path)
                    .trim_start_matches('/');
                let Some(r) = self.entry(ui, id, name, false, Icon::Module, 0.) else {
                    continue;
                };
                r.context_menu(|ui| {
                    context::popup(ui, |ui| {
                        action = context::submodule(ui, self.state, self.commands, index)
                            .or(action.take());
                    });
                });
                if r.on_hover_text(format!("Open submodule\n{path}")).clicked() {
                    action = Some(Action::Open(GitOpen::Folder(path.clone()), false));
                }
            }
        }
        action
    }

    fn remote_rows(&mut self, ui: &mut Ui, s: &mut Sections, filter: &str) -> Option<Action> {
        let mut action = None;
        let lists = self.lists;
        s.folded.retain(|name| lists.remotes.contains_key(name));
        for (name, indices) in &lists.remotes {
            if !matches_filter(name, filter)
                && !indices
                    .iter()
                    .any(|&i| matches_filter(&self.data.references[i as usize].name, filter))
            {
                continue;
            }
            let mut open = !s.folded.contains(name) || !filter.is_empty();
            ui.indent(("remote", name), |ui| {
                row::section(ui, name, indices.len(), &mut open, self.c).context_menu(|ui| {
                    context::popup(ui, |ui| {
                        action =
                            context::peer(ui, self.state, self.commands, name).or(action.take());
                    });
                });
                if open {
                    if filter.is_empty() {
                        s.folded.remove(name);
                    }
                    if let Some(a) = self.items(ui, indices, Some(name), filter, &mut s.folders) {
                        action = Some(a);
                    }
                } else {
                    s.folded.insert(name.clone());
                }
            });
        }
        action
    }

    fn items(
        &mut self,
        ui: &mut Ui,
        indices: &[u32],
        remote: Option<&str>,
        filter: &str,
        folders: &mut HashSet<Id>,
    ) -> Option<Action> {
        let mut action = None;
        if indices.is_empty() {
            ui.colored_label(self.c.dim, "    None");
        }
        let mut seen = BTreeSet::new();
        'refs: for &index in indices {
            let r = &self.data.references[index as usize];
            if !matches_filter(&r.name, filter) {
                continue;
            }
            let mut name = remote
                .and_then(|prefix| r.name.strip_prefix(prefix)?.strip_prefix('/'))
                .unwrap_or(&r.name);
            let mut indent = 0.;
            if filter.is_empty()
                && matches!(
                    r.kind,
                    GitRefKind::Branch | GitRefKind::Tag | GitRefKind::RemoteBranch
                )
            {
                for (end, _) in r
                    .name
                    .match_indices('/')
                    .filter(|(n, _)| *n >= remote.map_or(0, str::len))
                    .skip(usize::from(remote.is_some()))
                    .take(6)
                {
                    let prefix = &r.name[..end];
                    let key = Id::unique((std::mem::discriminant(&r.kind), prefix));
                    let mut open = folders.contains(&key);
                    if seen.insert(prefix) {
                        let label = prefix.rsplit('/').next().unwrap_or_default();
                        let id = ui.scope_id().with(("folder", key));
                        if let Some(r) = self.entry(ui, id, label, false, Icon::Folder, indent) {
                            row::chevron(
                                ui,
                                r.rect.left_center() + vec2(row::CHILD - 32., 0.),
                                open,
                                self.c,
                            );
                            if r.clicked() {
                                open = !open;
                                if open {
                                    folders.insert(key);
                                } else {
                                    folders.remove(&key);
                                }
                            }
                        }
                    }
                    if !open {
                        continue 'refs;
                    }
                    name = &r.name[end + 1..];
                    indent += row::INDENT;
                }
            }
            let icon = match r.kind {
                GitRefKind::Tag => Icon::Tag,
                GitRefKind::Stash => Icon::Stash,
                _ => Icon::Branch,
            };
            let current = r.kind == GitRefKind::Branch
                && r.name == self.data.branch
                && r.oid == self.data.head;
            let id = ui
                .scope_id()
                .with(("ref", index, r.name.as_str(), r.oid.as_deref()));
            let Some(response) = self.entry(ui, id, name, current, icon, indent) else {
                continue;
            };
            response.context_menu(|ui| {
                context::popup(ui, |ui| {
                    action = context::reference(ui, self.state, self.commands, index, self.marked)
                        .or(action.take());
                });
            });
            if let Some(oid) = r.oid.as_ref() {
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

    fn entry(
        &self,
        ui: &mut Ui,
        id: Id,
        name: &str,
        current: bool,
        icon: Icon,
        indent: f32,
    ) -> Option<egui::Response> {
        let (_, mut rect) = ui.allocate_space(vec2(ui.available_width(), row::ITEM));
        rect.set_left((rect.left() + indent).min(rect.right() - 100.));
        if !ui.is_rect_visible(rect) {
            return None;
        }
        let response = ui.interact(rect, id, Sense::click());
        let c = self.c;
        let color = if current { c.link_text } else { c.text };
        row::background(ui, &response, false, c);
        icon.paint(ui, rect.left_center() + vec2(row::CHILD - 14., 0.), color);
        if current {
            Icon::Check.paint(ui, rect.left_center() + vec2(row::CHILD - 32., 0.), color);
        }
        line_text::paint(
            ui.painter(),
            name,
            rect.left() + row::CHILD,
            rect.right() - 6.0,
            rect.center().y,
            (&FontId::proportional(13.0), color),
        );
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name));
        Some(response)
    }
}
