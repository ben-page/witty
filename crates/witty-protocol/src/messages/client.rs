//! Messages from client to server.
//!
//! Every text and list field is a capped type that refuses, never cuts: what a client sends is meant literally (a
//! paste, a command, a pattern, a token), and a cut one would run or find something the user did not ask for.

use crate::{
    AttachTo, AttentionView, ClientEnv, ClientPrefs, CloseTarget, ConsentAbout, ConsentChoice,
    KeyEvent, LaunchPlace, LaunchSpec, MAX_AGENT_ID, MAX_DESKTOP_HINT, MAX_INPUT, MAX_PASTE,
    MAX_WORD_CHARS, MouseEvent, OverviewRequest, Pos, PosRange, SearchQuery, SessionId, SpanKind,
    SplitDir, TabId, TerminalId, WireName, WireText, WireToken, WireVersion, WorkspaceId,
    WorkspaceTarget,
};
use serde::{Deserialize, Serialize};

/// Messages from client to server.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum ClientMsg {
    /// First message: protocol version and client build.
    Hello {
        /// Protocol version the client speaks.
        proto: u32,
        /// Client version string.
        client_version: WireVersion,
    },
    /// The client display's refresh rate.
    Pace {
        /// Refresh rate in Hz.
        refresh_hz: f32,
    },
    /// The client finished drawing update `seq`.
    FrameDone {
        /// Sequence number of the update.
        seq: u64,
        /// Time spent drawing, in milliseconds.
        draw_ms: f32,
    },
    /// Text to paste: raw text, which the server encodes for the terminal's
    /// modes (bracketed when the program asked for it). Meaning changed in
    /// `PROTO_VERSION` 10; before it the client framed the text itself.
    Paste {
        /// Target terminal.
        term: TerminalId,
        /// Text to paste.
        text: WireText<MAX_PASTE>,
    },
    /// The terminal's viewport size changed. Applies to a terminal the window shows or previews; the last resize the
    /// server received wins.
    Resize {
        /// Target terminal.
        term: TerminalId,
        /// Columns.
        cols: u16,
        /// Rows.
        rows: u16,
        /// Physical width and height of one grid cell. None leaves the last measurement in effect.
        cell_px: Option<(u16, u16)>,
    },
    /// Scroll the viewport; positive is toward older lines.
    Scroll {
        /// Target terminal.
        term: TerminalId,
        /// Lines to scroll.
        delta: i32,
    },
    /// Return the viewport to the live bottom.
    ScrollToBottom {
        /// Target terminal.
        term: TerminalId,
    },
    /// A mouse event for a terminal that requested reporting.
    Mouse {
        /// Target terminal.
        term: TerminalId,
        /// The event.
        event: MouseEvent,
    },
    /// Open a new tab, optionally in another terminal's working directory.
    NewTab {
        /// Terminal whose cwd to inherit.
        cwd_from: Option<TerminalId>,
    },
    /// Split a terminal.
    Split {
        /// Terminal to split.
        term: TerminalId,
        /// Split direction.
        dir: SplitDir,
    },
    /// Close a terminal, whatever runs in it: what a confirmed question sends.
    CloseTerminal {
        /// Terminal to close.
        term: TerminalId,
    },
    /// Close a tab and its terminals, whatever runs in them: what a confirmed question sends.
    CloseTab {
        /// Tab to close.
        tab: TabId,
    },
    /// Focus a terminal.
    Focus {
        /// Terminal to focus.
        term: TerminalId,
    },
    /// Activate a tab of the window's workspace; any other tab is ignored.
    SelectTab {
        /// Tab to activate.
        tab: TabId,
    },
    /// Move a tab of the window's workspace to position `to`, clamped to the
    /// end; any other tab is ignored.
    MoveTab {
        /// Tab to move.
        tab: TabId,
        /// New position.
        to: u32,
    },
    /// Rename a tab; `None` clears the custom title.
    RenameTab {
        /// Tab to rename.
        tab: TabId,
        /// New title.
        title: Option<WireName>,
    },
    /// Reopen a recently closed session.
    ReopenClosed {
        /// Session to reopen.
        session: SessionId,
        /// Also re-run the session's last command once the shell is ready.
        rerun: bool,
        /// Reopen through this launch (a profile) instead of the plain shell.
        /// Validated as `Launch` is.
        launch: Option<LaunchSpec>,
    },
    /// Close everything and stop the server.
    QuitAll,
    /// Disconnect, leaving the workspace running.
    Detach,
    /// Set the ratio of the split separating terminals `a` and `b` in a tab
    /// (their lowest common split). Sent once at the end of a separator drag.
    SetRatio {
        /// The tab.
        tab: TabId,
        /// A terminal on one side of the split.
        a: TerminalId,
        /// A terminal on the other side.
        b: TerminalId,
        /// Fraction given to the left/top side; the server clamps it to
        /// the core split limits (`MIN_SPLIT_RATIO`..=`MAX_SPLIT_RATIO`). Must be finite.
        ratio: f32,
    },
    /// Second message, right after `Hello`: what this window shows.
    Attach {
        /// The workspace to show.
        to: AttachTo,
        /// What the first tab runs when this attach creates a workspace
        /// (`AttachTo::NewWorkspace`, or `Default` with nothing detached);
        /// ignored otherwise. A `LaunchCwd::FromTerminal` in it is ignored:
        /// `NewWorkspace.cwd_from` says the folder.
        launch: Option<LaunchSpec>,
        /// The launching client's session variables. Boxed: by value it makes this the largest `ClientMsg` variant by a
        /// wide margin, and every enum that holds a message larger.
        env: Box<ClientEnv>,
    },
    /// Move a tab of this window's workspace into a new window.
    MoveTabToNewWindow {
        /// The tab to move.
        tab: TabId,
    },
    /// A tab was dragged out and released outside this window.
    DropTabOutside {
        /// The dragged tab.
        tab: TabId,
    },
    /// This window takes a tab offered with `TabDropOffered`, at `index`
    /// (`None` appends).
    ClaimDroppedTab {
        /// The offered tab.
        tab: TabId,
        /// Where to insert it; the server clamps it.
        index: Option<u32>,
    },
    /// Show or hide this window's scratch terminal (starting it the first time).
    ToggleScratch,
    /// Turn this window's scratch terminal into a tab.
    PromoteScratch,
    /// Start a terminal from a resolved profile.
    Launch {
        /// What to run.
        spec: LaunchSpec,
        /// Where it goes.
        place: LaunchPlace,
    },
    /// The window's workspace preferences; sent once the handshake completes, and again when they change.
    SetPrefs(ClientPrefs),
    /// Show another workspace in this window (`Default` is ignored). A workspace shown elsewhere is swapped.
    ///
    /// From a workspace-less window (attached with `AttachTo::Overview`) it attaches the chosen
    /// detached workspace, or a new one, into this window; a workspace shown in another window is
    /// refused with a notice, never swapped.
    SwitchWorkspace {
        /// The workspace to show.
        to: AttachTo,
        /// A terminal to start in it, as for `Attach`.
        launch: Option<LaunchSpec>,
    },
    /// Rename a workspace.
    RenameWorkspace {
        /// The workspace.
        workspace: WorkspaceId,
        /// The new name.
        name: WireName,
    },
    /// Move a tab to another workspace.
    MoveTabToWorkspace {
        /// The tab.
        tab: TabId,
        /// Where it goes.
        to: WorkspaceTarget,
    },
    /// Move a terminal to another workspace.
    MoveTerminalToWorkspace {
        /// The terminal.
        term: TerminalId,
        /// Where it goes.
        to: WorkspaceTarget,
    },
    /// The user looked at this terminal: clear its unseen-output status.
    MarkSeen {
        /// The terminal.
        term: TerminalId,
    },
    /// Ask for the kept output of an activity entry; answered with
    /// `ServerMsg::ActivityOutput`.
    ActivityOutput {
        /// The terminal.
        term: TerminalId,
        /// The entry id.
        entry: u64,
    },
    /// The user's answer to a `ServerMsg::ConsentRequest`.
    Consent {
        /// Adapter id the request named.
        adapter: WireText<MAX_AGENT_ID>,
        /// Which request it was.
        about: ConsentAbout,
        /// The answer.
        choice: ConsentChoice,
    },
    /// Start or stop receiving `ServerMsg::Overview`; sent by a window showing the Overview and by the tray.
    SubscribeOverview {
        /// Whether to receive it.
        on: bool,
    },
    /// The Overview previews this terminal (or none): it counts as looked at while the window is
    /// focused.
    Preview {
        /// The terminal, or `None` to stop.
        term: Option<TerminalId>,
    },
    /// Bring a terminal to the front: show it in a window, reopening its workspace if detached.
    Reveal {
        /// The terminal.
        term: TerminalId,
        /// A desktop activation token to pass to the window raise.
        activation_token: Option<WireToken>,
    },
    /// Set a terminal's attention.
    SetAttention {
        /// The terminal.
        term: TerminalId,
        /// The new attention.
        attention: AttentionView,
    },
    /// This window gained or lost focus.
    WindowFocused {
        /// Whether it has focus now.
        focused: bool,
    },
    /// Open the Overview in a window (any window, or a new one).
    ShowOverview {
        /// A desktop activation token, as for `Reveal`.
        activation_token: Option<WireToken>,
        /// What to open it for.
        request: OverviewRequest,
    },
    /// From the tray helper only: which desktop services it found.
    DesktopServices {
        /// Whether a tray host is present.
        tray_host: bool,
        /// Whether a notification service is present.
        notification_service: bool,
        /// A short hint for the user when something is missing.
        hint: Option<WireText<MAX_DESKTOP_HINT>>,
    },
    /// A key event for a terminal; the server's engine decides which bytes the program receives.
    Key {
        /// Target terminal.
        term: TerminalId,
        /// The event.
        event: KeyEvent,
    },
    /// Text with no key behind it, such as an input-method commit.
    Text {
        /// Target terminal.
        term: TerminalId,
        /// The text.
        text: WireText<MAX_INPUT>,
    },
    /// The terminal gained or lost the keyboard's focus. The server sends the program a focus report if it asked for
    /// them.
    FocusReport {
        /// Target terminal.
        term: TerminalId,
        /// Whether it has focus.
        focused: bool,
    },
    /// Ask for the text between two positions. Answered with exactly one [`ServerMsg::SelectedText`](crate::ServerMsg::SelectedText), empty if a
    /// position names text the terminal no longer holds.
    SelectRange {
        /// Target terminal.
        term: TerminalId,
        /// The range, both ends included.
        range: PosRange,
        /// Rectangular selection.
        block: bool,
    },
    /// Ask for a text span or shell boundary. Answered with exactly one [`ServerMsg::Span`](crate::ServerMsg::Span) carrying the same
    /// `request`. A newer span on the same terminal replaces an unanswered one, which gets `None`.
    Span {
        /// Target terminal.
        term: TerminalId,
        /// The client's id for this request, echoed in the answer.
        request: u32,
        /// The position.
        at: Pos,
        /// What to look up.
        kind: SpanKind,
        /// Characters besides letters and digits that belong to a word.
        word_chars: WireText<MAX_WORD_CHARS>,
    },
    /// Search a terminal's text. Answered with exactly one [`ServerMsg::SearchResult`](crate::ServerMsg::SearchResult) carrying the same `request`.
    Search {
        /// Target terminal.
        term: TerminalId,
        /// The client's id for this request, echoed in the answer.
        request: u32,
        /// What to search for, and from where.
        query: SearchQuery,
    },
    /// Every match of a pattern whose first cell lies in a range. Answered with exactly one
    /// [`ServerMsg::SearchMatches`](crate::ServerMsg::SearchMatches) carrying the same `request`. `query.from` and `query.direction` are ignored.
    SearchVisible {
        /// Target terminal.
        term: TerminalId,
        /// The client's id for this request, echoed in the answer.
        request: u32,
        /// What to search for.
        query: SearchQuery,
        /// Where matches may start, both ends included.
        within: PosRange,
    },
    /// Scroll the viewport so the row of `at` shows: unchanged when it already does, otherwise that row goes to the
    /// viewport's middle. No answer; a position the terminal no longer holds does nothing.
    ScrollTo {
        /// Target terminal.
        term: TerminalId,
        /// The position to reveal.
        at: Pos,
    },
    /// Scroll the viewport to exactly `offset` rows back from the live screen, clamped to the history the terminal
    /// holds; 0 is the live screen, as [`ClientMsg::ScrollToBottom`]. No answer.
    ScrollToOffset {
        /// Target terminal.
        term: TerminalId,
        /// The wanted `viewport_offset`.
        offset: u32,
    },
    /// The Overview's Clear all: mark every terminal in every workspace seen, as `MarkSeen` does for one.
    MarkAllSeen,
    /// Turn a pane of this window's workspace into a new tab after its own.
    PromotePane {
        /// The pane's terminal.
        term: TerminalId,
    },
    /// Ends a workspace: every terminal of it ends and its sessions go to Recently closed (spec §5.2).
    EndWorkspace {
        /// The workspace to end, shown or detached.
        workspace: WorkspaceId,
    },
    /// Bring the window showing `workspace` to the front and change nothing in it: not its tab, its focused pane or its
    /// scratch terminal (the Overview opening a workspace row; [`ClientMsg::Reveal`] focuses a terminal). A detached
    /// workspace is delivered as `Reveal` delivers one.
    RaiseWorkspace {
        /// The workspace.
        workspace: WorkspaceId,
        /// A desktop activation token, as for `Reveal`.
        activation_token: Option<WireToken>,
    },
    /// The answer to `term`'s re-run prompt ([`TerminalView::held_command`](crate::TerminalView::held_command)): with `run` the server types the held
    /// command at the shell's prompt, without it drops the command. A terminal running a program keeps its command and
    /// the window gets a notice.
    AnswerHeld {
        /// The terminal, in the window's workspace.
        term: TerminalId,
        /// Run the command (`false`: drop it).
        run: bool,
    },
    /// Move terminal `term`, in whichever workspace holds it, into a new workspace and open a window on it (the
    /// Overview's "Move to New Window"): alone in its tab the tab goes, from a split it becomes the new workspace's
    /// only tab. A workspace's only terminal and the scratch terminal stay. In single window mode the new workspace
    /// stays detached (ADR-0031).
    MoveTerminalToNewWindow {
        /// The terminal.
        term: TerminalId,
    },
    /// Ask for the link under a position. Answered with exactly one [`ServerMsg::Link`](crate::ServerMsg::Link)
    /// carrying the same `request`.
    LinkAt {
        /// Target terminal.
        term: TerminalId,
        /// The client's id for this request, echoed in the answer.
        request: u32,
        /// The position.
        at: Pos,
    },
    /// A barrier: the server answers with [`ServerMsg::Synced`](crate::ServerMsg::Synced) carrying the same `id`, for
    /// a sender that needs to know the server has caught up with what it sent: tests, tools, and a window after each
    /// `SelectTab` (its tab bar's wheel steps from the picked tab until the answer). Any kind of window may send it.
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
    Sync {
        /// Echoed in the `Synced`; the server gives it no meaning (two `Sync`s with one id get a `Synced` each, in
        /// order).
        id: u64,
    },
    /// Text to paste with its control characters kept (the Paste Raw command): the server encodes it as `Paste`
    /// does, but removes nothing but the bracket markers. Added in `PROTO_VERSION` 25.
    PasteRaw {
        /// Target terminal.
        term: TerminalId,
        /// Text to paste.
        text: WireText<MAX_PASTE>,
    },
    /// Witty mode for every window (added in `PROTO_VERSION` 28). The server keeps it while it runs and sends `WittyMode` to every window, this
    /// one included.
    SetWittyMode {
        /// Witty mode is on.
        on: bool,
    },
    /// Close the target, in whichever workspace holds it, unless a program is running in a terminal the close would
    /// end. The server looks and closes in one turn, so nothing starts in between: it closes everything as
    /// [`CloseTerminal`](Self::CloseTerminal) and [`CloseTab`](Self::CloseTab) do, or closes nothing and answers
    /// [`ServerMsg::CloseAsks`](crate::ServerMsg::CloseAsks). Ids the server does not know are skipped. Added in
    /// `PROTO_VERSION` 34.
    CloseUnlessRunning(CloseTarget),
    /// Open a Git tab or select a worktree in the invoking Git tab.
    OpenGit {
        /// Workspace where the command was invoked.
        workspace: WorkspaceId,
        /// Target terminal or local folder.
        target: super::GitOpen,
        /// Force a new view even if this folder is already open.
        another: bool,
    },
    /// Remember the active Git tab's page across moves and restarts.
    GitPage {
        /// Active Git tab.
        tab: TabId,
        /// Selected page.
        page: super::GitPageView,
    },
    /// Read from the visible Git tab. Every request supersedes prior work for that window.
    GitRead {
        /// Workspace displayed by this window.
        workspace: WorkspaceId,
        /// Active Git tab.
        tab: TabId,
        /// Strictly increasing within the window.
        request: u64,
        /// Snapshot request being used. Zero for initial approval.
        generation: u64,
        /// The requested operation.
        query: super::GitQuery,
    },
    /// Start a workspace in a user-chosen directory, overriding the profile's starting folder.
    CreateWorkspaceIn {
        /// Absolute path selected by the user.
        directory: crate::WirePath,
        /// Optional user-supplied name.
        name: Option<WireName>,
        /// Default profile, if configured.
        launch: Option<LaunchSpec>,
    },
    /// Move a workspace to the requesting window or out to its own window in freeform mode.
    MoveWorkspace {
        /// The workspace to transfer.
        workspace: WorkspaceId,
        /// Open a new window for it instead of moving it here.
        new_window: bool,
    },
    /// Git changes and interactive requests are independent of cancellable navigation.
    GitAction {
        /// Workspace displayed by this window.
        workspace: WorkspaceId,
        /// Active Git tab.
        tab: TabId,
        /// Window request number.
        request: u64,
        /// The exact board being acted on, or zero for creation and recovery.
        generation: u64,
        /// A bounded typed operation or response.
        command: Box<crate::write::Command>,
    },
    /// Refresh installed agents and shells for all clients. Joins a scan in progress.
    RescanInstalled,
    /// A Git hosting discovery, read, or mutation request for this window's active Git tab.
    Hosting {
        /// Attached workspace.
        workspace: WorkspaceId,
        /// Active Git tab.
        tab: TabId,
        /// Request number for correlating the private reply.
        request: u64,
        /// Bounded hosting query or action.
        query: Box<crate::hosting::HostingQuery>,
    },
    /// Exchange two panes of the attached window's active tab.
    SwapPanes {
        /// The tab that supplied both terminal IDs.
        tab: TabId,
        /// First pane.
        first: TerminalId,
        /// Second pane.
        second: TerminalId,
    },
    /// One input event for a reviewed set of panes in the active tab.
    Broadcast {
        /// Tab and keyboard focus at review time.
        tab: TabId,
        /// Active pane, whether selected or not.
        focused: TerminalId,
        /// Every pane, in layout order. Fail closed on any difference.
        members: crate::WireVec<(TerminalId, BroadcastChoice), { crate::MAX_WORKSPACE_TERMINALS }>,
        /// One unencoded event for the selected terminals.
        input: BroadcastInput,
    },
    /// Open a reviewed terminal layout in a new workspace.
    OpenLayout {
        /// The workspace the user reviewed leaving.
        workspace: WorkspaceId,
        /// The new workspace's name.
        name: WireName,
        /// Each complete tree starts a new tab. No live ids or command histories.
        nodes: crate::WireVec<LayoutLaunch, { crate::MAX_LAYOUT_NODES }>,
    },
    /// Arrange one pane in the active tab.
    ArrangePane {
        /// Tab at selection time.
        tab: TabId,
        /// Target.
        term: TerminalId,
        /// Explicit action.
        action: PaneAction,
    },
    /// Consent for a single foreground OSC 52 write. No clipboard contents travel back.
    ClipboardAnswer {
        /// Server-issued question number.
        request: u64,
        /// True only for Allow once.
        allow: bool,
    },
    /// Desktop appearance reported by a window. The server selects the
    /// profile colors and owns all theme replies.
    DesktopTheme {
        /// None for no preference or an unavailable desktop service.
        light: Option<bool>,
    },
    /// Align a position with the viewport's top row, clamped to the history held.
    ScrollToTop {
        /// Target terminal.
        term: TerminalId,
        /// Position to align.
        at: Pos,
    },
    /// Paste shell-quoted paths only in a visible, local terminal.
    DropPaths {
        /// Target of the drop.
        term: TerminalId,
        /// Quoted paths separated by single spaces.
        text: WireText<MAX_PASTE>,
    },
    /// Label tokens in the current viewport. A newer request supersedes this one.
    QuickSelect {
        /// Target terminal.
        term: TerminalId,
        /// Id echoed in the answer.
        request: u32,
        /// First visible cell when the window asked.
        top: Pos,
        /// Copy-only patterns. Compile outside the terminal lock.
        patterns: crate::QuickExpressions,
    },
    /// Start (or stop) receiving [`ServerMsg::AgentMessages`](crate::ServerMsg::AgentMessages). Each start sends
    /// everything again. A new connection is not subscribed.
    SubscribeMessages {
        /// Whether to receive them.
        on: bool,
    },
    /// Stop two agents from exchanging messages, or let them go on. What is stopped here is allowed again only here;
    /// letting them go on also starts their count again.
    SetPairStopped {
        /// One party.
        a: u64,
        /// The other.
        b: u64,
        /// Whether they are stopped.
        stopped: bool,
    },
    /// Discard an unread message. Its sender is not told.
    DiscardMessage {
        /// The message.
        id: u64,
    },
    /// Turn messages on or off for the agent in one terminal.
    SetTerminalMessages {
        /// The terminal.
        term: TerminalId,
        /// Whether it takes part.
        on: bool,
    },
    /// Turn messages on or off for one kind of agent. Off holds at once. On is a wish: it changes the agent's
    /// configuration, so this window is asked first, with `ServerMsg::ConsentRequest`. A kind that did change comes with
    /// the next [`KindView`](crate::KindView)s.
    SetAgentMessages {
        /// Adapter id (at most 64 bytes).
        adapter: WireText<MAX_AGENT_ID>,
        /// Whether they take part.
        on: bool,
    },
}

