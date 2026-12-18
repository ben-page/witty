//! Use the server's view of the active tab, its last published rows and live Witty
//! consumers. No path lookup or Git process runs here.
use std::path::Path;

use super::{INTERVAL, Input, Mode, Operation, Phase, Router, Tag};
use witty_core::git::{
    Failure, remote,
    write::{Basis, Problem, Request},
};
use witty_protocol::write::Command;

impl Router {
    pub(in crate::router::git) fn git_folder(&self, tag: Tag) -> Option<&str> {
        if self.connections.workspace_of(tag.window) != Some(tag.workspace) {
            return None;
        }
        self.model
            .workspace(tag.workspace)
            .and_then(|ws| ws.tabs.get(ws.active_tab))
            .filter(|tab| tab.id == tag.tab)
            .and_then(|tab| tab.git())
            .map(|git| git.folder.as_deref().unwrap_or_default())
    }

    pub(super) fn git_input(
        &mut self,
        tag: Tag,
        generation: u64,
        folder: String,
        command: &Command,
    ) -> Result<Input, Problem> {
        if self.ending || self.takeover.is_active() {
            return Err(Failure::Busy.into());
        }
        let w = self.git.windows.entry(tag.window).or_default();
        if tag.request <= w.last_action || w.workspace.is_some_and(|ws| ws != tag.workspace) {
            return Err(Problem::invalid());
        }
        w.workspace = Some(tag.workspace);
        w.last_action = tag.request;
        if let Command::Prepare(req) = command
            && let Some(request) = req.creation()
        {
            if generation != 0 {
                return Err(Problem::invalid());
            }
            return Ok(Input {
                request,
                folder,
                pin: None,
                basis: Basis::default(),
                mode: Mode::Once,
            });
        }
        let rows = w
            .rows
            .as_ref()
            .filter(|r| r.tab == tag.tab && r.generation == generation)
            .ok_or_else(Problem::stale)?;
        let id = w
            .pins
            .get(&tag.tab)
            .and_then(|p| p.get(&folder))
            .ok_or_else(Problem::stale)?;
        if id.root.path != rows.basis.board.root {
            return Err(Problem::stale());
        }
        let (request, mode) = match command {
            Command::Prepare(r) => (r.resolve(&rows.basis, rows.as_ref())?, Mode::Once),
            Command::Watch(name) => (fetch(name), Mode::Subscribe(name.clone())),
            Command::Tick => {
                let watch = w
                    .subscriptions
                    .get_mut(&tag.tab)
                    .filter(|s| s.pin == *id)
                    .ok_or_else(Problem::invalid)?;
                if watch.next > self.now.at {
                    return Err(Failure::Busy.into());
                }
                watch.next = self.now.at + INTERVAL;
                (fetch(&watch.name), Mode::Background(watch.endpoint.clone()))
            }
            _ => return Err(Problem::invalid()),
        };
        Ok(Input {
            request,
            mode,
            pin: Some(id.clone()),
            basis: rows.basis.clone(),
            folder,
        })
    }

    pub(super) fn authorize(&self, op: &Operation) -> Result<(), Problem> {
        let tag = op.owner;
        if self.ending || self.git_folder(tag) != Some(&op.input.folder) {
            return Err(Failure::Cancelled.into());
        }
        if let Some(id) = &op.input.pin {
            let w = self
                .git
                .windows
                .get(&tag.window)
                .ok_or_else(Problem::stale)?;
            if w.pins.get(&tag.tab).and_then(|p| p.get(&op.input.folder)) != Some(id)
                || w.rows
                    .as_ref()
                    .is_none_or(|r| r.tab != tag.tab || r.generation != op.input.basis.generation)
            {
                return Err(Problem::stale());
            }
        }
        if let Phase::Applying(plan) | Phase::Reviewing(plan, _) = &op.phase {
            self.check_occupancy(&plan.exclusive)?;
        }
        Ok(())
    }

    pub(super) fn check_occupancy(&self, paths: &[String]) -> Result<(), Problem> {
        if paths.is_empty() {
            return Ok(());
        }
        let inside = |name: &str| paths.iter().any(|root| Path::new(name).starts_with(root));
        for wk in self.model.workspaces() {
            for tab in &wk.tabs {
                let Some(folder) = tab.git().and_then(|git| git.folder.as_deref()) else {
                    continue;
                };
                if inside(folder)
                    || self.git.windows.values().any(|w| {
                        w.pins
                            .get(&tab.id)
                            .and_then(|p| p.get(folder))
                            .is_some_and(|id| inside(&id.root.path))
                    })
                {
                    return Err(Problem::new(
                        "Another Git tab is using this worktree. Close it or switch worktrees first.",
                    ));
                }
            }
            for terminal in wk.terminals() {
                let Some(t) = self.model.terminal(terminal) else {
                    continue;
                };
                let checkout = t
                    .context
                    .as_ref()
                    .and_then(|c| c.git.as_ref())
                    .and_then(|g| g.worktree.as_deref());
                if t.cwd.path().is_some_and(inside) || checkout.is_some_and(inside) {
                    return Err(Problem::new(
                        "A terminal or agent is using this worktree. Move it to another directory or close it first.",
                    ));
                }
            }
        }
        Ok(())
    }

    pub(super) fn refresh_contexts(&mut self, input: &Input) {
        let Some(pin) = &input.pin else { return };
        for wk in self.model.workspaces() {
            for terminal in wk.terminals() {
                let Some(t) = self.model.terminal(terminal) else {
                    continue;
                };
                let repo = t
                    .context
                    .as_ref()
                    .and_then(|c| c.git.as_ref())
                    .map(|g| g.repo.as_str());
                if repo == Some(pin.common.path.as_str())
                    || t.cwd
                        .path()
                        .is_some_and(|cwd| Path::new(cwd).starts_with(&pin.root.path))
                {
                    self.context.refresh(terminal);
                }
            }
        }
    }
}

fn fetch(name: &str) -> Request {
    Request::Remote(Box::new(remote::Request::Fetch {
        name: name.to_owned(),
        prune: false,
    }))
}
