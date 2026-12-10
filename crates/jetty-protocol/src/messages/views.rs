//! Read-only view types the server sends: workspaces, tabs, terminals, status, consent, Overview, links.

use crate::{LayoutView, PosRange, SessionId, TabId, TerminalId, WindowId, WorkspaceId};
use serde::{Deserialize, Serialize};

/// A tab, as shown to clients.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[non_exhaustive]
pub struct TabView {
    /// Tab id.
    pub id: TabId,
    /// Display title.
    pub title: String,
    /// Terminal layout.
    pub layout: LayoutView,
    /// Focused terminal.
    pub focused: TerminalId,
    /// The tab's status: the loudest of its terminals'.
    pub status: StatusView,
}

/// A workspace, as shown to clients. Sent in full on every change.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[non_exhaustive]
pub struct WorkspaceView {
    /// Workspace id.
    pub id: WorkspaceId,
    /// Workspace name.
    pub name: String,
    /// Tabs in order.
    pub tabs: Vec<TabView>,
    /// Index of the active tab.
    pub active_tab: u32,
    /// The workspace's scratch terminal, once started.
    pub scratch: Option<ScratchView>,
    /// Every terminal in the workspace (the scratch terminal last), with
    /// its git context, status and agent.
    pub terminals: Vec<TerminalView>,
    /// The id of the repository this workspace belongs to, if any (at most 4096 bytes): assigned when the server
    /// created it as that repo's workspace, or adopted from its only terminal. Its terminals may be in other repos.
    pub repo: Option<String>,
}

/// A terminal's branch, as shown to clients.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum BranchView {
    /// Not known (unborn, or not read yet).
    #[default]
    Unknown,
    /// On this branch (at most 256 chars; the server cuts a longer name).
    Named(String),
    /// Detached at this short commit id (at most 256 chars; the server cuts a longer one).
    Detached(String),
}

/// The git context of a terminal's folder.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct ContextView {
    /// The repository id: its common git directory (at most 4096 bytes).
    pub repo: String,
    /// The repository's display name (at most 256 chars; the server cuts a longer name).
    pub repo_name: String,
    /// The root of the worktree the folder is in, main or linked (at most 4096 bytes); `None` only for a bare
    /// repository or a folder inside the git directory.
    pub worktree: Option<String>,
    /// The checked-out branch.
    pub branch: BranchView,
}

/// A terminal, as shown to clients.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct TerminalView {
    /// Terminal id.
    pub id: TerminalId,
    /// Its git context; `None` outside a repository, before its first lookup answers, or when its repo id or
    /// worktree path is longer than the wire carries.
    pub context: Option<ContextView>,
    /// Its status.
    pub status: StatusView,
    /// A short message with the status (at most 2048 bytes), if any.
    pub status_msg: Option<String>,
    /// The agent in it, if one was detected or launched.
    pub agent: Option<AgentView>,
    /// The name of the profile it was launched from (at most 256 chars), if any: a split duplicates it when it runs a
    /// shell.
    pub profile: Option<String>,
    /// The command it holds behind the re-run prompt (at most [`MAX_COMMAND`](crate::MAX_COMMAND) bytes): a restored
    /// terminal's, until [`ClientMsg::AnswerHeld`](crate::ClientMsg::AnswerHeld) runs or drops it (ADR-0034).
    pub held_command: Option<String>,
}

/// One workspace in the list of every workspace.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct WorkspaceSummary {
    /// Workspace id.
    pub id: WorkspaceId,
    /// Workspace name (at most 256 chars).
    pub name: String,
    /// Whether a window shows it.
    pub shown: bool,
    /// The id of the repository this workspace belongs to, if any (at most 4096 bytes); as
    /// [`WorkspaceView::repo`].
    pub repo: Option<String>,
    /// How many tabs it has.
    pub tabs: u32,
}

/// How a window shows its workspaces (mirrors the client setting).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum WindowModeView {
    /// One workspace per window.
    #[default]
    Window,
    /// A switcher moves the window between workspaces.
    Switcher,
    /// As [`Switcher`](Self::Switcher), and nothing opens a second window: a detached workspace delivered to this
    /// window is shown in it, "Move Tab to New Window" leaves the tab in a new detached workspace, and while any window
    /// says this, the tray's opens go to the window used most recently.
    Single,
}

