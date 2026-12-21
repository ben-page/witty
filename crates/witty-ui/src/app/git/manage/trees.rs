//! Worktree identity is the full path. Never disambiguate using just the final component.

use super::super::write::Footer;
use super::{Context, GitRefKind, Intent, Page, Request, State, field, short_name};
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
    ) -> Option<Intent> {
        ui.label("Select a local or remote-tracking branch.");
        let row = self.picker.draw(ui, cx, Page::Add)?;
        let r = cx.data.references.get(row as usize)?;
        ui.strong(r.name.as_str());
        if r.kind == GitRefKind::Branch
            && let Some(w) = cx
                .data
                .worktrees
                .iter()
                .find(|w| w.branch == r.name && !w.prunable)
        {
            ui.weak("Already checked out in");
            ui.label(crate::home_path::shorten(&w.path, cx.home).as_ref())
                .on_hover_text(w.path.as_str());
            return ui
                .button("Open checkout")
                .clicked()
                .then(|| Intent::Open(w.path.clone()));
        }
        let local = if r.kind == GitRefKind::RemoteBranch {
            field(ui, cx, &mut self.name, "New local tracking branch");
            short_name(ui, &self.name)
        } else {
            None
        };
        let path = destination(ui, cx, &mut self.path);
        let enabled = path.is_some() && (local.is_some() || r.kind == GitRefKind::Branch);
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
            .on_hover_text(w.path.as_str());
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
