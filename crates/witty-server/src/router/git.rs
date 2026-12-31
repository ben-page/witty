//! Approval, selection and reply routing for interactive Git reads. One pending read per
//! window. The `actions` coordinator uses the rows in `selection`. The `worker` pool
//! reads Git off the router, then `reply` installs results for the visible tab.
//! The `change` module coalesces filesystem notifications for that tab.

use std::collections::HashMap;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use witty_core::git::{Failure, Identity, Query, Reader, WorktreePins};
use witty_core::{TabId, WindowId, WorkspaceId};
use witty_protocol::{GitAnswer, GitQuery, ServerMsg};

use super::{Router, RouterMsg};

mod actions;
mod change;
pub(crate) use actions::Notice;
pub(crate) use change::Change;
mod reply;
mod selection;
use selection::Rows;
mod worker;
pub(crate) use worker::Completion;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Tag {
    pub(super) window: WindowId,
    pub(super) workspace: WorkspaceId,
    pub(super) tab: TabId,
    pub(super) request: u64,
}

impl Tag {
    pub(super) fn new(window: WindowId, workspace: WorkspaceId, tab: TabId, request: u64) -> Self {
        Self {
            window,
            workspace,
            tab,
            request,
        }
    }

    fn reply(self, answer: GitAnswer) -> ServerMsg {
        ServerMsg::GitResult {
            workspace: self.workspace.into(),
            tab: self.tab.into(),
            request: self.request,
            answer,
        }
    }
}

struct Pending {
    tag: Tag,
    cancel: Arc<AtomicBool>,
    expires: Instant,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

#[derive(Default)]
struct Window {
    workspace: Option<WorkspaceId>,
    last: u64,
    last_action: u64,
    pins: HashMap<TabId, WorktreePins<Identity>>,
    linked: HashMap<TabId, Vec<Identity>>,
    rows: Option<Box<Rows>>,
    // Only the most recently hidden snapshot. No command resolves against these rows.
    parked: Option<(Instant, Box<Rows>)>,
    pending: Option<Pending>,
}

// This limits how long a hidden view holds memory and a watcher. The window
// schedules freshness checks independently when the view is visible.
const TAB_GRACE: Duration = Duration::from_mins(3);

impl Window {
    /// Restore before evicting so two Git tabs can trade places.
    /// Return any discarded generation for the window to release as well.
    fn switch_rows(&mut self, active: Option<TabId>, now: Instant) -> Option<Box<Rows>> {
        let leaving = self.rows.take_if(|r| Some(r.tab) != active);
        if let Some((_, rows)) = self
            .parked
            .take_if(|(until, r)| now < *until && Some(r.tab) == active)
        {
            self.rows = Some(rows);
        }
        let (_, expired) = if let Some(rows) = leaving {
            self.parked.replace((now + TAB_GRACE, rows))
        } else {
            self.parked.take_if(|(until, _)| now >= *until)
        }?;
        Some(expired)
    }

    fn prepare(
        &mut self,
        tag: Tag,
        folder: &str,
        generation: u64,
        query: GitQuery,
    ) -> Result<(Option<Identity>, Query), Failure> {
        if matches!(query, GitQuery::Recall) {
            if generation != 0 {
                return Err(Failure::Invalid);
            }
            return Ok((None, Query::Snapshot));
        }
        if let GitQuery::Approve(path) = query {
            if generation != 0 || folder.is_empty() || path.as_str() != folder {
                return Err(Failure::Invalid);
            }
            if let Some(pins) = self.pins.get_mut(&tag.tab) {
                pins.forget(folder);
            }
            self.rows = None;
            return Ok((None, Query::Snapshot));
        }
        let id = self
            .pins
            .get(&tag.tab)
            .and_then(|p| p.get(folder))
            .or_else(|| {
                // Only a first, unselected status read can inherit another tab's verified
                // link. Row handles and approvals never come from a client-supplied path.
                if generation != 0 || !matches!(query, GitQuery::Refresh) {
                    return None;
                }
                self.linked
                    .values()
                    .flatten()
                    .find(|id| id.root.path == folder)
            })
            .ok_or(Failure::Replaced)?;
        let read = if matches!(query, GitQuery::Forget) {
            if !self
                .rows
                .as_ref()
                .is_some_and(|r| r.tab == tag.tab && r.generation == generation)
            {
                return Err(Failure::Invalid);
            }
            Query::Snapshot
        } else if matches!(query, GitQuery::Refresh) {
            Query::Snapshot
        } else {
            self.rows
                .as_ref()
                .filter(|r| r.tab == tag.tab && r.generation == generation)
                .ok_or(Failure::Invalid)?
                .resolve(&query)?
        };
        Ok((Some(id.clone()), read))
    }
}

pub(super) struct Reads {
    pool: Option<worker::Pool>,
    windows: HashMap<WindowId, Window>,
    outstanding: usize,
    limit: Duration,
    actions: actions::Coordinator,
}

impl Reads {
    pub(super) fn new(
        reader: Option<&Arc<dyn Reader>>,
        tx: &Sender<RouterMsg>,
        limit: Duration,
    ) -> std::io::Result<Self> {
        Ok(Self {
            pool: reader.map(|r| worker::start(r, tx)).transpose()?,
            windows: HashMap::new(),
            outstanding: 0,
            limit,
            actions: actions::Coordinator::new(reader.cloned(), tx.clone()),
        })
    }

