//! Translate the displayed rows to server-owned object IDs and exact path bytes.
//! A refresh drops all secondary selections, even if the tab ID stays unchanged.

use std::{
    collections::{HashSet, VecDeque},
    sync::Arc,
};
use witty_core::TabId;
use witty_core::git::{DiffOptions, Failure, Query, Scope, Snapshot, history::Walk, write::Basis};
use witty_protocol::GitQuery;
use witty_protocol::review::{Oid, PathKey, Publication, Selections};

#[cfg(test)]
mod tests;

const MAX_REPLIES: usize = 24;
const MAX_BYTES: usize = 16 * 1024 * 1024;

pub(super) struct Rows {
    pub listener: Option<super::change::Listener>,
    pub tab: TabId,
    pub generation: u64,
    pub fetch_changed: bool,
    pub worktrees: Vec<String>,
    pub linked: Vec<witty_core::git::Identity>,
    pub walk: Walk,
    pub basis: Basis,
    remote: HashSet<String>,
    recovery: HashSet<String>,
    known: HashSet<String>,
    replies: VecDeque<(usize, Publication)>,
    retained: usize,
}

impl Rows {
    pub(super) fn expired(&self, ws: witty_core::WorkspaceId) -> witty_protocol::ServerMsg {
        witty_protocol::ServerMsg::GitExpired {
            workspace: ws.into(),
            tab: self.tab.into(),
            generation: self.generation,
        }
    }

    pub(super) fn new(tab: TabId, generation: u64, mut s: Snapshot) -> Self {
        let mut known = HashSet::new();
        known.extend(s.head.iter().cloned());
        for commit in &s.commits {
            known.insert(commit.oid.clone());
            known.extend(commit.parents.iter().cloned());
        }
        known.extend(s.references.iter().filter_map(|r| r.oid.clone()));
        Self {
            listener: None,
            tab,
            generation,
            fetch_changed: false,
            known,
            linked: std::mem::take(&mut s.linked),
            worktrees: s
                .worktrees
                .iter()
                .filter(|t| !t.prunable)
                .map(|t| t.path.clone())
                .collect(),
            walk: s.walk.clone(),
            basis: Basis {
                generation,
                board: Arc::new(s),
                ..Basis::default()
            },
            remote: HashSet::new(),
            recovery: HashSet::new(),
            replies: VecDeque::new(),
            retained: 0,
        }
    }

    pub(super) fn remember_details(&mut self, id: u64, details: &witty_core::git::write::Details) {
        use witty_core::git::write::Details;
        match details {
            Details::Integration(d) => {
                self.basis.ticket = d.ticket().map(|t| (id, Arc::new(t.clone())));
            }
            Details::Remote(d) => {
                self.remote = d
                    .incoming
                    .iter()
                    .chain(&d.outgoing)
                    .map(|c| c.oid.clone())
                    .collect();
            }
            Details::Recovery(d) => {
                use witty_core::git::recovery::{CANDIDATES, Details::Log};
                self.recovery.clear();
                if let Log(entries) = d.as_ref() {
                    self.recovery
                        .extend(entries.iter().take(CANDIDATES).map(|e| e.oid.clone()));
                }
            }
            Details::Stage(_)
            | Details::Manage(_)
            | Details::Rewrite(_)
            | Details::Extensions(_)
            | Details::Local(_) => {}
        }
    }

    // Publication construction happens on the reader. Charge the byte budget before
    // retaining another batch so paging through path-heavy commits stays bounded.
    pub(super) fn remember(&mut self, p: Publication) {
        let cost = p.cost();
        if cost > MAX_BYTES {
            return;
        }
        while self.replies.len() >= MAX_REPLIES || self.retained + cost > MAX_BYTES {
            let Some((old, _)) = self.replies.pop_front() else {
                break;
            };
            self.retained -= old;
        }
        self.retained += cost;
        self.replies.push_back((cost, p));
    }

    pub(super) fn resolve(&self, q: &GitQuery) -> Result<Query, Failure> {
        let selection = match q {
            GitQuery::Recall | GitQuery::Forget | GitQuery::Approve(_) | GitQuery::Refresh => {
                return Err(Failure::Invalid);
            }
            GitQuery::Commit(i) => Query::Commit(
                self.basis
                    .board
                    .commits
                    .get(*i as usize)
                    .map(|c| c.oid.clone())
                    .ok_or(Failure::Invalid)?,
            ),
            GitQuery::Reference(i) => Query::Commit(
                self.basis
                    .board
                    .references
                    .get(*i as usize)
                    .and_then(|r| r.oid.clone())
                    .ok_or(Failure::Invalid)?,
            ),
            GitQuery::File { row, staged } => self.file(*row, *staged, DiffOptions::default())?,
            GitQuery::Working {
                row,
                staged,
                options,
            } => self.file(*row, *staged, (*options).into())?,
            GitQuery::Compare(patch) => {
                if patch.path.is_none() && patch.original.is_some() {
                    return Err(Failure::Invalid);
                }
                Query::Compare {
                    range: patch.range.resolve(self)?,
                    path: patch.path.map(|key| self.path(key)).transpose()?,
                    original: patch.original.map(|key| self.path(key)).transpose()?,
                    options: patch.options.into(),
                }
            }
            GitQuery::Editor(key) => Query::Editor(self.path(*key)?),
            GitQuery::History(page) => Query::History(Box::new(page.resolve(self, &self.walk)?)),
            GitQuery::Explore(request) => Query::Explore(Box::new(request.resolve(self)?)),
            GitQuery::CheckWalk => Query::CheckWalk(Box::new(self.walk.clone())),
        };
        Ok(selection)
    }

    fn file(&self, row: u32, staged: bool, options: DiffOptions) -> Result<Query, Failure> {
        let file = self
            .basis
            .board
            .files
            .get(row as usize)
            .ok_or(Failure::Invalid)?;
        let xy = file.xy;
        let scope = match (staged, file.conflict, xy) {
            (false, true, _) => Scope::Conflict,
            (false, false, [b'?', b'?']) => Scope::Untracked,
            (false, false, [_, y]) if y != b'.' => Scope::Unstaged,
            (true, false, [x, _]) if !matches!(x, b'.' | b'?') => Scope::Staged,
            _ => return Err(Failure::Invalid),
        };
        let renamed = matches!(xy[usize::from(!staged)], b'R' | b'C');
        Ok(Query::File {
            options,
            scope,
            path: file.path.clone(),
            original: if renamed { file.original.clone() } else { None },
        })
    }
}

impl Selections for Rows {
    fn oid(&self, id: &Oid) -> Result<String, Failure> {
        if self.known.contains(id.as_str())
            || self.remote.contains(id.as_str())
            || self.recovery.contains(id.as_str())
            || self.replies.iter().rev().any(|(_, p)| p.contains(id))
        {
            Ok(id.to_string())
        } else {
            Err(Failure::Invalid)
        }
    }

    fn path(&self, key: PathKey) -> Result<Vec<u8>, Failure> {
        if key.request == self.generation {
            let (row, original) = key.status_row();
            let file = self.basis.board.files.get(row).ok_or(Failure::Invalid)?;
            if original {
                return file.original.clone().ok_or(Failure::Invalid);
            }
            return Ok(file.path.clone());
        }
        self.replies
            .iter()
            .rev()
            .find_map(|(_, p)| p.lookup(key))
            .map(<[u8]>::to_vec)
            .ok_or(Failure::Invalid)
    }
}