impl WindowModeView {
    /// Whether the window switches between workspaces in place:
    /// [`Switcher`](Self::Switcher) and [`Single`](Self::Single).
    #[must_use]
    pub fn switches(self) -> bool {
        match self {
            Self::Window => false,
            Self::Switcher | Self::Single => true,
        }
    }
}

/// A window's workspace preferences.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct ClientPrefs {
    /// How the window shows workspaces.
    pub window_mode: WindowModeView,
    /// Auto workspace per repo. When on, for this window: new tabs and reopened sessions are placed in their
    /// folder's repo workspace (created when missing); its workspace adopts the repo its only terminal starts in or
    /// enters, when that repo has no workspace; and a terminal that can move out and enters another repo gets a
    /// [`ServerMsg::RepoOffer`](crate::ServerMsg::RepoOffer).
    pub auto_workspace_per_repo: bool,
}

/// Where a moved tab or terminal goes.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WorkspaceTarget {
    /// This workspace.
    Existing(WorkspaceId),
    /// A new workspace.
    New,
    /// The workspace for the moved terminal's repo.
    Repo,
}

/// A terminal's or tab's status, from quiet to loud (the server picks a
/// tab's as its loudest terminal's).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum StatusView {
    /// Nothing to report.
    #[default]
    Idle,
    /// Output the user has not seen.
    NewOutput,
    /// A command or agent is working.
    Working,
    /// Working, then silent for a while.
    GoneQuiet,
    /// Finished successfully.
    Done,
    /// Finished with an error.
    Failed,
    /// Waiting for the user.
    NeedsYou,
}

/// The agent running in a terminal.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct AgentView {
    /// Adapter id (at most 64 bytes).
    pub adapter: String,
    /// Display name of the agent.
    pub name: String,
    /// The agent's own title for its work, if it reports one.
    pub title: Option<String>,
    /// The agent's session id, if known.
    pub session_id: Option<String>,
}

/// How an activity entry ended.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum EntryStateView {
    /// Still running.
    #[default]
    Running,
    /// Exited with status 0.
    Passed,
    /// Exited with an error.
    Failed {
        /// The exit status, if known.
        exit: Option<i32>,
    },
    /// Interrupted before it finished.
    Interrupted,
}

/// One command in a terminal's activity log.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct ActivityEntryView {
    /// Entry id, unique within its terminal.
    pub id: u64,
    /// The command line (at most 16 KiB).
    pub command: String,
    /// How it is going or ended.
    pub state: EntryStateView,
    /// When it started, in milliseconds since the Unix epoch, if known.
    pub started_unix_ms: Option<u64>,
    /// How long it ran, in milliseconds, once it ended.
    pub duration_ms: Option<u64>,
    /// Bytes of output kept for it.
    pub output_bytes: u32,
    /// Whether its output was cut short.
    pub output_truncated: bool,
}

/// A request to add a Jetty hook to an agent's global settings.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct ConsentView {
    /// Adapter id (at most 64 bytes).
    pub adapter: String,
    /// Display name of the agent.
    pub agent_name: String,
    /// The exact settings file the addition goes to.
    pub path: String,
    /// The exact text that would be added.
    pub addition: String,
}

/// The user's answer to a [`ConsentView`].
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum ConsentChoice {
    /// Write the addition.
    #[default]
    Add,
    /// Ask again later.
    NotNow,
    /// Never ask for this adapter again.
    Never,
}

/// Which escape sequence carried a notification.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum NotifySourceView {
    /// `OSC 9`.
    #[default]
    Osc9,
    /// `OSC 99` (kitty).
    Osc99,
    /// `OSC 777;notify` (urxvt).
    Osc777,
}

/// A notification's urgency, when the program gave one.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum UrgencyView {
    /// Low.
    Low,
    /// Normal.
    #[default]
    Normal,
    /// Critical.
    Critical,
}

/// When a notification should show, when the program gave one.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum OccasionView {
    /// Always.
    #[default]
    Always,
    /// While the window is not focused.
    Unfocused,
    /// While the terminal is not visible.
    Invisible,
}

/// A desktop notification a terminal asked for. One per event, never merged.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct NotificationView {
    /// The terminal that asked.
    pub term: TerminalId,
    /// The sequence that carried it.
    pub source: NotifySourceView,
    /// Title (at most 256 chars), if any.
    pub title: Option<String>,
    /// Body (at most 2048 chars).
    pub body: String,
    /// Urgency, if given.
    pub urgency: Option<UrgencyView>,
    /// Occasion, if given.
    pub occasion: Option<OccasionView>,
}

