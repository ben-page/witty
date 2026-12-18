//! Preserve a file comparison or commit by identity across refreshes. The `selection` module
//! resolves selections and the `navigation` module moves between pages and details.

mod navigation;
mod selection;

use super::{
    GitAnswer, GitPageView, GitQuery, GitSnapshot, REFRESH_SECS, TabContentView, TabView, WirePath,
    diff, graph,
};
use witty_protocol::GitFile;

pub(super) struct Board {
    pub data: Box<GitSnapshot>,
    pub changes: Vec<Change>,
    pub lists: super::panel::Lists,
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
        let lists = super::panel::Lists::new(&data);
        Self {
            data,
            changes,
            lists,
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
    pub preparing: Option<super::prepare::Work>,
    pub error: Option<String>,
    pub pending: Option<(u64, GitQuery)>,
    pending_until: f64,
    pub generation: u64,
    pub refresh_at: f64,
    pub compact_patch: bool,
    pub reveal: bool,
    pub history: graph::History,
    pub viewer: diff::Viewer,
    pub sidebar: super::panel::Sidebar,
    pub review: super::review::Review,
    pub queued: Option<super::review::Intent>,
    pub notice: Option<String>,
    recent: witty_core::git::WorktreePins<()>,
    page: GitPageView,
    file: Option<(String, bool)>,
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
            preparing: None,
            error: None,
            pending: None,
            pending_until: 0.0,
            generation: 0,
            refresh_at: 0.0,
            compact_patch: false,
            reveal: false,
            history: graph::History::default(),
            viewer: diff::Viewer::default(),
            sidebar: super::panel::Sidebar::default(),
            review: super::review::Review::default(),
            queued: None,
            notice: None,
            recent: witty_core::git::WorktreePins::default(),
            page: *page,
            file: None,
            load_preview: false,
            focused: false,
        })
    }

    /// A worktree change keeps the tab ID. Keep view preferences and an indication
    /// of which paths the server can recheck, never a board or an in-flight read.
    pub fn reconcile(&mut self, tab: &TabView) -> bool {
        let TabContentView::Git { folder, .. } = &tab.content else {
            return false;
        };
        if *folder != self.folder {
            let Some(mut next) = Self::new(tab) else {
                return false;
            };
            next.recent = std::mem::take(&mut self.recent);
            next.authorized = folder
                .as_deref()
                .is_some_and(|f| next.recent.get(f).is_some());
            self.sidebar.dismiss();
            next.sidebar = std::mem::take(&mut self.sidebar);
            *self = next;
        }
        true
    }

    pub fn clear_patch(&mut self) {
        self.preview = None;
        self.preparing = None;
    }

    pub fn leave(&mut self) {
        self.viewer.reset_target();
        self.history.received();
        self.sidebar.dismiss();
        self.queued = None;
        self.notice = None;
        self.review.reset();
        self.board = None;
        self.clear_patch();
        self.pending = None;
        self.refresh_at = 0.0;
        self.load_preview = false;
        self.focused = false;
    }

    pub fn previous(&self) -> Option<WirePath> {
        let path = self.recent.latest()?;
        (path != self.folder.as_deref()?)
            .then(|| WirePath::new(path))
            .flatten()
    }

    pub fn page(&self) -> GitPageView {
        self.page
    }

    pub fn switch(&mut self, page: GitPageView) {
        if self.page == page {
            return;
        }
        self.page = page;
        self.queued = None;
        self.clear_patch();
        self.compact_patch = false;
        self.error = None;
        self.history.clear_filter();
        self.viewer.reset_target();
        self.cancel_detail();
        self.load_preview = true;
    }

    /// The server may have advanced its row generation while the next snapshot is in flight.
    /// Apply a click to the current list now, then resolve its identity against that snapshot.
    pub fn wait_for_refresh(&mut self, query: &GitQuery) -> bool {
        if matches!(self.pending, Some((_, GitQuery::Refresh))) {
            self.choose(query);
            return true;
        }
        false
    }

    fn cancel_detail(&mut self) {
        if !matches!(self.pending, Some((_, GitQuery::Refresh))) {
            self.pending = None;
        }
    }

    pub fn start(&mut self, id: u64, query: &GitQuery, now: f64) {
        self.pending = Some((id, query.clone()));
        // Allow the router's twelve-second timeout to arrive before recovering locally.
        self.pending_until = now + 15.0;
        self.error = None;
        if matches!(
            query,
            GitQuery::Refresh | GitQuery::Approve(_) | GitQuery::CheckWalk
        ) {
            self.refresh_at = now + REFRESH_SECS;
        }
        self.choose(query);
        self.load_preview = matches!(query, GitQuery::Editor(_))
            && self.preview.is_none()
            && self.preparing.is_none()
            && self.review.explorer.is_none();
    }

    /// The server cancels reads when their tab leaves. A coalesced workspace view
    /// can hide that departure from us. Bound the wait even if no reply is coming.
    pub fn remaining(&mut self, now: f64) -> Option<std::time::Duration> {
        self.pending.as_ref()?;
        if now < self.pending_until {
            return Some(std::time::Duration::from_secs_f64(self.pending_until - now));
        }
        self.pending = None;
        self.queued = None;
        self.clear_patch();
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
        if self.page == GitPageView::Changes && (self.review.status_due || self.review.moved) {
            return Some(GitQuery::Refresh);
        }
        if std::mem::take(&mut self.load_preview)
            && let Some(q) = self.selected()
        {
            return Some(q);
        }
        if self.board.is_none() {
            return Some(GitQuery::Refresh);
        }
        if !regained && now < self.refresh_at {
            return None;
        }
        if self.page == GitPageView::History
            && (self.review.active()
                || self
                    .board
                    .as_ref()
                    .is_some_and(|b| !b.data.commits.is_empty()))
        {
            return (!self.review.moved).then_some(GitQuery::CheckWalk);
        }
        Some(GitQuery::Refresh)
    }

    pub fn receive(&mut self, id: u64, query: &GitQuery, answer: GitAnswer) {
        match answer {
            GitAnswer::Snapshot(data) => {
                if let Some(path) = self.folder.as_deref() {
                    self.recent.remember(path, ());
                }
                self.authorized = true;
                self.remap_queued(id, &data);
                self.generation = id;
                if self.page == GitPageView::Auto || data.bare {
                    self.page = if data.files.is_empty() {
                        GitPageView::History
                    } else {
                        GitPageView::Changes
                    };
                }
                let refresh = self.review.active();
                self.review.reset();
                self.history.received();
                if refresh
                    || self.review.here.commit.as_ref().is_some_and(|id| {
                        !data.commits.iter().any(|c| c.oid == *id)
                            && !data.references.iter().any(|r| r.oid.as_ref() == Some(id))
                    })
                {
                    self.review.here.commit = None;
                    self.clear_patch();
                }
                self.board = Some(Board::new(data));
                if let Some(q) = self.selected() {
                    self.choose(&q);
                    self.load_preview =
                        self.preview.is_none() || matches!(q, GitQuery::File { .. });
                } else {
                    self.clear_patch();
                    self.load_preview = false;
                }
            }
            GitAnswer::Preview { text, truncated } => {
                self.preparing = Some(super::prepare::Work::Waiting(text.into_string(), truncated));
            }
            GitAnswer::Expanded { text, truncated } => {
                self.preparing = Some(super::prepare::Work::Waiting(text.into_string(), truncated));
            }
            GitAnswer::History(page) => {
                self.review.moved |= page.moved;
                if self.review.here.commit.is_none() {
                    self.review.here.commit = page.commits.first().map(|c| c.oid.clone());
                }
                self.review.here.page = Some(Box::new(page.request.clone()));
                self.review.page = Some(page);
                self.reveal = true;
                self.history.received();
                self.load_preview = true;
            }
            GitAnswer::Explore(page) => self.review.explorer = Some(page),
            GitAnswer::Moved(moved) => {
                self.review.status_due = true;
                self.review.moved |= moved;
            }
            GitAnswer::Editor(path) => {
                if matches!(query, GitQuery::Editor(_)) {
                    self.review.editor = Some((path.into_string(), self.review.edit_line.take()));
                }
            }
            GitAnswer::Error { message, reconnect } => {
                self.queued = None;
                if !reconnect && matches!(query, GitQuery::Editor(_)) {
                    self.notice = Some(message.into_string());
                    return;
                }
                self.clear_patch();
                self.error = Some(message.into_string());
                if reconnect || matches!(query, GitQuery::Approve(_)) {
                    if let Some(path) = self.folder.as_deref() {
                        self.recent.forget(path);
                    }
                    self.authorized = false;
                    self.leave();
                }
            }
        }
    }
}