/// A tab-scoped arrangement action.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneAction {
    /// Join a stack with the target.
    StackWith(TerminalId),
    /// Float over this tab.
    Float,
    /// Toggle the pin above other floats.
    Pin,
    /// Return to the original split position.
    Dock,
}

impl From<PaneAction> for witty_core::PaneAction {
    fn from(a: PaneAction) -> Self {
        match a {
            PaneAction::StackWith(t) => Self::StackWith(t.into()),
            PaneAction::Float => Self::Float,
            PaneAction::Pin => Self::Pin,
            PaneAction::Dock => Self::Dock,
        }
    }
}

/// Optional presentation for one leaf of a tab's canonical layout.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneLayer {
    /// Shared split slot.
    Stack {
        /// Tab-local label.
        group: u16,
        /// Is this member visible?
        active: bool,
    },
    /// Floating pane.
    Float {
        /// Keep above unpinned floats.
        pinned: bool,
        /// Position in its layer.
        order: u16,
    },
}

impl From<PaneLayer> for witty_core::PaneLayer {
    fn from(l: PaneLayer) -> Self {
        match l {
            PaneLayer::Stack { group, active } => Self::Stack { group, active },
            PaneLayer::Float { pinned, order } => Self::Float { pinned, order },
        }
    }
}

impl From<witty_core::PaneLayer> for PaneLayer {
    fn from(l: witty_core::PaneLayer) -> Self {
        match l {
            witty_core::PaneLayer::Stack { group, active } => Self::Stack { group, active },
            witty_core::PaneLayer::Float { pinned, order } => Self::Float { pinned, order },
        }
    }
}