    pub(super) fn busy(&self) -> bool {
        !self.actions.idle()
    }

    /// Also runs before handover, where the old router intentionally skips destructors.
    pub(super) fn shutdown(&mut self) {
        self.actions.shutdown();
        self.windows.clear();
        if let Some(pool) = self.pool.take() {
            pool.stop();
        }
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        self.windows
            .values()
            .flat_map(|w| {
                [
                    w.pending.as_ref().map(|p| p.expires),
                    w.parked.as_ref().map(|(until, _)| *until),
                ]
            })
            .flatten()
            .chain(self.actions.deadline())
            .min()
    }

    fn submit(
        &mut self,
        tag: Tag,
        folder: &str,
        generation: u64,
        query: GitQuery,
        now: Instant,
    ) -> Result<(), Failure> {
        let jobs = &self.pool.as_ref().ok_or(Failure::Unavailable)?.jobs;
        let window = self.windows.entry(tag.window).or_default();
        if tag.request <= window.last {
            return Err(Failure::Invalid);
        }
        window.workspace = Some(tag.workspace);
        window.last = tag.request;
        let access = match query {
            GitQuery::Recall => Some(worker::Access::Recall),
            GitQuery::Forget => Some(worker::Access::Forget),
            _ => None,
        };
        let (pinned, query) = window.prepare(tag, folder, generation, query)?;
        window.pending = None;
        if self.outstanding >= worker::SLOTS {
            return Err(Failure::Busy);
        }
        let listener = window
            .rows
            .as_ref()
            .filter(|r| r.tab == tag.tab)
            .and_then(|r| r.listener.as_ref());
        if matches!(query, Query::Snapshot | Query::CheckWalk(_))
            && let Some(l) = listener
        {
            l.rearm();
        }
        let cancel = Arc::new(AtomicBool::new(false));
        jobs.try_send(worker::Job {
            observe: listener.is_none(),
            access,
            tag,
            folder: folder.to_owned(),
            pinned,
            query,
            cancel: cancel.clone(),
        })
        .map_err(|_| Failure::Busy)?;
        self.outstanding += 1;
        // Also bound filesystem stalls that happen before Git can be spawned.
        window.pending = Some(Pending {
            tag,
            cancel,
            expires: now + self.limit,
        });
        Ok(())
    }
}

impl Router {
    /// A tab's verified checkout survives switching away even though its rows do not.
    /// Never launch in a picker candidate or a bare repository.
    pub(super) fn git_worktree(&self, window: WindowId, ws: WorkspaceId) -> Option<String> {
        let workspace = self.model.workspace(ws)?;
        let tab = workspace.tabs.get(workspace.active_tab)?;
        let folder = tab.git()?.folder.as_deref()?;
        let w = self
            .git
            .windows
            .get(&window)
            .filter(|w| w.workspace == Some(ws))?;
        let pin = w.pins.get(&tab.id)?.get(folder)?;
        (pin.root != pin.git_dir).then(|| pin.root.path.clone())
    }

    /// Use the exact path that was listed, even if a refresh reordered the rows.
    /// Never redirect a delayed click to a different tab or carry an old read across a switch.
    pub(super) fn select_worktree(
        &mut self,
        window: WindowId,
        ws: WorkspaceId,
        tab: TabId,
        folder: String,
        another: bool,
    ) -> Vec<witty_core::Effect> {
        let Some(w) = self.git.windows.get_mut(&window) else {
            return Vec::new();
        };
        let listed = match &w.rows {
            Some(rows) => rows.tab == tab && rows.worktrees.contains(&folder),
            None => {
                !another && w.pins.get(&tab).and_then(WorktreePins::latest) == Some(folder.as_str())
            }
        };
        if w.workspace != Some(ws)
            || !listed
            || self
                .model
                .workspace(ws)
                .and_then(|wk| wk.tabs.get(wk.active_tab))
                .is_none_or(|t| t.id != tab)
        {
            return Vec::new();
        }
        if another {
            return self
                .model
                .open_git(ws, witty_core::GitTab::new(Some(folder), None), true);
        }
        let changes = self.model.switch_git_worktree(ws, tab, folder);
        if !changes.is_empty() {
            w.pending = None;
            w.rows = None;
        }
        changes
    }

