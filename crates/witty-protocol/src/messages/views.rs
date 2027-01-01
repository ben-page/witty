//! Read-only view types the server sends: workspaces, tabs, terminals, status, consent, Overview, links.

use crate::{
    MAX_AGENT_ID, MAX_AGENT_SESSION_ID, MAX_COMMAND, MAX_CONSENT_SUMMARY, MAX_CONSENT_TEXT,
    MAX_LINK_BYTES, MAX_LINK_RANGES, MAX_NOTIFY_BODY, MAX_NOTIFY_TITLE, MAX_OVERVIEW_TERMINALS,
    MAX_STATUS_MSG, MAX_WORKSPACE_TABS, MAX_WORKSPACE_TERMINALS, MAX_WORKSPACES, MessagesView,
    PosRange, SessionId, TabId, TerminalId, WindowId, WireChars, WireName, WirePath, WireText,
    WireVec, WorkspaceId,
};
use serde::{Deserialize, Serialize};

/// A tab, as shown to clients.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct TabView {
    /// Tab id.
    pub id: TabId,
    /// Display title (at most 256 chars; the server cuts a longer one).
    pub title: WireName,
    /// A terminal layout with focus or a Git view.
    pub content: super::TabContentView,
    /// The tab's status: Needs you while one of its terminals needs the user ([`needs_user`]), else the loudest of
    /// theirs.
    pub status: StatusView,
    /// A user-supplied title takes precedence over a compact label in the tab bar.
    pub custom_title: bool,
    /// Layered members of the split tree, in stack and float order.
    pub layers: WireVec<(TerminalId, crate::PaneLayer), MAX_WORKSPACE_TERMINALS>,
}

/// A workspace, as shown to clients. Sent in full on every change.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct WorkspaceView {
    /// Workspace id.
    pub id: WorkspaceId,
    /// Workspace name (at most 256 chars).
    pub name: WireName,
    /// Tabs in order (at most [`MAX_WORKSPACE_TABS`]).
    pub tabs: WireVec<TabView, MAX_WORKSPACE_TABS>,
    /// Index of the active tab.
    pub active_tab: u32,
    /// The workspace's scratch terminal, once started.
    pub scratch: Option<ScratchView>,
    /// Every terminal in the workspace (the scratch terminal last), with
    /// its git context, status and agent (at most [`MAX_WORKSPACE_TERMINALS`], the most a workspace holds: core
    /// invariant 7).
    pub terminals: WireVec<TerminalView, MAX_WORKSPACE_TERMINALS>,
    /// The id of the repository this workspace belongs to, if any (at most 4096 bytes): assigned when the server
    /// created it as that repo's workspace, or adopted from its only terminal. Its terminals may be in other repos.
    pub repo: Option<WirePath>,
    /// Terminals in this view missing from at least one view it replaced in the queue. Forget their last sent
    /// sizes, as if the missing view had arrived. A terminal with no remembered size needs no special handling.
    pub resize_after_return: WireVec<TerminalId, MAX_WORKSPACE_TERMINALS>,
}

/// A terminal's branch, as shown to clients.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub enum BranchView {
    /// Not known (unborn, or not read yet).
    #[default]
    Unknown,
    /// On this branch (at most 256 chars; the server cuts a longer name).
    Named(WireName),
    /// Detached at this short commit id (at most 256 chars; the server cuts a longer one).
    Detached(WireName),
}

/// The git context of a terminal's folder.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct ContextView {
    /// The repository id: its common git directory (at most 4096 bytes).
    pub repo: WirePath,
    /// The repository's display name (at most 256 chars; the server cuts a longer name).
    pub repo_name: WireName,
    /// The root of the worktree the folder is in, main or linked (at most 4096 bytes); `None` only for a bare
    /// repository or a folder inside the git directory.
    pub worktree: Option<WirePath>,
    /// The checked-out branch.
    pub branch: BranchView,
}

