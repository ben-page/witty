//! Named actions use snapshot rows. A local fast-forward must never merge into another branch.
use super::{Intent, Menu, Page, Request, clicked, copy_button, shortcut};
use crate::hover::Hover as _;
use egui::{Key, Modifiers, Ui};
use witty_protocol::{
    GitRefKind, GitReference, GitSnapshot,
    review::Options,
    write::{
        integration::Mode,
        manage::{Name, Stash},
        remote,
    },
};

use witty_core::git::manage::valid_name;

fn split_remote<'a>(data: &'a GitSnapshot, full: &'a str) -> Option<(&'a Name, &'a str)> {
    full.rmatch_indices('/').find_map(|(i, _)| {
        let peer = data.references.iter().find(|r| {
            r.kind == GitRefKind::Remote && r.name.as_str() == &full[..i] && valid_name(&r.name)
        })?;
        Some((&peer.name, &full[i + 1..]))
    })
}

// Match the remote dialog's upstream or sole configured peer.
fn preferred(data: &GitSnapshot) -> Option<&Name> {
    if let Some((name, _, _)) = &data.upstream
        && let Some((peer, short)) = split_remote(data, name)
        && valid_name(short)
    {
        return Some(peer);
    }
    let mut peers = data
        .references
        .iter()
        .filter(|r| r.kind == GitRefKind::Remote && valid_name(&r.name));
    let peer = peers.next()?;
    peers.next().is_none().then_some(&peer.name)
}

pub(super) fn copy_name(ui: &mut Ui, r: &GitReference) {
    let title = match r.kind {
        GitRefKind::Tag => "Copy tag name",
        GitRefKind::Stash | GitRefKind::Remote => "Copy name",
        _ => "Copy branch name",
    };
    ui.separator();
    if copy_button(ui, title, false) {
        ui.ctx().copy_text(r.name.to_string());
    }
}

impl Menu<'_, '_> {
    pub(super) fn named(&mut self, ui: &mut Ui, row: u32, in_graph: bool) {
        let r = &self.cx.data.references[row as usize];
        match r.kind {
            GitRefKind::Branch => self.branch(ui, row, r),
            GitRefKind::RemoteBranch => {
                self.tracking(ui, row, &r.name);
                copy_name(ui, r);
            }
            GitRefKind::Tag => self.tag(ui, row, r, in_graph),
            GitRefKind::Stash => self.stash(ui, row),
            GitRefKind::Remote => {}
        }
    }

    fn push(&mut self, ui: &mut Ui, r: &GitReference) {
        let tag = r.kind == GitRefKind::Tag;
        let title = match preferred(self.cx.data) {
            Some(peer) => format!("Push to '{peer}'…"),
            None if tag => "Push tag…".into(),
            None => "Push branch…".into(),
        };
        if clicked(ui, &title) {
            self.action = Some(self.state.remote.publish(self.cx, &r.name, tag).into());
        }
    }

    fn tag(&mut self, ui: &mut Ui, row: u32, r: &GitReference, in_graph: bool) {
        let data = self.cx.data;
        if clicked(ui, "Show tag details…") {
            self.state.manage.open(self.cx, Page::Tags, Some(row));
            self.send(Intent::Manage(Request::InspectTag(row)));
        }
        if in_graph
            && let Some(at) = &r.oid
            && !data.bare
            && data.head.is_some()
            && data.ongoing.is_none()
            && !self.state.integration.dirty()
        {
            self.integrate(
                ui,
                &format!("Merge into {}…", data.branch),
                Mode::Merge,
                at,
                false,
            );
        }
        if clicked(ui, "Verify tag signature…") {
            self.action = self
                .state
                .extensions
                .verify(self.cx, Some(row))
                .map(Into::into);
        }
        ui.separator();
        if shortcut(ui, "Delete tag…", Modifiers::NONE, Key::Delete) {
            self.send(Intent::Manage(Request::Delete(row)));
        }
        copy_name(ui, r);
        ui.separator();
        self.push(ui, r);
    }