impl crate::TabView {
    /// The layer of the named pane, or ordinary tile.
    #[must_use]
    pub fn layer(&self, id: TerminalId) -> Option<PaneLayer> {
        self.layers
            .iter()
            .find(|(t, _)| *t == id)
            .map(|(_, layer)| *layer)
    }

    /// Whether another member of this pane's stack is active.
    #[must_use]
    pub fn hidden_member(&self, term: TerminalId) -> bool {
        matches!(
            self.layer(term),
            Some(PaneLayer::Stack { active: false, .. })
        )
    }
}

/// Flat preorder nodes resolved from a reusable template by the reviewing window.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum LayoutLaunch {
    /// A new terminal.
    Pane {
        /// Freshly resolved profile settings.
        spec: Box<LaunchSpec>,
        /// A stack or floating panel in this tab.
        layer: Option<PaneLayer>,
        /// Start with activity open.
        activity: bool,
    },
    /// A branch followed by its two children.
    Split {
        /// Placement of the second child.
        dir: SplitDir,
        /// Fraction for the first child.
        ratio: f32,
    },
}

/// Whether one reviewed pane may receive a broadcast.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum BroadcastChoice {
    /// A held command or a program waiting for attention.
    Excluded,
    /// Eligible, but left out of the reviewed set.
    Unchecked,
    /// Explicitly selected for this broadcast.
    Selected,
}

