//! Select refs by snapshot row. Remote deletion uses the configured remote and short destination.
use super::{Intent, Menu, Page, Request, clicked};
use egui::Ui;
use witty_protocol::{
    GitRefKind,
    review::Options,
    write::{
        manage::{Name, Stash},
        remote,
    },
};

impl Menu<'_, '_> {
    pub(super) fn named(&mut self, ui: &mut Ui, row: u32) {
        let r = &self.cx.data.references[row as usize];
        match r.kind {
            GitRefKind::Branch => self.branch(ui, row, &r.name),
            GitRefKind::RemoteBranch => self.tracking(ui, row, &r.name),
            GitRefKind::Tag => {
                if clicked(ui, "Push tag…") {
                    self.action = Some(self.state.remote.publish(self.cx, &r.name, true).into());
                }
                if clicked(ui, "Verify tag signature…") {
                    self.action = self
                        .state
                        .extensions
                        .verify(self.cx, Some(row))
                        .map(Into::into);
                }
                if clicked(ui, "Delete tag…") {
                    self.send(Intent::Manage(Request::Delete(row)));
                }
            }
            GitRefKind::Stash => self.stash(ui, row),
            GitRefKind::Remote => {}
        }
    }

    fn branch(&mut self, ui: &mut Ui, row: u32, name: &Name) {
        let data = self.cx.data;
        let current =
            data.branch == *name && data.references[row as usize].oid == data.head && !data.bare;
        if current && let Some((upstream, _, _)) = &data.upstream {
            if let Some(oid) = data
                .references
                .iter()
                .find(|r| r.kind == GitRefKind::RemoteBranch && r.name == *upstream)
                .and_then(|r| r.oid.as_ref())
                && Some(oid) != data.head.as_ref()
                && data.ongoing.is_none()
                && !self.state.integration.dirty()
            {
                self.integrate(
                    ui,
                    &format!("Fast-forward to {upstream}…"),
                    witty_protocol::write::integration::Mode::FastForward,
                    oid,
                    false,
                );
            }
            if clicked(ui, &format!("Pull from {upstream}…")) {
                self.action = Some(
                    self.state
                        .remote
                        .show(self.cx, super::super::remote::Page::Pull, None)
                        .into(),
                );
            }
            ui.separator();
        }
        let other = data
            .worktrees
            .iter()
            .find(|w| w.branch == *name && !w.prunable && w.path != data.root);
        let occupied = current
            || data
                .worktrees
                .iter()
                .any(|w| w.branch == *name && !w.prunable);
        if let Some(w) = other {
            if clicked(ui, "Open checkout in next tab") {
                self.send(Intent::Open(w.path.clone()));
            }
        } else {
            if !occupied && !data.bare && clicked(ui, "Switch branch…") {
                if data.files.is_empty() && data.ongoing.is_none() {
                    self.send(Intent::Manage(Request::Switch(row)));
                } else {
                    self.state.manage.open(self.cx, Page::Branches, Some(row));
                }
            }
            if clicked(ui, "Rename branch…") {
                self.state
                    .manage
                    .focus(self.cx, Page::Branches, row, "Rename branch");
            }
        }
        if !occupied {
            self.manage(ui, "New worktree…", Page::Add, Some(row));
        }
        if clicked(ui, "Push branch…") {
            self.action = Some(self.state.remote.publish(self.cx, name, false).into());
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
        if !occupied {
            ui.separator();
        }
        if !occupied && clicked(ui, "Delete branch…") {
            self.send(Intent::Manage(Request::Delete(row)));
        }
    }

    fn tracking(&mut self, ui: &mut Ui, row: u32, full: &Name) {
        let remote = full.rmatch_indices('/').find_map(|(i, _)| {
            let peer = self
                .cx
                .data
                .references
                .iter()
                .find(|r| r.kind == GitRefKind::Remote && r.name.as_str() == &full[..i])?;
            Some((&peer.name, &full[i + 1..]))
        });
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