    fn branch(&mut self, ui: &mut Ui, row: u32, r: &GitReference) {
        let data = self.cx.data;
        let current = data.branch == r.name && r.oid == data.head && !data.bare;
        let other = data
            .worktrees
            .iter()
            .find(|w| w.branch == r.name && !w.prunable && w.path != data.root);
        let occupied = current
            || data
                .worktrees
                .iter()
                .any(|w| w.branch == r.name && !w.prunable);
        if let Some(w) = other {
            if clicked(ui, "Open checkout in next tab") {
                self.send(Intent::Open(w.path.clone()));
            }
        } else if !occupied {
            if !data.bare && clicked(ui, "Checkout") {
                if data.files.is_empty() && data.ongoing.is_none() {
                    self.send(Intent::Manage(Request::Switch(row)));
                } else {
                    self.state.manage.open(self.cx, Page::Branches, Some(row));
                }
            }
            self.manage(ui, "Checkout as worktree…", Page::Add, Some(row));
            ui.separator();
        }
        if current || !occupied {
            self.forward(ui, row, r, current);
        }
        if current
            && let Some((upstream, _, _)) = &data.upstream
            && clicked(ui, &format!("Pull from {upstream}…"))
        {
            self.action = Some(
                self.state
                    .remote
                    .show(self.cx, super::super::remote::Page::Pull, None)
                    .into(),
            );
        }
        self.push(ui, r);
        ui.separator();
        if other.is_none() && shortcut(ui, "Rename branch…", Modifiers::NONE, Key::F2) {
            self.state
                .manage
                .focus(self.cx, Page::Branches, row, "Rename branch");
        }
        if !occupied && shortcut(ui, "Delete branch…", Modifiers::NONE, Key::Delete) {
            self.send(Intent::Manage(Request::Delete(row)));
        }
        if other.is_none() && clicked(ui, "Set upstream…") {
            self.state
                .manage
                .focus(self.cx, Page::Branches, row, "Set upstream");
        }
        if clicked(ui, "Branch protection…") {
            self.state.manage.open(self.cx, Page::Branches, Some(row));
            self.send(Intent::Manage(Request::Protect { row, enabled: None }));
        }
        copy_name(ui, r);
    }

    fn forward(&mut self, ui: &mut Ui, local: u32, branch: &GitReference, current: bool) {
        let data = self.cx.data;
        if data.bare || data.ongoing.is_some() || self.state.integration.dirty() {
            return;
        }
        let target = if current {
            let Some((name, _, _)) = &data.upstream else {
                return;
            };
            name.to_string()
        } else {
            let Some(peer) = preferred(data) else { return };
            format!("{peer}/{}", branch.name)
        };
        let Some((remote, tip)) = (0u32..)
            .zip(&data.references)
            .find(|(_, r)| r.kind == GitRefKind::RemoteBranch && r.name == target)
        else {
            return;
        };
        let Some(oid) = &tip.oid else { return };
        let label = format!("Fast-forward to {target}…");
        if current {
            if tip.oid != branch.oid {
                self.integrate(ui, &label, Mode::FastForward, oid, false);
            }
        } else if ui
            .add_enabled(tip.oid != branch.oid, egui::Button::new(label))
            .disabled_hover_text("Already up to date")
            .clicked()
        {
            ui.close();
            self.send(Intent::Manage(Request::FastForward { local, remote }));
        }
    }

    fn tracking(&mut self, ui: &mut Ui, row: u32, full: &Name) {
        let remote = split_remote(self.cx.data, full);
        if !self.cx.data.bare && clicked(ui, "Track and switch…") {
            self.state
                .manage
                .tracking(self.cx, row, remote.map_or("", |(_, short)| short));
        }
        self.manage(ui, "New worktree…", Page::Add, Some(row));
        if clicked(ui, "Delete local tracking ref…") {
            self.send(Intent::Manage(Request::Delete(row)));
        }
        if let Some((name, short)) = remote {
            if clicked(ui, "Fetch remote…") {
                self.send(Intent::Remote(remote::Request::Fetch {
                    name: name.clone(),
                    prune: false,
                }));
            }
            if clicked(ui, "Delete remote branch…") {
                self.send(Intent::Remote(remote::Request::Push {
                    name: name.clone(),
                    source: Name::default(),
                    destination: Name::cut(short),
                    tag: false,
                    mode: remote::Mode::Delete,
                    track: false,
                }));
            }
        }
    }

    fn stash(&mut self, ui: &mut Ui, row: u32) {
        let stash = |action| Intent::Manage(Request::Stash { row, action });
        if clicked(ui, "Inspect stash…") {
            self.state.manage.open(self.cx, Page::Stashes, Some(row));
            self.send(stash(Stash::Inspect(Options::default())));
        }
        if !self.cx.data.bare {
            for (label, action) in [
                ("Apply stash…", Stash::Apply(false)),
                ("Pop stash…", Stash::Pop(false)),
                ("Apply and restore staged state…", Stash::Apply(true)),
                ("Pop and restore staged state…", Stash::Pop(true)),
            ] {
                if clicked(ui, label) {
                    if self.cx.data.files.is_empty() && self.cx.data.ongoing.is_none() {
                        self.send(stash(action));
                    } else {
                        self.state.manage.open(self.cx, Page::Stashes, Some(row));
                    }
                }
            }
            if clicked(ui, "Branch from stash…") {
                self.state
                    .manage
                    .focus(self.cx, Page::Stashes, row, "Branch from stash");
            }
        }
        if clicked(ui, "Drop stash…") {
            self.send(stash(Stash::Drop));
        }
    }
}
