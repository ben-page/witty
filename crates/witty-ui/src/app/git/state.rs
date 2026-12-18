//! Preserve a file comparison or commit by identity across refreshes, never by list position.

use super::{
    GitAnswer, GitPageView, GitQuery, GitSnapshot, REFRESH_SECS, TabContentView, TabView, WirePath,
    diff, graph,
};
use witty_protocol::GitFile;

pub(super) struct Board {
    pub data: Box<GitSnapshot>,
    pub changes: Vec<Change>,
    pub lanes: Vec<graph::Lane>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Group {
    Conflicts,
    Unstaged,
    Staged,
}

impl Group {
    pub fn label(self) -> &'static str {
        match self {
            Self::Conflicts => "Conflicts",
            Self::Unstaged => "Unstaged",
            Self::Staged => "Staged",
        }
    }
    fn includes(self, f: &GitFile) -> bool {
        match self {
            Self::Conflicts => f.conflict,
            Self::Unstaged => !f.conflict && f.xy[1] != b'.',
            Self::Staged => !f.conflict && !matches!(f.xy[0], b'.' | b'?'),
        }
    }
}

pub(super) struct Change {
    pub group: Group,
    pub row: u32,
}

impl Change {
    pub fn query(&self) -> GitQuery {
        GitQuery::File {
            row: self.row,
            staged: self.group == Group::Staged,
        }
    }
}

impl Board {
    fn new(data: Box<GitSnapshot>) -> Self {
        let mut changes = Vec::new();
        for group in [Group::Conflicts, Group::Unstaged, Group::Staged] {
            for (row, f) in (0_u32..).zip(data.files.iter()) {
                if group.includes(f) {
                    changes.push(Change { group, row });
                }
            }
        }
        let lanes = graph::lanes(&data.commits);
        Self {
            data,
            changes,
            lanes,
        }
    }
}

/// UI preferences outlive a switch to another tab. Only the active view holds the board and patch.
#[allow(clippy::struct_excessive_bools)] // Independent focus, visibility, selection and approval state.
pub(super) struct View {
    pub folder: Option<WirePath>,
    pub path: String,
    pub authorized: bool,
    pub board: Option<Board>,
    pub preview: Option<diff::Patch>,
    pub error: Option<String>,
    pub pending: Option<(u64, GitQuery)>,
    pending_until: f64,
    pub generation: u64,
    pub refresh_at: f64,
    pub compact_patch: bool,
    pub search: String,
    pub sidebar: bool,
    page: GitPageView,
    file: Option<(String, bool)>,
    commit: Option<String>,
    load_preview: bool,
    focused: bool,
}

impl View {
    pub fn new(tab: &TabView) -> Option<Self> {
        let TabContentView::Git { folder, page, .. } = &tab.content else {
            return None;
        };
        Some(Self {
            folder: folder.clone(),
            path: String::new(),
            authorized: false,
            board: None,
            preview: None,
            error: None,
            pending: None,
            pending_until: 0.0,
            generation: 0,
            refresh_at: 0.0,
            compact_patch: false,
            search: String::new(),
            sidebar: true,
            page: *page,
            file: None,
            commit: None,
            load_preview: false,
            focused: false,
        })
    }

    pub fn leave(&mut self) {
        self.board = None;
        self.preview = None;
        self.pending = None;
        self.refresh_at = 0.0;
        self.load_preview = false;
        self.focused = false;
    }

    pub fn page(&self) -> GitPageView {
        self.page
    }

    pub fn switch(&mut self, page: GitPageView) {
        if self.page == page {
            return;
        }
        self.page = page;
        self.preview = None;
        self.compact_patch = false;
        self.error = None;
        self.search.clear();
        if self
            .pending
            .as_ref()
            .is_some_and(|(_, q)| matches!(q, GitQuery::File { .. } | GitQuery::Commit(_)))
        {
            self.pending = None;
        }
        self.load_preview = true;
    }

    pub fn selected(&self) -> Option<GitQuery> {
        let b = self.board.as_ref()?;
        match self.page {
            GitPageView::History => {
                let id = self.commit.as_deref().or(b.data.head.as_deref());
                let index = (0_u32..)
                    .zip(b.data.commits.iter())
                    .find(|(_, c)| Some(c.oid.as_str()) == id)
                    .map_or(0, |(i, _)| i);
                (!b.data.commits.is_empty()).then_some(GitQuery::Commit(index))
            }
            GitPageView::Auto | GitPageView::Changes => b
                .changes
                .iter()
                .find(|c| {
                    self.file.as_ref().is_some_and(|(path, staged)| {
                        *staged == (c.group == Group::Staged)
                            && b.data.files[c.row as usize].path.as_str() == path
                    })
                })
                .or_else(|| b.changes.first())
                .map(Change::query),
        }
    }