/// Where a terminal's front program works, when that is not this machine: an ssh host or a database.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct PlaceView {
    /// Its short name, which the terminal's title starts with (at most 256 chars; the server cuts a longer one).
    pub label: WireName,
    /// The name over a group of terminals there (at most 256 chars; the server cuts a longer one).
    pub heading: WireName,
}

/// Terminal progress. A missing percentage means indeterminate.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgressView {
    /// A running task.
    Running(Option<u8>),
    /// A paused task.
    Paused(Option<u8>),
    /// A task reporting an error.
    Error(Option<u8>),
}

/// A terminal, as shown to clients.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct TerminalView {
    /// Terminal id.
    pub id: TerminalId,
    /// Its title (at most 256 chars; the server cuts a longer one).
    pub title: WireName,
    /// Its git context; `None` outside a repository, before its first lookup answers, or when its repo id or
    /// worktree path is longer than the wire carries.
    pub context: Option<ContextView>,
    /// Its status.
    pub status: StatusView,
    /// A short message with the status (at most 2048 bytes), if any.
    pub status_msg: Option<WireText<MAX_STATUS_MSG>>,
    /// The agent in it, if one was detected or launched.
    pub agent: Option<AgentView>,
    /// The name of the profile it was launched from (at most 256 chars, no NUL), if any: a split duplicates it when it
    /// runs a shell. A name the wire cannot carry is left out, never cut: a cut name names another profile.
    pub profile: Option<WireName>,
    /// The command it holds behind the re-run prompt (at most [`MAX_COMMAND`](crate::MAX_COMMAND) bytes): a restored
    /// terminal's, until [`ClientMsg::AnswerHeld`](crate::ClientMsg::AnswerHeld) runs or drops it (ADR-0034).
    pub held_command: Option<WireText<MAX_COMMAND>>,
    /// Last local working folder known for a workspace pane.
    pub cwd: Option<WirePath>,
    /// Most relevant active progress report, independent of attention.
    pub progress: Option<ProgressView>,
    /// Where its front program works, when that is not this machine. Its context and folder are then still the local
    /// ones ([`local_context`](Self::local_context), [`local_cwd`](Self::local_cwd)).
    pub place: Option<PlaceView>,
}

/// One workspace in the list of every workspace.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct WorkspaceSummary {
    /// Workspace id.
    pub id: WorkspaceId,
    /// Workspace name (at most 256 chars).
    pub name: WireName,
    /// Whether a window shows it.
    pub shown: bool,
    /// The id of the repository this workspace belongs to, if any (at most 4096 bytes); as
    /// [`WorkspaceView::repo`].
    pub repo: Option<WirePath>,
    /// How many tabs it has.
    pub tabs: u32,
    /// The window holding it, including while another workspace is active there.
    pub owner: Option<WindowId>,
    /// Whether a move might lose private Git state in another window.
    /// The sender only reports the presence of a Git tab.
    pub has_git: bool,
    /// Folder explicitly chosen at creation, independent of current terminal directories.
    pub directory: Option<WirePath>,
    /// How many of its terminals, the scratch terminal included, need the user and are not muted.
    pub needs_you: u32,
}

/// How a window shows its workspaces (mirrors the client setting).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WindowModeView {
    /// One workspace per window.
    #[default]
    Window,
    /// A switcher moves the window between workspaces.
    Switcher,
    /// As [`Switcher`](Self::Switcher), and nothing opens a second window: a detached workspace delivered to this
    /// window is shown in it, "Move Tab to New Window" leaves the tab in a new detached workspace, and while this is the
    /// window used most recently, the tray's opens go to it.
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
pub enum WorkspaceTarget {
    /// This workspace.
    Existing(WorkspaceId),
    /// A new workspace.
    New,
    /// The workspace for the moved terminal's repo.
    Repo,
}

/// What a close that may ask closes ([`ClientMsg::CloseUnlessRunning`](crate::ClientMsg::CloseUnlessRunning)), by id:
/// wherever each is now.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum CloseTarget {
    /// This terminal.
    Terminal(TerminalId),
    /// These tabs, all or none.
    Tabs(WireVec<TabId, MAX_WORKSPACE_TABS>),
}

