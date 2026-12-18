//! Approval, selection and reply routing for interactive Git reads. One pending read per
//! window. Only the visible tab keeps a selectable set of paths and object IDs.

use std::collections::HashMap;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use witty_core::git::{Failure, File, Identity, Query, Reader, Scope};
use witty_core::{TabId, WindowId, WorkspaceId};
use witty_protocol::{GitAnswer, GitQuery, ServerMsg};

use super::{Router, RouterMsg};

mod worker;
pub(crate) use worker::Completion;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Tag {
    window: WindowId,
    workspace: WorkspaceId,
    tab: TabId,
    request: u64,
}

impl Tag {
    fn reply(self, answer: GitAnswer) -> ServerMsg {
        ServerMsg::GitResult {
            workspace: self.workspace.into(),
            tab: self.tab.into(),
            request: self.request,
            answer,
        }
    }
}

struct Rows {
    tab: TabId,
    generation: u64,
    files: Vec<File>,
    commits: Vec<String>,
}

impl Rows {
    fn file(&self, row: u32, staged: bool) -> Option<Query> {
        let file = self.files.get(row as usize)?;
        let xy = file.xy;
        let scope = match (staged, file.conflict, xy) {
            (false, true, _) => Scope::Conflict,
            (false, false, [b'?', b'?']) => Scope::Untracked,
            (false, false, [_, y]) if y != b'.' => Scope::Unstaged,
            (true, false, [x, _]) if !matches!(x, b'.' | b'?') => Scope::Staged,
            _ => return None,
        };
        let renamed = matches!(xy[usize::from(!staged)], b'R' | b'C');
        Some(Query::File {
            scope,
            path: file.path.clone(),
            original: if renamed { file.original.clone() } else { None },
        })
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
    pins: HashMap<TabId, Identity>,
    rows: Option<Rows>,
    pending: Option<Pending>,
}

impl Window {
    fn prepare(
        &mut self,
        tag: Tag,
        folder: &str,
        generation: u64,
        query: GitQuery,
    ) -> Result<(Option<Identity>, Query), Failure> {
        if let GitQuery::Approve(path) = query {
            if generation != 0 || path.as_str() != folder {
                return Err(Failure::Invalid);
            }
            self.pins.remove(&tag.tab);
            self.rows = None;
            return Ok((None, Query::Snapshot));
        }
        let id = self.pins.get(&tag.tab).ok_or(Failure::Replaced)?;
        let rows = self
            .rows
            .as_ref()
            .filter(|r| r.tab == tag.tab && r.generation == generation);
        let read = match query {
            GitQuery::Refresh => Some(Query::Snapshot),
            GitQuery::Commit(i) => rows
                .and_then(|r| r.commits.get(i as usize))
                .cloned()
                .map(Query::Commit),
            GitQuery::File { row, staged } => rows.and_then(|r| r.file(row, staged)),
            GitQuery::Approve(_) => None,
        }
        .ok_or(Failure::Invalid)?;
        Ok((Some(id.clone()), read))
    }
}

pub(super) struct Reads {
    pool: Option<worker::Pool>,
    windows: HashMap<WindowId, Window>,
    outstanding: usize,
}

impl Reads {
    pub(super) fn new(
        reader: Option<&Arc<dyn Reader>>,
        tx: &Sender<RouterMsg>,
    ) -> std::io::Result<Self> {
        Ok(Self {
            pool: reader.map(|r| worker::start(r, tx)).transpose()?,
            windows: HashMap::new(),
            outstanding: 0,
        })
    }

    /// Also runs before handover, where the old router intentionally skips destructors.
    pub(super) fn shutdown(&mut self) {
        self.windows.clear();
        if let Some(pool) = self.pool.take() {
            pool.stop();
        }
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        self.windows
            .values()
            .filter_map(|w| Some(w.pending.as_ref()?.expires))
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
        let (pinned, query) = window.prepare(tag, folder, generation, query)?;
        window.pending = None;
        if self.outstanding >= worker::SLOTS {
            return Err(Failure::Busy);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        jobs.try_send(worker::Job {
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
            expires: now + Duration::from_secs(12),
        });
        Ok(())
    }
}

impl Router {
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
            .and_then(|t| t.git()?.folder.as_deref())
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
        let Some(w) = self.git.windows.get_mut(&tag.window) else {
            return;
        };
        if !w.pending.as_ref().is_some_and(|p| p.tag == tag) {
            return;
        }
        w.pending = None;
        if self.connections.workspace_of(tag.window) != Some(tag.workspace)
            || !self.model.workspace(tag.workspace).is_some_and(|ws| {
                ws.tabs
                    .get(ws.active_tab)
                    .is_some_and(|t| t.id == tag.tab && t.git().is_some())
            })
        {
            return;
        }
        let answer = match done.result {
            Ok(reply) => {
                if let Some((id, rows)) = reply.board {
                    w.pins.insert(tag.tab, id);
                    w.rows = Some(rows);
                }
                reply.answer
            }
            Err(e) => {
                if matches!(
                    e,
                    Failure::Replaced | Failure::Repository | Failure::Unavailable
                ) {
                    w.pins.remove(&tag.tab);
                    w.rows = None;
                }
                e.into()
            }
        };
        self.connections.send(tag.window, tag.reply(answer));
    }

    /// Release grants for closed or moved tabs as part of the structural change, even when the
    /// user immediately moves one back. An inactive tab retains its pin but no selectable rows.
    pub(super) fn prune_git(&mut self, ws: WorkspaceId) {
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
        w.pins
            .retain(|id, _| workspace.tabs.iter().any(|t| t.id == *id));
    }

    pub(super) fn expire_git(&mut self) {
        if self.git.windows.is_empty() {
            return;
        }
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
            if w.rows.as_ref().is_some_and(|r| Some(r.tab) != active) {
                w.rows = None;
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
    }
}

#[cfg(test)]
mod tests;
