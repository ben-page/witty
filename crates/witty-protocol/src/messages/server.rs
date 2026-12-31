//! Messages from server to client.

use crate::{
    ActivityEntryView, CloseTarget, ConsentView, LinkView, MAX_ACTIVITY_ENTRIES,
    MAX_ACTIVITY_OUTPUT, MAX_ARG, MAX_ARGS, MAX_CLOSED_SESSIONS, MAX_NOTICE, MAX_SELECTED_TEXT,
    MAX_VISIBLE_MATCHES, MAX_WORKSPACES, NotificationView, OverviewRequest, OverviewView,
    PlacedView, PosRange, SearchOutcome, SessionView, TabId, TermUpdate, TerminalId, WireName,
    WirePath, WireText, WireToken, WireVec, WireVersion, WorkspaceId, WorkspaceSummary,
    WorkspaceView,
};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

/// Maximum number of agents and, separately, shells in one scan. Even with every
/// launch argument at its cap, 32 commands take about 32 MiB of the 64 MiB frame.
pub const MAX_INSTALLED: usize = 32;

/// A registered adapter whose command the server found.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct InstalledAgent {
    /// Adapter id for the profile.
    pub id: WireText<{ crate::MAX_AGENT_ID }>,
    /// Display name, without the profile's " here" suffix.
    pub name: WireName,
    /// The adapter's launch command, including its arguments.
    pub command: WireVec<WireText<MAX_ARG>, MAX_ARGS>,
}

/// An installed interactive shell other than the default.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct InstalledShell {
    /// Stable name for remembering this shell.
    pub name: WireName,
    /// Display name for the profile.
    pub display: WireName,
    /// Absolute executable path.
    pub path: WirePath,
}