/// A workspace's scratch terminal.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct ScratchView {
    /// The scratch terminal.
    pub term: TerminalId,
    /// Whether it is shown.
    pub shown: bool,
}

/// How much a terminal may interrupt the user.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum AttentionView {
    /// Notifies by the configured rules.
    #[default]
    Normal,
    /// Never notifies.
    Muted,
    /// Notifies on every change of status.
    Watched,
}

/// Which desktop services the tray helper found.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct DesktopServicesView {
    /// Whether a tray helper has reported yet.
    pub checked: bool,
    /// Whether a tray host (status notifier) is present.
    pub tray_host: bool,
    /// Whether a notification service is present.
    pub notification_service: bool,
}

/// One terminal in the Overview.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct OverviewTerminal {
    /// The terminal as every window sees it: id, context, status, status message and agent.
    pub view: TerminalView,
    /// Its title (at most 256 chars).
    pub title: String,
    /// Its working directory (at most 4096 bytes).
    pub cwd: Option<String>,
    /// Its attention setting.
    pub attention: AttentionView,
    /// Shown in a focused window's active tab, or previewed in a focused window's open Overview.
    pub looking: bool,
    /// The foreground process is not the shell.
    pub busy: bool,
}

/// One tab in the Overview.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct OverviewTab {
    /// Tab id.
    pub id: TabId,
    /// Display title (at most 256 chars).
    pub title: String,
    /// The loudest status of its terminals.
    pub status: StatusView,
    /// Its terminals.
    pub terminals: Vec<OverviewTerminal>,
}

/// One workspace in the Overview.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct OverviewWorkspace {
    /// Workspace id.
    pub id: WorkspaceId,
    /// Workspace name (at most 256 chars).
    pub name: String,
    /// The window showing it, or `None` when detached.
    pub window: Option<WindowId>,
    /// When it was detached, in seconds since the Unix epoch.
    pub detached_at_unix: Option<u64>,
    /// Index of its active tab.
    pub active_tab: u32,
    /// Its tabs.
    pub tabs: Vec<OverviewTab>,
    /// Its scratch terminal, if it has one.
    pub scratch_terminal: Option<OverviewTerminal>,
}

/// Every workspace with its tabs and terminals, for the Overview and the tray.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct OverviewView {
    /// All workspaces, shown and detached.
    pub workspaces: Vec<OverviewWorkspace>,
    /// What the tray helper found on the desktop.
    pub desktop: DesktopServicesView,
}

/// A recently closed session.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct SessionView {
    /// Session id.
    pub id: SessionId,
    /// Title at close time.
    pub title: String,
    /// Working directory at close time.
    pub cwd: Option<String>,
    /// The command that was running when Jetty closed the terminal, if its
    /// shell reported it through Jetty's integration (nonce-carrying marks).
    /// None for an idle shell, or a shell that exited on its own.
    pub last_command: Option<String>,
    /// Name of the profile the terminal was launched from (at most 256
    /// chars), if any.
    pub profile: Option<String>,
}

/// A link under a position: the text it covers and what it names.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct LinkView {
    /// The text the link covers, in text order, both ends of each included (at most `MAX_LINK_RANGES`). An OSC 8
    /// link with an `id` may cover several runs; a detected link covers one, which may wrap across rows.
    pub ranges: Vec<PosRange>,
    /// What the link names.
    pub target: LinkTargetView,
}

impl LinkView {
    /// A link covering `ranges` that names `target`.
    #[must_use]
    pub fn new(ranges: Vec<PosRange>, target: LinkTargetView) -> Self {
        Self { ranges, target }
    }
}

/// What a link names, resolved by the server. Only `Url` and `File` open; the refused kinds are shown but never
/// opened. Every string is at most `MAX_LINK_BYTES` bytes.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LinkTargetView {
    /// An `http` or `https` URL.
    Url(String),
    /// A local file.
    File {
        /// Absolute and normalised.
        path: String,
        /// The 1-based line.
        line: Option<u32>,
        /// The 1-based column.
        col: Option<u32>,
    },
    /// A URI whose scheme is not `http`, `https` or `file`; the scheme.
    RefusedScheme(String),
    /// A `file://` URL naming another machine; the host.
    RefusedHost(String),
}
