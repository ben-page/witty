//! Commands follow the row under the pointer, independent of the current preview.
//! The `refs` module handles named references and `sidebar` handles folders and checkouts.
use super::{
    Action, graph,
    manage::Page,
    recovery,
    review::Intent as Review,
    write::{Context, Intent, State},
};
use egui::Ui;
use witty_protocol::{
    GitCommit, GitRefKind,
    review::{Comparison, Oid, history},
    write::{
        integration::{Mode, Request as Integration},
        manage::Request,
    },
};

mod refs;
mod sidebar;
pub(super) use sidebar::{Group, folder, peer, submodule, worktree};

// Leave room for popup margins in short windows. The graph has zero row spacing,
// but commands need consistent hit targets on both surfaces.
pub(super) fn popup(ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
    ui.spacing_mut().item_spacing.y = 0.;
    ui.spacing_mut().interact_size.y = super::row::MENU;
    ui.spacing_mut().button_padding = egui::vec2(12., 5.);
    ui.style_mut().spacing.menu_spacing = 6.;
    let bounds = ui.ctx().content_rect();
    ui.set_max_width((bounds.width() - 40.).clamp(120., 288.));
    ui.set_max_height((bounds.height() - 44.).max(100.));
    egui::ScrollArea::vertical()
        .max_height((bounds.height() - 44.).max(100.))
        .show(ui, contents);
}

fn clicked(ui: &mut Ui, title: &str) -> bool {
    if ui.button(title).clicked() {
        ui.close();
        return true;
    }
    false
}

fn copy(ui: &mut Ui, title: &str, value: &str) {
    if clicked(ui, title) {
        ui.ctx().copy_text(value.to_owned());
    }
}

struct Menu<'a, 'b> {
    state: &'a mut State,
    cx: &'a Context<'b>,
    action: Option<Action>,
}

impl Menu<'_, '_> {
    fn send(&mut self, i: Intent) {
        self.action = Some(i.into());
    }

    fn manage(&mut self, ui: &mut Ui, title: &str, page: Page, row: Option<u32>) {
        if clicked(ui, title) {
            self.state.manage.open(self.cx, page, row);
        }
    }

    fn integrate(&mut self, ui: &mut Ui, title: &str, mode: Mode, at: &Oid, pick: bool) {
        if clicked(ui, title) {
            if pick {
                self.state.integration.pick(mode, at);
            } else {
                self.send(Intent::Integration(Integration::Start {
                    mode,
                    targets: [at.clone()].into(),
                    mainline: None,
                }));
            }
        }
    }

    fn revision(&mut self, ui: &mut Ui, at: &Oid, commit: Option<&GitCommit>) {
        let data = self.cx.data;
        let cx = Context {
            commit: Some(at),
            selected: None,
            ..self.cx.clone()
        };
        let branch = if data.branch.is_empty() {
            "HEAD"
        } else {
            data.branch.as_str()
        };
        let idle = !data.bare && data.ongoing.is_none() && !self.state.integration.dirty();
        let current = data.head.as_ref() == Some(at);
        if idle && data.head.is_some() {
            if !current {
                self.integrate(ui, &format!("Merge into {branch}…"), Mode::Merge, at, false);
                self.integrate(
                    ui,
                    &format!("Rebase {branch} onto this…"),
                    Mode::Rebase,
                    at,
                    false,
                );
            }
            if clicked(ui, "Check out detached…") {
                if data.files.is_empty() {
                    self.send(Intent::Manage(Request::Detach(at.clone())));
                } else {
                    self.state.manage.open(&cx, Page::Detach, None);
                }
            }
            if let Some(c) = commit {
                if !current {
                    self.integrate(
                        ui,
                        "Cherry-pick…",
                        Mode::CherryPick,
                        at,
                        c.parents.len() > 1,
                    );
                }
                self.integrate(ui, "Revert commit…", Mode::Revert, at, c.parents.len() > 1);
            }
            if clicked(ui, &format!("Reset {branch} to here…")) {
                self.state.recovery.open(&cx, recovery::Page::Reset);
            }
            ui.separator();
        }
        for (label, page) in [("New branch…", Page::Create), ("New tag…", Page::NewTag)] {
            if clicked(ui, label) {
                self.state.manage.open(&cx, page, None);
            }
        }
        ui.menu_button("More actions", |ui| {
            if idle {
                if data.head.is_some() {
                    if !current {
                        self.integrate(ui, "Fast-forward…", Mode::FastForward, at, false);
                        self.integrate(ui, "Squash merge…", Mode::Squash, at, false);
                    }
                    self.integrate(ui, "Cherry-pick sequence…", Mode::CherryPick, at, true);
                    self.integrate(ui, "Revert sequence…", Mode::Revert, at, true);
                    if !self.state.rewrite.dirty() && clicked(ui, "Interactive rebase from here…")
                    {
                        self.action = Some(self.state.rewrite.start(&cx, at).into());
                    }
                    if !current && clicked(ui, "Bisect from known good…") {
                        self.state.recovery.open(&cx, recovery::Page::Bisect);
                        self.action = recovery::Page::Bisect.lookup().map(Action::from);
                    }
                }
                ui.separator();
            }
            if clicked(ui, "Verify commit signature…") {
                self.action = self.state.extensions.verify(&cx, None).map(Action::from);
            }
            if !data.bare && clicked(ui, "Export patch…") {
                self.state.recovery.open(&cx, recovery::Page::Export);
            }
            if !self.state.local.dirty() && clicked(ui, "Export ZIP…") {
                self.state.local.archive(at);
            }
        });
    }