/// Messages from server to client.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum ServerMsg {
    /// Handshake accepted.
    Welcome {
        /// Protocol version.
        proto: u32,
        /// Server version string (at most 64 bytes).
        server_version: WireVersion,
    },
    /// Handshake refused: versions do not match.
    Incompatible {
        /// The server's protocol version.
        server_proto: u32,
        /// Server version string (at most 64 bytes).
        server_version: WireVersion,
    },
    /// The attached workspace, in full.
    Workspace(WorkspaceView),
    /// A screen update.
    TermUpdate(TermUpdate),
    /// The text of the current selection.
    SelectedText {
        /// Selected text (at most [`MAX_SELECTED_TEXT`] bytes).
        text: WireText<MAX_SELECTED_TEXT>,
    },
    /// The recently closed list.
    ClosedSessions(WireVec<SessionView, MAX_CLOSED_SESSIONS>),
    /// Whether closing a terminal would end a running program: one in its foreground that is not its shell, or an
    /// agent in the background of its shell.
    ForegroundBusy {
        /// The terminal.
        term: TerminalId,
        /// True if busy.
        busy: bool,
    },
    /// A message to show the user.
    Notice {
        /// Message text (at most [`MAX_NOTICE`] bytes; the server cuts a longer one).
        text: WireText<MAX_NOTICE>,
    },
    /// This client's window was closed on purpose: its workspace ended and it has none to show (in window mode
    /// always; in switcher and single window mode when no workspace is detached), Quit and End Everything, a restart
    /// or the server's stop, or the server refused its `Attach`. Sent last; the connection closes right
    /// after, and the client should exit instead of reporting a lost server.
    WindowClosed,
    /// Open a new window (a new client process) showing `workspace`.
    OpenWindow {
        /// The workspace the new window shows.
        workspace: WorkspaceId,
    },
    /// Another window released `tab` outside itself; claim it if the pointer
    /// just entered this window.
    TabDropOffered {
        /// The offered tab.
        tab: TabId,
    },
    /// Every workspace, sent on attach and whenever the list, a name, or what is shown changes.
    /// The server sends the first [`MAX_WORKSPACES`] (#123).
    Workspaces(WireVec<WorkspaceSummary, MAX_WORKSPACES>),
    /// `term` moved into another repo; offer to move it to that repo's workspace.
    RepoOffer {
        /// The terminal that moved.
        term: TerminalId,
        /// The repository id (at most 4096 bytes).
        repo: WirePath,
        /// The repository's display name (at most 256 chars).
        repo_name: WireName,
    },
    /// Changed entries of a terminal's activity log: each is inserted, or
    /// replaces the entry with the same `id`.
    Activity {
        /// The terminal.
        term: TerminalId,
        /// Empty the terminal's list first.
        reset: bool,
        /// Entries to upsert (at most 1000).
        entries: WireVec<ActivityEntryView, MAX_ACTIVITY_ENTRIES>,
    },
    /// The kept output of one activity entry.
    ActivityOutput {
        /// The terminal.
        term: TerminalId,
        /// The entry id.
        entry: u64,
        /// The output text (at most 1 MiB).
        text: WireText<MAX_ACTIVITY_OUTPUT>,
        /// Whether the output was cut short.
        truncated: bool,
    },
    /// Ask the user before changing an agent's configuration; answered with `ClientMsg::Consent`.
    ConsentRequest(ConsentView),
    /// A terminal asked for a desktop notification. One message per event,
    /// never merged.
    TerminalNotification(NotificationView),
    /// The Overview; sent to subscribers on every change.
    Overview(OverviewView),
    /// Raise this window to the front.
    Raise {
        /// A desktop activation token.
        activation_token: Option<WireToken>,
    },
    /// There is no window to show the Overview in: the requester spawns `witty --overview`.
    OpenOverview {
        /// What to open it for.
        request: OverviewRequest,
    },
    /// Open the Overview in this window with this request.
    OverviewRequest(OverviewRequest),
    /// The answer to [`ClientMsg::Span`](crate::ClientMsg::Span). Missing marks, a position that names no text and a request
    /// replaced by a newer span on the same terminal both get `None`.
    Span {
        /// The terminal.
        term: TerminalId,
        /// The request's id.
        request: u32,
        /// The span, both ends included.
        range: Option<PosRange>,
    },
    /// The answer to [`ClientMsg::Search`](crate::ClientMsg::Search).
    SearchResult {
        /// The terminal.
        term: TerminalId,
        /// The request's id.
        request: u32,
        /// What the search found.
        outcome: SearchOutcome,
    },
    /// How many terminals need the user (Needs you, not muted) across every workspace. Sent to every window showing a
    /// workspace when it attaches and whenever the count changes; a window with no workspace (an observer) never gets
    /// it.
    NeedsYou {
        /// The count.
        count: u32,
    },
    /// The answer to [`ClientMsg::SearchVisible`](crate::ClientMsg::SearchVisible): the matches that start in its range, in text order, at most
    /// `MAX_VISIBLE_MATCHES`; empty when the pattern is bad or the position is gone.
    SearchMatches {
        /// The terminal.
        term: TerminalId,
        /// The request's id.
        request: u32,
        /// The matches, both ends included.
        matches: WireVec<PosRange, MAX_VISIBLE_MATCHES>,
    },
    /// The answer to an [`AttachTo::Handoff`](crate::AttachTo::Handoff) attach when the server carried out the request in another window: the
    /// connection closes right after, and the launching process exits without showing a window.
    HandedOff,
    /// The answer to [`ClientMsg::LinkAt`](crate::ClientMsg::LinkAt); `None` when no link is under the position, the
    /// position is gone, or the terminal is not the client's.
    Link {
        /// The terminal.
        term: TerminalId,
        /// The request's id.
        request: u32,
        /// The link.
        link: Option<LinkView>,
    },
    /// The answer to [`ClientMsg::Sync`](crate::ClientMsg::Sync), with its `id`.
    ///
    /// The guarantee: the server sends `Synced { id }` on the same connection after the router has handled every
    /// message that connection sent before the `Sync`, and has queued every reply and push those messages caused. It
    /// is written after every such reply on that connection, including the answer to a query still running. It
    /// promises nothing about PTY output (nor any `TermUpdate`: updates are paced, a scroll's too), the agent host or
    /// the context host, nor about `Pace` and `FrameDone` (they never reach the router), nor about the pushes the
    /// router sends from a timer: an expired tab drop or tab placement, a held re-run's notice, status timers and the
    /// busy poll (status, busy flags, tab titles, folder lookups), and what those change in the Overview and the
    /// Needs-you count. A push to another window is queued there, not yet read. `Sync` counts against the queue
    /// budget like a query.
    ///
    /// When the server closes the window, a `Sync` it handled before the close is still answered, before the last
    /// message (`WindowClosed` or `HandedOff`). Every query before it is answered first, empty if it had not finished.
    /// A `Sync` read after the close gets no answer: the last message ends the connection. A connection cut without a
    /// last message answers nothing.
    Synced {
        /// The `Sync`'s id.
        id: u64,
    },
    /// The server is handing itself to a newer build (ADR-0037): it reads no input from here on, and the window
    /// blocks input and cancels its open dialogs unanswered until `Relaunch` or `UpgradeAborted` comes. Added in
    /// `PROTO_VERSION` 27.
    Upgrading,
    /// The newer build's server has taken over: the window replaces itself with `exe` run with `args` (it adds its
    /// activation token and the clipboard it owns). Sent last; the connection closes right after. Added in
    /// `PROTO_VERSION` 27.
    Relaunch {
        /// The newer build's client program.
        exe: WirePath,
        /// What the window shows again: `--attach-workspace <id>`, or `--overview`.
        args: WireVec<WireText<MAX_ARG>, MAX_ARGS>,
    },
    /// The upgrade did not happen: this server goes on serving the window, whose terminals stay with this build.
    /// Added in `PROTO_VERSION` 27.
    UpgradeAborted {
        /// Why, for the window's warning (at most [`MAX_NOTICE`] bytes; the server cuts a longer one).
        text: WireText<MAX_NOTICE>,
    },
    /// Witty mode, as a window last set it; sent on every change and when a window attaches (once one has been set
    /// since the server started). Never to the tray helper. Added in `PROTO_VERSION` 28.
    WittyMode {
        /// Witty mode is on.
        on: bool,
    },
    /// The server has decided to exit (Quit All, `SIGTERM`, a panic): sent once to every window the server serves
    /// at that decision, before any of them is closed. Never to the tray helper. A window closed after it opens
    /// none of its queued windows, so a launch queued before another window's Quit All starts no client and no
    /// server (#85). Added in `PROTO_VERSION` 31.
    Exiting,
    /// The answer to a [`ClientMsg::CloseUnlessRunning`](crate::ClientMsg::CloseUnlessRunning) that closed nothing: a
    /// program is running in a terminal it would end. At least one of `own` and `scratch` is true. Confirmed, the
    /// window sends `CloseTerminal`, or `CloseTab` for each tab. Added in `PROTO_VERSION` 34.
    CloseAsks {
        /// What was to close, as the request named it.
        target: CloseTarget,
        /// A program is running in a terminal of `target`.
        own: bool,
        /// A program is running in the scratch terminal the close would end (it would leave the workspace no tab).
        scratch: bool,
    },
    /// What this window moved or opened is in a workspace it does not show, and no window opens for it. A move the
    /// server refused sends only its notice. Added in `PROTO_VERSION` 34.
    Placed {
        /// The workspace it is in.
        workspace: WorkspaceId,
        /// That workspace's name (at most 256 chars). The window's list may lack the workspace: the list is cut at
        /// [`MAX_WORKSPACES`].
        name: WireName,
        /// What happened to it.
        what: PlacedView,
        /// Another window shows the workspace; else no window does.
        elsewhere: bool,
    },
    /// Completion of this window's active Git request.
    GitResult {
        /// Workspace shown when the request was issued.
        workspace: WorkspaceId,
        /// Tab for this result.
        tab: TabId,
        /// Request being answered.
        request: u64,
        /// A bounded result, sent only to the requesting window.
        answer: super::GitAnswer,
    },
    /// Private reply for the owning Git tab.
    GitEvent {
        /// Originating workspace.
        workspace: WorkspaceId,
        /// Originating tab.
        tab: TabId,
        /// Request number.
        request: u64,
        /// Server-issued operation ID or zero on refusal before queueing.
        operation: u64,
        /// Progress, decision or outcome.
        event: Box<crate::write::Event>,
    },
    /// A watched directory changed. Schedule a check when the matching snapshot is visible.
    GitChanged {
        /// Attached workspace.
        workspace: WorkspaceId,
        /// Tab that owns this snapshot.
        tab: TabId,
        /// Request that produced the selectable rows.
        generation: u64,
    },
    /// The server released a snapshot and its row handles. Discard only this generation.
    GitExpired {
        /// Attached workspace.
        workspace: WorkspaceId,
        /// Tab that owned the snapshot.
        tab: TabId,
        /// Request that produced the released rows.
        generation: u64,
    },
    /// Latest completed scan, on attach and after each rescan.
    Installed {
        /// Agents in profile order.
        agents: WireVec<InstalledAgent, MAX_INSTALLED>,
        /// Shells in profile order.
        shells: WireVec<InstalledShell, MAX_INSTALLED>,
    },
    /// Private answer to a [`ClientMsg::Hosting`](crate::ClientMsg::Hosting) request.
    HostingResult {
        /// Originating workspace.
        workspace: WorkspaceId,
        /// Originating tab.
        tab: TabId,
        /// Request number being answered.
        request: u64,
        /// Bounded hosting answer.
        answer: Box<crate::hosting::HostingAnswer>,
    },
    /// Apply a template's panel choices to the new terminals only.
    LayoutPanels {
        /// New workspace.
        workspace: WorkspaceId,
        /// Launch order and per-terminal activity panel setting.
        choices: crate::WireVec<(TerminalId, bool), { crate::MAX_WORKSPACE_TERMINALS }>,
    },
    /// Ask the focused window before releasing the program's clipboard text.
    ClipboardQuestion {
        /// Requesting terminal.
        term: TerminalId,
        /// Server-issued question number.
        request: u64,
        /// Decoded UTF-8 bytes. Zero asks to clear.
        bytes: u32,
    },
    /// A program's clipboard write: one the window approved and the server
    /// rechecked, or one the settings allow without a question.
    ClipboardWrite {
        /// Requesting terminal.
        term: TerminalId,
        /// The answered question. `None` when none was asked.
        request: Option<u64>,
        /// The new text. An empty string clears the clipboard.
        text: WireText<{ crate::MAX_CLIPBOARD_BYTES }>,
    },
    /// The visible tokens for a quick selection. Empty if stale or superseded.
    QuickMatches {
        /// Target terminal.
        term: TerminalId,
        /// The request id from the window.
        request: u32,
        /// Visible matches in display order.
        matches: WireVec<crate::QuickMatchView, { crate::MAX_QUICK_MATCHES }>,
    },
    /// Messages between agents, to a window that subscribed ([`ClientMsg::SubscribeMessages`](crate::ClientMsg)):
    /// everything first, in as many of these as it takes, then only what changes.
    AgentMessages {
        /// Everything the window holds from before is void. Set on the first part after each subscription.
        reset: bool,
        /// Messages: the newest first after a subscription, so the first part has the newest conversation, and the
        /// oldest first in a change. Each replaces the one with its id. The latest view of a party holds for all its
        /// messages, so when an agent is renamed one of them comes again.
        messages: WireVec<crate::AgentMessageView, { crate::MAX_MESSAGES_PART }>,
        /// Messages the server no longer keeps.
        dropped: WireVec<u64, { crate::MAX_AGENT_MESSAGES }>,
        /// Every pair that is stopped or asked about; replaces the list before.
        pairs: WireVec<crate::PairView, { crate::MAX_AGENT_PAIRS }>,
        /// Every kind of agent that can exchange messages; replaces the list before.
        kinds: WireVec<crate::KindView, { crate::MAX_AGENT_KINDS }>,
    },
    /// A [`ConsentRequest`](Self::ConsentRequest) this window has not answered is void: another question took its place,
    /// or there is nothing to ask any more.
    ConsentWithdrawn {
        /// Adapter id the request named.
        adapter: WireText<{ crate::MAX_AGENT_ID }>,
        /// Which request it was.
        about: crate::ConsentAbout,
    },
}

impl ServerMsg {
    /// A [`Notice`](Self::Notice) of `text`, cut to [`MAX_NOTICE`] bytes on a character boundary.
    #[must_use]
    pub fn notice<'a>(text: impl Into<Cow<'a, str>>) -> Self {
        Self::Notice {
            text: WireText::cut(text),
        }
    }

    /// A [`Raise`](Self::Raise) with `activation_token`: the token a client sent, relayed as it arrived (a
    /// [`WireToken`] holds only a valid one).
    #[must_use]
    pub fn raise(activation_token: Option<WireToken>) -> Self {
        Self::Raise { activation_token }
    }
}