/// How a tab or terminal came to be in a workspace its window does not show ([`ServerMsg::Placed`](crate::ServerMsg::Placed)).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacedView {
    /// It was moved there.
    Moved,
    /// It is a new or reopened tab, placed there by its repository.
    Opened,
}

/// A terminal's or tab's status, from quiet to loud (the server picks a
/// tab's as its loudest terminal's).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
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
pub struct AgentView {
    /// Adapter id (at most 64 bytes).
    pub adapter: WireText<MAX_AGENT_ID>,
    /// Display name of the agent (at most 256 chars).
    pub name: WireName,
    /// The agent's own title for its work, if it reports one (at most 256 chars; the server cuts a longer one).
    pub title: Option<WireName>,
    /// The agent's session id, if known (at most 128 bytes).
    pub session_id: Option<WireText<MAX_AGENT_SESSION_ID>>,
    /// Optional monochrome strokes in the format of [`witty_core::AgentIcon`].
    pub icon: Option<[[u8; 4]; 8]>,
    /// Its messages with other agents.
    pub messages: MessagesView,
}

/// How an activity entry ended.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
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
pub struct ActivityEntryView {
    /// Entry id, unique within its terminal.
    pub id: u64,
    /// The command line (at most 16 KiB).
    pub command: WireText<MAX_COMMAND>,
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

/// A request to change an agent's own configuration: to add a Witty hook, or to turn on messages between agents.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct ConsentView {
    /// Adapter id (at most 64 bytes).
    pub adapter: WireText<MAX_AGENT_ID>,
    /// Display name of the agent (at most 256 chars).
    pub agent_name: WireName,
    /// The exact settings file the addition goes to (at most 16 KiB). Empty, as the addition, when no file changes.
    pub path: WireText<MAX_CONSENT_TEXT>,
    /// The exact text that would be added (at most 16 KiB).
    pub addition: WireText<MAX_CONSENT_TEXT>,
    /// Whether that file is there already, so that a backup of it is kept.
    pub file_exists: bool,
    /// The adapter's sentence saying what is added and why (at most 1 KiB, cut by the server).
    pub summary: WireText<MAX_CONSENT_SUMMARY>,
    /// What it is about.
    pub kind: ConsentKindView,
}

impl ConsentView {
    /// Which question it is, as the answer names it.
    #[must_use]
    pub fn about(&self) -> ConsentAbout {
        match self.kind {
            ConsentKindView::Activity => ConsentAbout::Activity,
            ConsentKindView::Messages { question, .. } => ConsentAbout::Messages { question },
        }
    }
}

/// What a [`ConsentView`] asks for.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub enum ConsentKindView {
    /// The hook that reports what the agent does.
    #[default]
    Activity,
    /// Messages between agents.
    Messages {
        /// Which question it is. The answer names it, so that it allows nothing but what was shown.
        question: u64,
        /// The exact command that would run (at most 16 KiB).
        command: WireText<MAX_COMMAND>,
    },
}

/// Which question about an agent is answered or withdrawn. There is at most one for an adapter at a time.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ConsentAbout {
    /// The one about its activity hook.
    #[default]
    Activity,
    /// The one about messages of this number.
    Messages {
        /// [`ConsentKindView::Messages`]'s `question`.
        question: u64,
    },
}

/// The user's answer to a [`ConsentView`].
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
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
pub struct NotificationView {
    /// The terminal that asked.
    pub term: TerminalId,
    /// The sequence that carried it.
    pub source: NotifySourceView,
    /// Title (at most 256 chars), if any.
    pub title: Option<WireChars<MAX_NOTIFY_TITLE>>,
    /// Body (at most 2048 chars).
    pub body: WireChars<MAX_NOTIFY_BODY>,
    /// Urgency, if given.
    pub urgency: Option<UrgencyView>,
    /// Occasion, if given.
    pub occasion: Option<OccasionView>,
}

/// A workspace's scratch terminal.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct ScratchView {
    /// The scratch terminal.
    pub term: TerminalId,
    /// Whether it is shown.
    pub shown: bool,
}