/// Input is encoded separately using each recipient's current modes.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum BroadcastInput {
    /// A physical key transition.
    Key(KeyEvent),
    /// Committed text, including input methods.
    Text(WireText<MAX_INPUT>),
    /// A checked plain paste.
    Paste(WireText<MAX_PASTE>),
    /// A checked paste retaining controls.
    PasteRaw(WireText<MAX_PASTE>),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FrameReader, write_msg};

    fn t(n: u64) -> TerminalId {
        TerminalId(n)
    }

    fn roundtrip<T>(values: Vec<T>)
    where
        T: Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
    {
        let mut wire = Vec::new();
        for v in &values {
            write_msg(&mut wire, v).unwrap();
        }
        let mut r = FrameReader::new(wire.as_slice());
        for v in values {
            assert_eq!(r.read_msg::<T>().unwrap(), Some(v));
        }
        assert_eq!(r.read_msg::<T>().unwrap(), None);
    }

    #[test]
    fn hello_layout_is_unchanged() {
        let mut wire = Vec::new();
        write_msg(
            &mut wire,
            &ClientMsg::Hello {
                proto: 8,
                client_version: "witty".into(),
            },
        )
        .unwrap();
        let mut r = FrameReader::new(wire.as_slice());
        assert_eq!(
            r.read_msg::<ClientMsg>().unwrap(),
            Some(ClientMsg::Hello {
                proto: 8,
                client_version: "witty".into(),
            })
        );
    }

    #[test]
    fn attach_to_new_workspace_roundtrips_every_form() {
        let attach = |cwd_from, name: Option<&str>| ClientMsg::Attach {
            to: AttachTo::NewWorkspace {
                cwd_from,
                name: name.map(WireName::cut),
            },
            launch: None,
            env: Box::default(),
        };
        roundtrip(vec![
            attach(None, None),
            attach(Some(t(7)), None),
            attach(None, Some("release prep")),
            attach(Some(t(7)), Some("")),
        ]);
    }
}
