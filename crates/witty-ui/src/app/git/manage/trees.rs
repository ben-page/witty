//! Worktree identity is the full path. Never disambiguate using just the final component.

use super::super::write::Footer;
use super::{Context, GitRefKind, Intent, Page, Request, State, field, short_name};
use crate::hover::Hover as _;
use egui::Ui;
use witty_protocol::{
    WirePath,
    write::manage::{Name, Tree},
};

fn destination(ui: &mut Ui, cx: &Context<'_>, text: &mut String) -> Option<WirePath> {
    field(ui, cx, text, "Path to a new folder");
    if text.is_empty() {
        return None;
    }
    let text = crate::home_path::expand(text, cx.home);
    if !witty_core::git::valid_folder(&text) || text.ends_with('/') {
        ui.colored_label(
            cx.c.warn_text,
            "Enter a folder path without a trailing slash.",
        );
        return None;
    }
    WirePath::new(text)
}

impl State {
    pub(super) fn add(
        &mut self,
        ui: &mut Ui,
        cx: &Context<'_>,
        footer: &mut Footer<'_>,
        profiles: &[witty_config::Profile],
    ) -> Option<Intent> {
        ui.label("Based on");
        let row = self.picker.draw(ui, cx, Page::Add)?;
        let r = cx.data.references.get(row as usize)?;
        ui.strong(r.name.as_str());
        if let Some(id) = &r.oid {
            ui.monospace(id.as_str());
        }
        let occupied = cx
            .data
            .worktrees
            .iter()
            .find(|w| r.kind == GitRefKind::Branch && w.branch == r.name && !w.prunable);
        if let Some(w) = occupied {
            ui.weak("Already checked out in");
            ui.label(crate::home_path::shorten(&w.path, cx.home).as_ref())
                .hover_text(w.path.as_str());
            if ui.button("Open checkout").clicked() {
                return Some(Intent::Open(w.path.clone()));
            }
        }
        let required = occupied.is_some() || r.kind == GitRefKind::RemoteBranch;
        let hint = if r.kind == GitRefKind::RemoteBranch {
            "New local tracking branch"
        } else if required {
            "New local branch"
        } else {
            "New local branch (leave blank to check out the selected branch)"
        };
        field(ui, cx, &mut self.name, hint);
        let local = short_name(ui, &self.name);
        let path = destination(ui, cx, &mut self.path);
        let profile = self.draft.draw(ui, profiles, path.as_ref(), cx.home);
        let enabled =
            profile && r.oid.is_some() && (local.is_some() || (!required && self.name.is_empty()));
        footer.review(
            "Review worktree",
            path.filter(|_| enabled)
                .map(|path| Intent::Manage(Request::Add { row, path, local })),
        );
        None
    }

    pub(super) fn trees(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Intent> {
        let mut intent = None;
        ui.horizontal_wrapped(|ui| {
            if ui.button("New worktree…").clicked() {
                self.open(cx, Page::Add, None);
            }
            if ui.button("Preview prune…").clicked() {
                intent = Some(Intent::Manage(Request::Prune));
            }
        });
        let Some(row) = self.picker.draw(ui, cx, Page::Worktrees) else {
            return intent;
        };
        let w = cx.data.worktrees.get(row as usize)?;
        ui.add_space(8.);
        ui.strong(crate::home_path::shorten(&w.path, cx.home))
            .hover_text(w.path.as_str());
        ui.label(w.branch.as_str());
        if w.prunable {
            ui.colored_label(
                cx.c.warn_text,
                "Missing checkout. Review the prune preview to remove its registration.",
            );
            return intent;
        }
        let action = |action| Some(Intent::Manage(Request::Tree { row, action }));
        let here = w.path == cx.data.root;
        ui.horizontal_wrapped(|ui| {
            if !here && ui.button("Open in next tab").clicked() {
                intent = Some(Intent::Open(w.path.clone()));
            }
            if !(cx.data.bare && row == 0) && ui.button("New Terminal Here").clicked() {
                intent = Some(Intent::Shell(w.path.clone()));
            }
        });
        if row == 0 {
            ui.weak("Main worktree");
        } else if w.locked {
            ui.weak("Locked against moving, removal and pruning.");
            if ui.button("Unlock…").clicked() {
                intent = action(Tree::Unlock);
            }
        } else {
            self.section("Lock worktree").show(ui, |ui| {
                field(ui, cx, &mut self.reason, "Optional lock reason");
                if let Ok(reason) = Name::try_new(&self.reason)
                    && ui.button("Lock…").clicked()
                {
                    intent = action(Tree::Lock(reason));
                }
            });
            if here {
                ui.weak("To remove this worktree, switch to another one and right-click this worktree in the sidebar.");
            } else {
                self.section("Move worktree").show(ui, |ui| {
                    if let Some(to) = destination(ui, cx, &mut self.path)
                        && ui.button("Review move").clicked()
                    {
                        intent = action(Tree::Move(to));
                    }
                });
                if ui.button("Remove worktree…").clicked() {
                    intent = action(Tree::Remove);
                }
            }
        }
        intent
    }
}