/// How much a terminal may interrupt the user.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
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
pub struct OverviewTerminal {
    /// The terminal as every window sees it: id, title, context, status, status message and agent.
    pub view: TerminalView,
    /// Its attention setting.
    pub attention: AttentionView,
    /// Shown in a focused window's active tab, or previewed in a focused window's open Overview.
    pub looking: bool,
    /// Closing it would end a running program, as in [`ForegroundBusy`](crate::ServerMsg::ForegroundBusy).
    pub busy: bool,
}

/// Whether a terminal needs the user: its program waits for them, or its agent asks (`asking`) whether it may go on
/// exchanging messages with another. The one rule for it, on both sides.
#[must_use]
pub fn needs_user(status: StatusView, asking: bool) -> bool {
    status == StatusView::NeedsYou || asking
}

impl TerminalView {
    /// Its git context, unless its front program works elsewhere: the context describes this machine.
    #[must_use]
    pub fn local_context(&self) -> Option<&ContextView> {
        self.context.as_ref().filter(|_| self.place.is_none())
    }

    /// Its working folder, unless its front program works elsewhere: the folder is on this machine.
    #[must_use]
    pub fn local_cwd(&self) -> Option<&str> {
        self.cwd.as_deref().filter(|_| self.place.is_none())
    }

    /// The agent the user is asked about here: whether this terminal's agent may go on exchanging messages with it.
    #[must_use]
    pub fn asking(&self) -> Option<&WireName> {
        self.agent.as_ref()?.messages.asking.as_ref()
    }

    /// Which question [`asking`](Self::asking) is about, by its number.
    #[must_use]
    pub fn question(&self) -> Option<u64> {
        let messages = &self.agent.as_ref()?.messages;
        messages.asking.as_ref().map(|_| messages.question)
    }

    /// Whether the terminal needs the user ([`needs_user`]).
    #[must_use]
    pub fn needs_user(&self) -> bool {
        needs_user(self.status, self.asking().is_some())
    }
}

/// One tab in the Overview.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct OverviewTab {
    /// Tab id.
    pub id: TabId,
    /// Display title (at most 256 chars).
    pub title: WireName,
    /// Its status, as [`TabView::status`].
    pub status: StatusView,
    /// Its terminals.
    pub terminals: WireVec<OverviewTerminal, MAX_OVERVIEW_TERMINALS>,
}

/// One workspace in the Overview.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct OverviewWorkspace {
    /// Workspace id.
    pub id: WorkspaceId,
    /// Workspace name (at most 256 chars).
    pub name: WireName,
    /// The window showing it, or `None` when detached.
    pub window: Option<WindowId>,
    /// When it was detached, in seconds since the Unix epoch.
    pub detached_at_unix: Option<u64>,
    /// Index of its active tab.
    pub active_tab: u32,
    /// Its tabs.
    pub tabs: WireVec<OverviewTab, MAX_OVERVIEW_TERMINALS>,
    /// Its scratch terminal, if it has one.
    pub scratch_terminal: Option<OverviewTerminal>,
}

/// Every workspace with its tabs and terminals, for the Overview and the tray.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct OverviewView {
    /// All workspaces, shown and detached. The server stops at [`MAX_OVERVIEW_TERMINALS`] tabs, terminals, or
    /// [`MAX_WORKSPACES`] workspaces, in build order (#123).
    pub workspaces: WireVec<OverviewWorkspace, MAX_WORKSPACES>,
    /// What the tray helper found on the desktop.
    pub desktop: DesktopServicesView,
    /// The server stopped at a cap and left something out of `workspaces` (#123).
    pub truncated: bool,
    /// Why crash protection is off; `None` while a keeper keeps the terminals, or when the server does not say
    /// (#442).
    pub crash_protection_off: Option<CrashProtectionOffView>,
}

/// Why crash protection is off: no keeper keeps the terminals, so running programs end if the server crashes.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrashProtectionOffView {
    /// The keeper went while the server ran.
    KeeperLost,
    /// The server started without a keeper.
    NoKeeper,
}