    fn browse(&mut self, ui: &mut Ui, id: &Oid, marked: Option<&str>) {
        if clicked(ui, "History from here") {
            self.send(Intent::Review(Review::History(history::Request::branch(
                id.clone(),
            ))));
        }
        if clicked(ui, "Browse tree") {
            self.send(Intent::Review(Review::Tree {
                at: id.clone(),
                folder: None,
            }));
        }
        ui.menu_button("Compare", |ui| {
            if let Some(head) = self.cx.data.head.as_ref().filter(|h| *h != id)
                && clicked(ui, "Compare with HEAD")
            {
                self.send(Intent::Review(Review::Range(Comparison {
                    from: Some(head.clone()),
                    to: id.clone(),
                    merge_base: false,
                })));
            }
            if clicked(
                ui,
                if marked == Some(id.as_str()) {
                    "Clear comparison start"
                } else {
                    "Mark for comparison"
                },
            ) {
                self.send(Intent::Review(Review::Mark(id.clone())));
            }
            if marked.is_some_and(|m| m != id.as_str()) {
                for (title, merge_base) in [
                    ("Compare with marked", false),
                    ("Compare from merge base", true),
                ] {
                    if clicked(ui, title) {
                        self.send(Intent::Review(Review::Compare {
                            to: id.clone(),
                            merge_base,
                        }));
                    }
                }
            }
        });
        copy(ui, "Copy commit ID", id);
    }
}

/// While comparing, keep commands scoped to the two highlighted endpoints.
pub(super) fn pair(ui: &mut Ui, from: &Oid, to: &Oid, commits: &[GitCommit]) -> Option<Action> {
    let mut action = None;
    if clicked(ui, "Reverse comparison") {
        action = Some(Action::Review(Review::Files(Comparison {
            from: Some(to.clone()),
            to: from.clone(),
            merge_base: false,
        })));
    }
    if clicked(ui, "View full diff") {
        action = Some(Action::Review(Review::Range(Comparison {
            from: Some(from.clone()),
            to: to.clone(),
            merge_base: false,
        })));
    }
    ui.separator();
    if clicked(ui, "Copy both commit IDs") {
        ui.ctx().copy_text(format!("{from}\n{to}"));
    }
    if clicked(ui, "Copy both commit summaries") {
        let info = |id: &Oid| {
            commits.iter().find(|m| &m.oid == id).map_or_else(
                || id.to_string(),
                |m| format!("{id}\n{} · {}\n{}", m.author, m.date, m.subject),
            )
        };
        ui.ctx()
            .copy_text(format!("{}\n\n{}", info(from), info(to)));
    }
    action
}

pub(super) fn commit(
    ui: &mut Ui,
    state: &mut State,
    cx: &Context<'_>,
    commit: &GitCommit,
    marked: Option<&str>,
) -> Option<Action> {
    let id = &commit.oid;
    let mut menu = Menu {
        cx,
        state,
        action: None,
    };
    if clicked(ui, "Inspect commit") {
        menu.send(Intent::Review(Review::Inspect(id.clone())));
    }
    if clicked(ui, "Changed files") {
        menu.send(Intent::Review(Review::Files(Comparison::commit(
            id.clone(),
        ))));
    }
    if commit.parents.len() > 1
        && let Some(range) = graph::parent_comparison(ui, commit)
    {
        menu.send(Intent::Review(Review::Range(range)));
        ui.close();
    }
    ui.separator();
    if !menu.state.active() {
        menu.revision(ui, id, Some(commit));
        let matches = || {
            (0u32..).zip(&cx.data.references).filter(|(_, r)| {
                r.oid.as_ref() == Some(id)
                    && matches!(
                        r.kind,
                        GitRefKind::Branch | GitRefKind::Tag | GitRefKind::RemoteBranch
                    )
            })
        };
        if matches().next().is_some() {
            ui.menu_button("Branches and tags", |ui| {
                for (row, r) in matches() {
                    let kind = match r.kind {
                        GitRefKind::Branch => "Branch",
                        GitRefKind::Tag => "Tag",
                        _ => "Remote",
                    };
                    ui.menu_button(format!("{kind}  {}", r.name), |ui| menu.named(ui, row));
                }
            });
        }
        ui.separator();
    }
    menu.browse(ui, id, marked);
    if clicked(ui, "Copy commit info") {
        ui.ctx().copy_text(format!(
            "{}\n{} · {}\n{}",
            id, commit.author, commit.date, commit.subject
        ));
    }
    menu.action
}

pub(super) fn reference(
    ui: &mut Ui,
    state: &mut State,
    cx: &Context<'_>,
    row: u32,
    marked: Option<&Oid>,
) -> Option<Action> {
    let item = cx.data.references.get(row as usize)?;
    let mut menu = Menu {
        cx,
        state,
        action: None,
    };
    if !menu.state.active() {
        menu.named(ui, row);
        ui.separator();
        if let Some(id) = &item.oid
            && item.kind != GitRefKind::Stash
        {
            menu.revision(ui, id, None);
            ui.separator();
        }
    }
    if let Some(id) = &item.oid {
        menu.browse(ui, id, marked.map(Oid::as_str));
    }
    copy(
        ui,
        match item.kind {
            GitRefKind::Branch | GitRefKind::RemoteBranch => "Copy branch name",
            GitRefKind::Tag => "Copy tag name",
            _ => "Copy name",
        },
        &item.name,
    );
    menu.action
}
