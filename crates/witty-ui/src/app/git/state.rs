//! Preserve a file comparison or commit by identity across refreshes. The `selection` module
//! resolves selections and the `navigation` module moves between pages and details.
//! The `reply` module reconciles the latest reply with that selection.

mod navigation;
mod reply;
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

/// UI preferences outlive the snapshot. The server tells us when to discard a hidden board.
#[allow(clippy::struct_excessive_bools)] // Independent focus, visibility, selection and approval state.
pub(super) struct View {
    pub folder: Option<WirePath>,
    pub path: String,
    pub authorized: bool,
    pub checked: bool,
    pub repositories: Vec<WirePath>,
    pub board: Option<Board>,
    pub preview: Option<diff::Patch>,
    pub patch_id: Option<u64>,
    pub preparing: Option<super::prepare::Work>,
    pub preparing_id: Option<u64>,
    pub error: Option<String>,
    pub pending: Option<(u64, GitQuery)>,
    pending_until: f64,
    pub generation: u64,
    pub refresh_at: f64,
    // Watch notifications can shorten the poll deadline, never this limit.
    earliest_refresh: f64,
    pub compact_patch: bool,
    pub reveal: bool,
    pub history: graph::History,
    pub trees: super::panel::Paths,
    pub viewer: diff::Viewer,
    pub sidebar: super::panel::Sidebar,
    pub terminals: super::panel::TerminalsState,
    pub hosting: super::hosting::HostingState,
    pub review: super::review::Review,
    pub queued: Option<super::review::Intent>,
    pub notice: Option<String>,
    recent: witty_core::git::WorktreePins<()>,
    pub linked: Vec<WirePath>,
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
            linked: Vec::new(),
            authorized: false,
            checked: false,
            repositories: Vec::new(),
            board: None,
            preview: None,
            patch_id: None,
            preparing: None,
            preparing_id: None,
            error: None,
            pending: None,
            pending_until: 0.0,
            generation: 0,
            refresh_at: 0.0,
            earliest_refresh: 0.0,
            compact_patch: false,
            reveal: false,
            history: graph::History::default(),
            trees: super::panel::Paths::default(),
            viewer: diff::Viewer::default(),
            sidebar: super::panel::Sidebar::default(),
            terminals: super::panel::TerminalsState::default(),
            hosting: super::hosting::HostingState::default(),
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
            next.linked = std::mem::take(&mut self.linked);
            next.recent = std::mem::take(&mut self.recent);
            next.authorized = folder
                .as_deref()
                .is_some_and(|f| next.recent.get(f).is_some());
            self.sidebar.dismiss();
            self.terminals.compact_detail = false;
            next.sidebar = std::mem::take(&mut self.sidebar);
            *self = next;
        }
        true
    }

    pub fn clear_patch(&mut self) {
        self.preview = None;
        self.patch_id = None;
        self.preparing = None;
        self.preparing_id = None;
    }

    /// Keep a settled snapshot until the server releases its rows. Cancel transient
    /// interactions immediately and retry interrupted details only when visible again.
    pub fn hide(&mut self) {
        if self.board.is_none()
            || self.error.is_some()
            || matches!(self.queued, Some(super::review::Intent::Refresh))
        {
            self.leave();
            return;
        }
        if let Some((_, query)) = self.pending.take() {
            match query {
                GitQuery::Approve(_) | GitQuery::Recall | GitQuery::Refresh | GitQuery::Forget => {
                    // A replacement snapshot may already be on its way.
                    self.leave();
                    return;
                }
                GitQuery::CheckWalk => self.refresh_at = self.earliest_refresh,
                GitQuery::Editor(_) => {}
                // The queued folder will be retried without replacing its parent.
                _ if self.review.paths.branches.requested(&query).is_some() => {}
                _ => self.load_preview = true,
            }
        }
        if self.preparing.take().is_some() {
            self.preparing_id = None;
            self.load_preview = true;
        }
        self.sidebar.dismiss();
        self.terminals.compact_detail = false;
        self.queued = None;
        self.notice = None;
        self.review.editor = None;
        self.review.edit_line = None;
        self.review.folder = None;
        self.focused = false;
    }

    pub fn leave(&mut self) {
        self.viewer.reset_target();
        self.history.received();
        self.sidebar.dismiss();
        self.terminals.compact_detail = false;
        self.queued = None;
        self.notice = None;
        self.review.reset();
        self.board = None;
        self.clear_patch();
        self.pending = None;
        self.refresh_at = 0.0;
        self.earliest_refresh = 0.0;
        self.load_preview = false;
        self.focused = false;
    }

    pub fn previous(&self) -> Option<WirePath> {
        let path = self.recent.latest()?;
        (path != self.folder.as_deref()?)
            .then(|| WirePath::new(path))
            .flatten()
    }

    /// The picker and More menu preserve the kind of tab they came from.
    pub fn open_target(&self, target: super::GitOpen) -> super::GitOpen {
        use super::GitOpen;
        match (self.page, target) {
            (GitPageView::Browser, GitOpen::Folder(path)) => GitOpen::BrowserFolder(path),
            (GitPageView::Browser, GitOpen::Terminal(t)) => GitOpen::Browser(Some(t)),
            (GitPageView::Browser, GitOpen::Picker) => GitOpen::Browser(None),
            (_, target) => target,
        }
    }

    pub fn page(&self) -> GitPageView {
        self.page
    }

    pub fn switch(&mut self, page: GitPageView) {
        self.sidebar.terminals = false;
        self.sidebar.hosting = false;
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
            GitQuery::Refresh
                | GitQuery::Approve(_)
                | GitQuery::Recall
                | GitQuery::Forget
                | GitQuery::CheckWalk
        ) {
            self.refresh_at = now + REFRESH_SECS;
            self.earliest_refresh = now + 1.0;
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
        self.refresh_at = now + REFRESH_SECS;
        self.error = Some(if self.board.is_some() {
            "Git read interrupted. Refresh to try again.".into()
        } else {
            self.authorized = false;
            self.leave();
            "Git read interrupted. Check the folder and try again.".into()
        });
        None
    }

    pub fn changed(&mut self, now: f64) {
        self.refresh_at = self.refresh_at.min((now + 0.25).max(self.earliest_refresh));
    }

    pub fn refresh_deadline(&self) -> f64 {
        if self.review.moved && self.error.is_none() {
            self.earliest_refresh
        } else {
            self.refresh_at
        }
    }

    pub fn next_read(&mut self, now: f64, focused: bool) -> Option<GitQuery> {
        let regained = focused && !self.focused;
        self.focused = focused;
        if !self.authorized
            && focused
            && self.pending.is_none()
            && self.error.is_none()
            && (!self.checked || regained)
        {
            return Some(GitQuery::Recall);
        }
        if !self.authorized || !focused || self.pending.is_some() {
            return None;
        }
        if self.error.is_some() {
            return (self.board.is_some() && now >= self.refresh_at).then_some(GitQuery::Refresh);
        }
        if self.review.moved {
            return (now >= self.refresh_deadline()).then_some(GitQuery::Refresh);
        }
        if self.page == GitPageView::Changes && self.review.status_due {
            return Some(GitQuery::Refresh);
        }
        if std::mem::take(&mut self.load_preview)
            && let Some(q) = self.selected()
            // A restored tree already has the handles used by its previews. A fresh
            // directory read would replace them, even for the same revision.
            && !self.review.has_tree_for(&q)
        {
            return Some(q);
        }
        if self.page != GitPageView::Changes
            && let Some(witty_protocol::review::explore::Page::Tree(root)) = self
                .review
                .listing
                .as_deref()
                .or(self.review.explorer.as_deref())
            && let Some(query) = self.review.paths.branches.next(root)
        {
            return Some(query);
        }
        if self.board.is_none() {
            return Some(GitQuery::Refresh);
        }
        // Refocusing a fresh snapshot does not move its regular or watcher deadline.
        if now < self.refresh_at {
            return None;
        }
        if matches!(self.page, GitPageView::History | GitPageView::Browser)
            && (self.review.active()
                || self
                    .board
                    .as_ref()
                    .is_some_and(|b| !b.data.commits.is_empty()))
        {
            return Some(GitQuery::CheckWalk);
        }
        Some(GitQuery::Refresh)
    }
}