impl CrashProtectionOffView {
    /// What the user is told, as two lines: what it means, then what to do or where to look.
    #[must_use]
    pub fn lines(self) -> [&'static str; 2] {
        let means = "Crash protection is off: programs end if the Witty server crashes.";
        match self {
            Self::KeeperLost => [means, "Restarting Witty turns it back on but ends them."],
            Self::NoKeeper => [
                means,
                "Witty started without witty-keeper; server.log says why.",
            ],
        }
    }
}

/// A recently closed session.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct SessionView {
    /// Session id.
    pub id: SessionId,
    /// Title at close time (at most 256 chars).
    pub title: WireName,
    /// Working directory at close time (at most 4096 bytes); `None` when it is longer.
    pub cwd: Option<WirePath>,
    /// The command that was running when Witty closed the terminal, if its
    /// shell reported it through Witty's integration (nonce-carrying marks).
    /// None for an idle shell, or a shell that exited on its own, or a command longer than the wire carries.
    pub last_command: Option<WireText<MAX_COMMAND>>,
    /// Name of the profile the terminal was launched from (at most 256
    /// chars, no NUL), if any; left out, never cut, when the wire cannot carry it.
    pub profile: Option<WireName>,
}

/// A link under a position: the text it covers and what it names.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LinkView {
    /// The text the link covers, in text order, both ends of each included. An OSC 8 link with an `id` may cover
    /// several runs; a detected link covers one, which may wrap across rows.
    pub ranges: WireVec<PosRange, MAX_LINK_RANGES>,
    /// What the link names.
    pub target: LinkTargetView,
}

impl LinkView {
    /// A link covering `ranges` (the first [`MAX_LINK_RANGES`]: a caller that must keep one puts it among them)
    /// that names `target`.
    #[must_use]
    pub fn new(ranges: Vec<PosRange>, target: LinkTargetView) -> Self {
        Self {
            ranges: WireVec::cut(ranges),
            target,
        }
    }
}

/// What a link names, resolved by the server. Only `Url` and `File` open; the refused kinds are shown but never
/// opened. A URL, path, scheme or host is never cut: one over [`MAX_LINK_BYTES`] bytes is no link at all.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum LinkTargetView {
    /// An `http` or `https` URL.
    Url(WireText<MAX_LINK_BYTES>),
    /// A local file.
    File {
        /// Absolute and normalised.
        path: WireText<MAX_LINK_BYTES>,
        /// The 1-based line.
        line: Option<u32>,
        /// The 1-based column.
        col: Option<u32>,
    },
    /// A URI whose scheme is not `http`, `https` or `file`; the scheme.
    RefusedScheme(WireText<MAX_LINK_BYTES>),
    /// A `file://` URL naming another machine; the host.
    RefusedHost(WireText<MAX_LINK_BYTES>),
}

#[cfg(test)]
mod tests {
    use super::CrashProtectionOffView::{KeeperLost, NoKeeper};

    #[test]
    fn the_crash_protection_lines_are_the_agreed_copy() {
        assert_eq!(
            KeeperLost.lines(),
            [
                "Crash protection is off: programs end if the Witty server crashes.",
                "Restarting Witty turns it back on but ends them.",
            ]
        );
        assert_eq!(
            NoKeeper.lines(),
            [
                "Crash protection is off: programs end if the Witty server crashes.",
                "Witty started without witty-keeper; server.log says why.",
            ]
        );
    }

    #[test]
    fn a_terminal_elsewhere_has_no_local_context_or_folder() {
        use super::{ContextView, PlaceView, TerminalView};
        let mut view = TerminalView::default();
        assert_eq!((view.local_context(), view.local_cwd()), (None, None));
        view.context = Some(ContextView::default());
        view.cwd = crate::WirePath::new("/work/app");
        assert_eq!(view.local_context(), view.context.as_ref());
        assert_eq!(view.local_cwd(), Some("/work/app"));
        view.place = Some(PlaceView::default());
        assert_eq!((view.local_context(), view.local_cwd()), (None, None));
    }
}