    /// Remember an identity rather than a row number. Only the same selection can keep a
    /// preview across a refresh. A working file may also have changed in place.
    pub fn choose(&mut self, query: &GitQuery) {
        let Some(b) = &self.board else { return };
        match *query {
            GitQuery::File { row, staged } => {
                let Some(f) = b.data.files.get(row as usize) else {
                    return;
                };
                if self
                    .file
                    .as_ref()
                    .is_some_and(|(path, index)| path == f.path.as_str() && *index == staged)
                {
                    return;
                }
                self.file = Some((f.path.to_string(), staged));
            }
            GitQuery::Commit(row) => {
                let Some(c) = b.data.commits.get(row as usize) else {
                    return;
                };
                if self.commit.as_deref() == Some(c.oid.as_str()) {
                    return;
                }
                self.commit = Some(c.oid.to_string());
            }
            GitQuery::Approve(_) | GitQuery::Refresh => return,
        }
        self.preview = None;
    }

    /// The server may have advanced its row generation while the next snapshot is in flight.
    /// Apply a click to the current list now, then resolve its identity against that snapshot.
    pub fn wait_for_refresh(&mut self, query: &GitQuery) -> bool {
        if matches!(self.pending, Some((_, GitQuery::Refresh))) {
            if matches!(query, GitQuery::File { .. } | GitQuery::Commit(_)) {
                self.choose(query);
            }
            return true;
        }
        false
    }

    pub fn start(&mut self, id: u64, query: &GitQuery, now: f64) {
        self.pending = Some((id, query.clone()));
        // Allow the router's twelve-second timeout to arrive before recovering locally.
        self.pending_until = now + 15.0;
        self.error = None;
        self.refresh_at = now + REFRESH_SECS;
        if matches!(query, GitQuery::File { .. } | GitQuery::Commit(_)) {
            self.choose(query);
            self.load_preview = false;
        }
    }

    /// The server cancels reads when their tab leaves. A coalesced workspace view
    /// can hide that departure from us. Bound the wait even if no reply is coming.
    pub fn remaining(&mut self, now: f64) -> Option<std::time::Duration> {
        self.pending.as_ref()?;
        if now < self.pending_until {
            return Some(std::time::Duration::from_secs_f64(self.pending_until - now));
        }
        self.pending = None;
        self.preview = None;
        self.error = Some(if self.board.is_some() {
            "Git read interrupted. Refresh to try again.".into()
        } else {
            self.authorized = false;
            self.leave();
            "Git read interrupted. Check the folder and try again.".into()
        });
        None
    }

    pub fn next_read(&mut self, now: f64, focused: bool) -> Option<GitQuery> {
        let regained = focused && !self.focused;
        self.focused = focused;
        if !self.authorized || !focused || self.pending.is_some() || self.error.is_some() {
            return None;
        }
        if std::mem::take(&mut self.load_preview)
            && let Some(q) = self.selected()
        {
            return Some(q);
        }
        (regained || now >= self.refresh_at || self.board.is_none()).then_some(GitQuery::Refresh)
    }

    pub fn receive(&mut self, id: u64, query: GitQuery, answer: GitAnswer) {
        match answer {
            GitAnswer::Snapshot(data) => {
                self.authorized = true;
                self.generation = id;
                if self.page == GitPageView::Auto || data.bare {
                    self.page = if data.files.is_empty() {
                        GitPageView::History
                    } else {
                        GitPageView::Changes
                    };
                }
                self.board = Some(Board::new(data));
                if let Some(q) = self.selected() {
                    self.choose(&q);
                    self.load_preview =
                        self.preview.is_none() || matches!(q, GitQuery::File { .. });
                } else {
                    self.preview = None;
                    self.load_preview = false;
                }
            }
            GitAnswer::Preview { text, truncated } => {
                if Some(query) == self.selected() {
                    self.preview = Some(diff::Patch::new(text.into_string(), truncated));
                }
            }
            GitAnswer::Error { message, reconnect } => {
                self.preview = None;
                self.error = Some(message.into_string());
                if reconnect || matches!(query, GitQuery::Approve(_)) {
                    self.authorized = false;
                    self.leave();
                }
            }
        }
    }
}
