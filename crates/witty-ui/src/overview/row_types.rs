//! The Overview's row and option types: the rows of the list, how it is
//! grouped and filtered, the folds, and the place a workspace is.

use std::collections::HashSet;

use witty_core::OverviewGrouping;
use witty_protocol::{
    AttentionView, SessionId, StatusView, TabId, TerminalId, WindowId, WorkspaceId,
};

/// Which terminals the list shows: all of them, or those in one status
/// (the workspace view's Show: Needs you, Failed, Done, Working, Gone quiet,
/// New output).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum StateFilter {
    /// Every terminal, and Recently closed.
    #[default]
    All,
    /// Only terminals in this status.
    Only(StatusView),
}

impl StateFilter {
    /// Whether a terminal in `status` matches.
    #[must_use]
    pub fn shows(self, status: StatusView) -> bool {
        match self {
            Self::All => true,
            Self::Only(s) => s == status,
        }
    }
}

/// How the list groups its terminals.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum GroupBy {
    /// Under a heading per status, quiet terminals folded under Quiet.
    #[default]
    Status,
    /// Under a section per workspace.
    Workspace,
}

impl From<OverviewGrouping> for GroupBy {
    fn from(g: OverviewGrouping) -> Self {
        match g {
            OverviewGrouping::Status => Self::Status,
            OverviewGrouping::Workspace => Self::Workspace,
        }
    }
}

impl From<GroupBy> for OverviewGrouping {
    fn from(g: GroupBy) -> Self {
        match g {
            GroupBy::Status => Self::Status,
            GroupBy::Workspace => Self::Workspace,
        }
    }
}

/// How the list is grouped, filtered and searched.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ListOptions {
    /// How the terminals are grouped.
    pub group: GroupBy,
    /// Which statuses the workspace grouping shows (the status grouping
    /// ignores it).
    pub filter: StateFilter,
    /// The search text; blank matches everything.
    pub query: String,
    /// The search box dropped text at its cap, so the list says the search was cut. It is an option like the others:
    /// when it changes, the pin of a selected row goes, though the query may be the same.
    pub query_cut: bool,
}

/// The selected terminal, pinned to its row while its status changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Keep {
    /// The terminal.
    pub term: TerminalId,
    /// The status it was listed under when selected.
    pub status: StatusView,
}

/// The status headings, in order; idle terminals go under Quiet.
pub const STATUS_ORDER: [StatusView; 6] = [
    StatusView::NeedsYou,
    StatusView::Failed,
    StatusView::Done,
    StatusView::Working,
    StatusView::GoneQuiet,
    StatusView::NewOutput,
];

/// Where a workspace is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// Shown in this window.
    Window(WindowId),
    /// Shown in no window.
    Detached,
}

/// One line of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    /// Something the user should know before the list: crash protection is
    /// off, the search text was cut, the server cut the list, or a desktop
    /// service is missing.
    Notice {
        /// The line to show.
        text: String,
        /// A second line under it; the row is then two lines high.
        detail: Option<String>,
    },
    /// A workspace section.
    Workspace {
        /// Its id.
        id: WorkspaceId,
        /// Its name.
        name: String,
        /// What its header shows of its terminals' repos and branch
        /// (`repo · branch`, `· branch`, the repo, or the repos); empty
        /// without git context. A repo is its name, or the end of its
        /// folder when another in the Overview has that name.
        repo_line: String,
        /// Its window, or detached.
        place: Place,
        /// Shown in the window this list is drawn in.
        here: bool,
        /// Its terminals are hidden.
        collapsed: bool,
    },
    /// A sub-group of a workspace's terminals: one worktree, or one ssh host or
    /// database, when the workspace's terminals are in more than one.
    Group {
        /// The worktree's folder name (the repository's name for a bare one),
        /// or the end of its path when another in the workspace has that
        /// name; a host's or database's own heading.
        label: String,
        /// Representative terminal for Open Git in this window; none for a host
        /// or database.
        git: Option<(WorkspaceId, TerminalId)>,
    },
    /// A status heading of the status grouping (not selectable).
    StatusHeader {
        /// The status.
        status: StatusView,
        /// The terminals listed under it.
        count: usize,
    },
    /// The Quiet heading of the status grouping: the idle terminals.
    QuietHeader {
        /// How many idle terminals there are.
        count: usize,
        /// They are hidden.
        collapsed: bool,
    },
    /// A terminal.
    Terminal {
        /// Its id.
        id: TerminalId,
        /// Its workspace.
        ws: WorkspaceId,
        /// Its tab; `None` for the workspace's scratch terminal.
        tab: Option<TabId>,
        /// Its title (`scratch` for the scratch terminal).
        title: String,
        /// Its workspace's name.
        ws_name: String,
        /// Its working directory; none on another host or a database, as its
        /// branch.
        folder: Option<String>,
        /// The status it is listed under: Needs you while its agent asks the user.
        status: StatusView,
        /// What its agent asks the user about its messages, if it does.
        asks: Option<String>,
        /// The terminal's progress, independent of its attention marker.
        progress: Option<witty_protocol::ProgressView>,
        /// Its branch label, if it has git context.
        branch: Option<String>,
        /// Its attention setting.
        attention: AttentionView,
        /// In the window this list is drawn in.
        here: bool,
        /// Listed under a [`Row::Group`] (drawn one level deeper).
        grouped: bool,
    },
    /// The Recently closed header.
    ClosedHeader {
        /// How many sessions it holds.
        count: usize,
        /// Its sessions are hidden.
        collapsed: bool,
    },
    /// A recently closed session.
    Closed {
        /// Its id.
        session: SessionId,
        /// Its title at close time.
        title: String,
        /// Its folder at close time.
        cwd: Option<String>,
        /// A command was running when it closed.
        has_command: bool,
    },
}

/// What the user folded: workspace sections, Recently closed and Quiet
/// (folded until opened).
#[derive(Clone, Debug)]
pub struct Collapsed {
    workspaces: HashSet<WorkspaceId>,
    closed: bool,
    quiet: bool,
}

impl Default for Collapsed {
    fn default() -> Self {
        let layout = witty_core::OverviewLayout::default();
        Self::with_folds(layout.quiet_folded, layout.closed_folded)
    }
}

impl Collapsed {
    /// Nothing folded but Quiet if `quiet` and Recently closed if `closed`.
    #[must_use]
    pub fn with_folds(quiet: bool, closed: bool) -> Self {
        Self {
            workspaces: HashSet::new(),
            closed,
            quiet,
        }
    }

    /// Folds workspace `id` if open, opens it if folded.
    pub fn toggle_workspace(&mut self, id: WorkspaceId) {
        if !self.workspaces.remove(&id) {
            self.workspaces.insert(id);
        }
    }

    /// Folds Recently closed if open, opens it if folded.
    pub fn toggle_closed(&mut self) {
        self.closed = !self.closed;
    }

    /// Folds Quiet if open, opens it if folded.
    pub fn toggle_quiet(&mut self) {
        self.quiet = !self.quiet;
    }

    /// Whether Quiet is folded.
    #[must_use]
    pub fn quiet(&self) -> bool {
        self.quiet
    }

    /// Whether workspace `id` is folded.
    #[must_use]
    pub fn workspace(&self, id: WorkspaceId) -> bool {
        self.workspaces.contains(&id)
    }

    /// Whether Recently closed is folded.
    #[must_use]
    pub fn closed(&self) -> bool {
        self.closed
    }
}