    pub(super) fn read_git(
        &mut self,
        window: WindowId,
        workspace: WorkspaceId,
        tab: TabId,
        request: u64,
        generation: u64,
        query: GitQuery,
    ) {
        let tag = Tag {
            window,
            workspace,
            tab,
            request,
        };
        let Some(folder) = self
            .model
            .workspace(workspace)
            .and_then(|w| w.tabs.get(w.active_tab))
            .filter(|t| t.id == tab)
            .and_then(|t| t.git())
            .map(|git| git.folder.as_deref().unwrap_or_default())
        else {
            return;
        };
        if let Err(e) = self.git.submit(tag, folder, generation, query, self.now.at) {
            self.connections.send(window, tag.reply(e.into()));
        }
    }

    pub(super) fn git_done(&mut self, done: Completion) {
        self.git.outstanding = self.git.outstanding.saturating_sub(1);
        let tag = done.tag;
        // Revocation has already been saved, even if the originating tab moved.
        if let Ok(worker::Reply {
            update: Some(worker::Update::Picker(Some(common))),
            ..
        }) = &done.result
        {
            self.revoke_repository(tag, common);
        }
        let Some(w) = self.git.windows.get_mut(&tag.window) else {
            return;
        };
        if !w.pending.as_ref().is_some_and(|p| p.tag == tag) {
            return;
        }
        w.pending = None;
        let Some(folder) = self
            .model
            .workspace(tag.workspace)
            .filter(|_| self.connections.workspace_of(tag.window) == Some(tag.workspace))
            .and_then(|ws| ws.tabs.get(ws.active_tab))
            .filter(|t| t.id == tag.tab)
            .and_then(|t| t.git())
            .map(|git| git.folder.as_deref().unwrap_or_default())
        else {
            return;
        };
        let Some(mut answer) = w.complete(tag, folder, done.result) else {
            return;
        };
        if let GitAnswer::Snapshot(data) = &mut answer
            && let Some(pin) = w.pins.get(&tag.tab).and_then(|pins| pins.get(folder))
            && let Some(rows) = &w.rows
        {
            self.git
                .actions
                .register(tag, folder, pin, &rows.basis.board, data, self.now.at);
        }
        self.connections.send(tag.window, tag.reply(answer));
    }

    /// Release grants for closed or moved tabs as part of the structural change, even when the
    /// user immediately moves one back. Never park rows for a tab that left this workspace.
    pub(super) fn active_git_context(
        &self,
        window: WindowId,
        ws: WorkspaceId,
        tab: TabId,
    ) -> Option<(String, Identity, witty_core::git::write::Basis)> {
        if self.connections.workspace_of(window) != Some(ws) {
            return None;
        }
        let folder = self
            .model
            .workspace(ws)
            .and_then(|wk| wk.tabs.get(wk.active_tab))
            .filter(|t| t.id == tab)
            .and_then(|t| t.git())
            .and_then(|g| g.folder.as_deref())?;
        let w = self.git.windows.get(&window)?;
        let rows = w.rows.as_ref().filter(|r| r.tab == tab)?;
        let pin = w.pins.get(&tab).and_then(|p| p.get(folder))?;
        if pin.root.path != rows.basis.board.root {
            return None;
        }
        Some((folder.to_owned(), pin.clone(), rows.basis.clone()))
    }

    pub(super) fn prune_git(&mut self, ws: WorkspaceId) {
        self.prune_hosting(ws);
        self.prune_polls();
        if self.git.windows.is_empty() {
            return;
        }
        let Some(workspace) = self.model.workspace(ws) else {
            return;
        };
        let Some(w) = workspace
            .shown_in
            .and_then(|id| self.git.windows.get_mut(&id))
        else {
            return;
        };
        let present = |id| workspace.tabs.iter().any(|t| t.id == id);
        w.rows.take_if(|r| !present(r.tab));
        w.parked.take_if(|(_, r)| !present(r.tab));
        w.pending.take_if(|p| !present(p.tag.tab));
        w.linked.retain(|id, _| present(*id));
        w.pins.retain(|id, _| present(*id));
    }

    pub(super) fn expire_git(&mut self) {
        self.expire_hosting();
        self.poll_repositories();
        self.expire_actions();
        if self.git.windows.is_empty() {
            return;
        }
        let attached = self.git.windows.len();
        self.git.windows.retain(|window, w| {
            let Some(ws) = self.connections.workspace_of(*window) else {
                return false;
            };
            if Some(ws) != w.workspace {
                return false;
            }
            let Some(wk) = self.model.workspace(ws) else {
                return false;
            };
            let active = wk.tabs.get(wk.active_tab).map(|tab| tab.id);
            if let Some(expired) = w.switch_rows(active, self.now.at) {
                self.connections.send(*window, expired.expired(ws));
            }
            if let Some(p) = &w.pending {
                if Some(p.tag.tab) != active || self.ending {
                    w.pending = None;
                } else if p.expires <= self.now.at {
                    self.connections
                        .send(*window, p.tag.reply(Failure::Timeout.into()));
                    w.pending = None;
                }
            }
            true
        });
        if attached != self.git.windows.len() {
            self.prune_polls();
        }
    }
}

#[cfg(test)]
mod tests;
