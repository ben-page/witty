//! Witty wire protocol: versioned message types, length-prefixed postcard framing, the compact
//! row encoding used for screen updates, and the size caps applied to peer-supplied data.
//!
//! This crate is shared by the server and the client. It must not depend on I/O beyond
//! `std::io::{Read, Write}` framing, threads, GUI, or terminal emulation.
// A match on a wire type names every variant, so a new one is a compile error wherever it is matched (#198).
#![deny(clippy::wildcard_enum_match_arm)]

mod capped;
mod caps;
pub mod convert;
mod framing;
pub mod handoff;
pub mod handshake;
pub mod hosting;
pub mod keeper;
mod keys;
mod messages;
mod positions;
pub mod review;
mod row;
mod search;
mod version;
pub mod write;

pub use capped::{
    FrameOp, FrameSource, ImageAnimation, ImageBytes, ImageFormat, ImageFrame, ImagePlacement,
    ImageSnapshot, ImageSource, MAX_IMAGE_BYTES, MAX_IMAGE_EDGE, MAX_IMAGE_PLACEMENTS,
    MAX_IMAGE_SOURCES, MAX_TERMINAL_IMAGE_BYTES, WireChars, WireName, WirePath, WireText,
    WireToken, WireVec, WireVersion,
};
pub use caps::{
    CapError, MAX_ACTIVATION_TOKEN, MAX_ACTIVITY_ENTRIES, MAX_ACTIVITY_OUTPUT, MAX_AGENT_ID,
    MAX_AGENT_SESSION_ID, MAX_ARG, MAX_ARGS, MAX_CLIENT_FRAME, MAX_CLIPBOARD_BYTES,
    MAX_CLOSED_SESSIONS, MAX_COMMAND, MAX_CONSENT_SUMMARY, MAX_CONSENT_TEXT, MAX_DESKTOP_HINT,
    MAX_DIM, MAX_ENV, MAX_HANDSHAKE_FRAME, MAX_INPUT, MAX_KEY_TEXT, MAX_LAYOUT_NODES,
    MAX_LINK_BYTES, MAX_LINK_RANGES, MAX_NOTICE, MAX_NOTIFY_BODY, MAX_NOTIFY_TITLE,
    MAX_OVERVIEW_TERMINALS, MAX_PASTE, MAX_SEARCH_ERROR, MAX_SEARCH_PATTERN, MAX_SELECTED_TEXT,
    MAX_SERVER_FRAME, MAX_STATUS_MSG, MAX_TITLE, MAX_VERSION, MAX_VISIBLE_MATCHES, MAX_WORD_CHARS,
    MAX_WORKSPACE_TABS, MAX_WORKSPACE_TERMINALS, MAX_WORKSPACES, MAX_ZEROWIDTH_PER_CELL,
    valid_activation_token, valid_client_env_value, validate_client_msg, validate_server_msg,
};
pub use framing::{FrameReader, cap_refusal, encoded_len, write_client_msg, write_msg};
pub use keys::{KeyCode, KeyEvent, KeyKind, KeyName};
pub use messages::{
    ActivityEntryView, AgentView, AttachTo, AttentionView, BranchView, BroadcastChoice,
    BroadcastInput, ClientEnv, ClientMsg, ClientPrefs, CloseTarget, ConsentAbout, ConsentChoice,
    ConsentKindView, ConsentView, ContextView, CrashProtectionOffView, CursorShape, CursorView,
    DesktopServicesView, EntryStateView, GitAnswer, GitCommit, GitFile, GitOpen, GitOperationView,
    GitPageView, GitQuery, GitRefKind, GitReference, GitSnapshot, GitWorktree, HandoffRequest,
    InstalledAgent, InstalledShell, LAUNCH_TOKEN_VAR, LaunchCwd, LaunchPlace, LaunchSpec,
    LayoutError, LayoutLaunch, LayoutNode, LayoutView, LinkTargetView, LinkView, MAX_INSTALLED,
    MAX_LAYOUT_DEPTH, Modes, MouseEvent, MouseKind, MouseMode, NotificationView, NotifySourceView,
    OccasionView, OverviewRequest, OverviewTab, OverviewTerminal, OverviewView, OverviewWorkspace,
    PaneAction, PaneLayer, PlaceView, PlacedView, ProgressView, ScratchView, ScreenColors,
    ServerMsg, SessionId, SessionView, SplitDir, StatusView, TabContentView, TabId, TabView,
    TermUpdate, TerminalId, TerminalView, UrgencyView, WindowId, WindowModeView, WorkspaceId,
    WorkspaceSummary, WorkspaceTarget, WorkspaceView, needs_user,
};
pub use messages::{
    AgentMessageView, DeliveryView, KindChangeView, KindView, MAX_AGENT_KINDS, MAX_AGENT_MESSAGES,
    MAX_AGENT_PAIRS, MAX_MESSAGE_TEXT, MAX_MESSAGES_PART, MAX_NOT_YET, MAX_RESTART_COMMAND,
    MessagesStateView, MessagesView, PairView, PartyView, UndeliveredView, asks_line,
};
pub use positions::{
    MAX_QUICK_MATCHES, Pos, PosRange, QuickExpressions, QuickMatchView, ScreenView, SpanKind,
};
pub use row::{Color, DecodedCell, EncodedRow, RowBuilder, Run, Style, decode_row, flags};
pub use search::{CaseMode, Direction, PatternKind, SearchFrom, SearchOutcome, SearchQuery};
pub use version::{SUPPORTED_PROTOS, accepts, pick_proto};

/// Protocol version exchanged in `Hello` / `Welcome`. Bumped on every wire
/// change (ADR "feedback-tuned push protocol", Wire evolution); the golden
/// bytes in `tests/golden.rs` catch an unbumped change.
///
/// - 1: the first protocol.
/// - 2: `ServerMsg::WindowClosed`, `ClientMsg::SetRatio`, and live-relative
///   `SelectText` lines.
/// - 3: Attach handshake, tab moves between windows, scratch terminal.
/// - 4: `TermUpdate::epoch` and `scrolled`, and `ClientMsg::SelectTextAbs`.
/// - 5: `ClientMsg::Launch`, `Attach.launch`, `ReopenClosed.rerun`,
///   `SessionView.last_command`.
/// - 6: `CursorShape::Unset`.
/// - 7: workspace list, switching, renaming and moves; per-terminal git context; client prefs; repo offers.
/// - 8: terminal status and agents (`TabView.status`, `TerminalView.status`, `status_msg` and
///   `agent`), `Activity`/`ActivityOutput`, consent, `TerminalNotification`, `MarkSeen`,
///   `SessionView.profile` and `ReopenClosed.launch`.
/// - 9: the Overview (`ServerMsg::Overview`, `SubscribeOverview`, `Preview`, `SetAttention`), workspace-less
///   attaches (`AttachTo::Overview`, `AttachTo::Tray`), raising (`Reveal`, `Raise`, `ShowOverview`,
///   `OpenOverview`, `OverviewRequest`), `WindowFocused` and `DesktopServices`.
/// - 10: key events and text for the server's engine to encode (`Key`, `Text`, `FocusReport`),
///   `SelectRange`, `Span` and `Search` with `ServerMsg::Span` and `SearchResult`, and
///   `TermUpdate::row_starts` and `oldest`. `Paste` is now raw text. `SelectTextAbs`, `epoch` and
///   `scrolled` are retired.
/// - 11: `ServerMsg::NeedsYou`, the count of terminals that need the user.
/// - 12: `SearchVisible` with `ServerMsg::SearchMatches`, and `ScrollTo`.
/// - 13: `ScrollToOffset`, an absolute viewport offset.
/// - 14: `MarkAllSeen`; `Preview` may name the window's own terminal, and a subscribed window's panes
///   count as hidden except its preview (#128).
/// - 15: `PromotePane`.
/// - 16: `EndWorkspace`; servers negotiate (ADR-0029).
/// - 17: a preview may resize its terminal (a release message each way, removed in 26);
///   `WindowModeView::Single`; a launch's handoff (`AttachTo::Handoff`, `ServerMsg::HandedOff`);
///   `RaiseWorkspace`.
/// - 18: `Attach.env` (`ClientEnv`): the launching client's session variables; the server starts the tray
///   helper with the latest window's `session_bus` (#304).
/// - 19: `TerminalView.profile`.
/// - 20: a restored terminal's held command (`TerminalView::held_command`) and `AnswerHeld` (ADR-0034).
/// - 21: `MoveTerminalToNewWindow`.
/// - 22: `LinkAt` with `ServerMsg::Link`, the link under a position.
/// - 23: `AttachTo::NewWorkspace::name`, a new workspace named by the user.
/// - 24: `ClientMsg::Input`, `SelectText` and `SelectTextAbs`, and `TermUpdate::epoch` and `scrolled`, are removed
///   (nothing sent them; `Text`, `Key` and `SelectRange` replace them); `SelectTab` and `MoveTab` name the tab by
///   `TabId` (`MoveTab { tab, to }`) instead of by index; `ClientMsg::Sync` and `ServerMsg::Synced`, a barrier;
///   `OverviewView::truncated`, true when the server's Overview stopped at a cap and left something out;
///   `ConsentView::summary`, the adapter's sentence saying what is added and why (#285). Decoding changed meaning
///   too: the Overview terminal cap drops from 4096 to 1024 and the workspace terminal cap from 2048 to 1024;
///   fields that were unchecked are now capped (tab titles, agent fields, a closed session's title and cwd,
///   `Notice`, versions); an empty activation token is refused.
/// - 25: `ClientMsg::PasteRaw`, a paste that keeps control characters.
/// - 26: the preview's two size-release messages (17) are removed: a preview never resizes its terminal again
///   (#463; until 53). The variants after each are renumbered one lower. `TermUpdate::row_starts` is optional: `None`
///   when they did not change since the session's last update of the terminal, and the client keeps the last set
///   (#468).
/// - 27: an upgrade hands the server to a newer build (ADR-0037): `ServerMsg::Upgrading`, `Relaunch` and
///   `UpgradeAborted`; the Overview lists the terminals the keeper holds for an older build (`OverviewView::older`)
///   and `ClientMsg::EndOlderTerminal` ends one.
/// - 28: Witty mode, app-wide: `ClientMsg::SetWittyMode` and `ServerMsg::WittyMode`.
/// - 29: the Overview's older-build terminals (`OverviewView::older`, `ClientMsg::EndOlderTerminal`) are removed
///   (#515); the variants after it are renumbered one lower.
/// - 30: `SearchQuery::from` is a `SearchFrom`: `Edge` searches from the end of the text the direction starts at.
/// - 31: `ServerMsg::Exiting`: the server tells every window it exits before it closes any (#85).
/// - 32: `AttachTo::Tray::launch_token`: the server's own tray helper says which launch it is (#624).
/// - 33: `OverviewView::crash_protection_off` (`CrashProtectionOffView`): crash protection is off, and why (#442).
/// - 34: `ClientMsg::CloseUnlessRunning` with `ServerMsg::CloseAsks`: the server decides whether a close asks (#173).
///   `ServerMsg::Placed`: a tab that left the window says where it went (#183).
/// - 35: `WorkspaceView::resize_after_return` tells a window which terminals to size again after views coalesce (#702).
/// - 36: Git and terminal tab contents, independent tab caps, `OpenGit`, `GitPage` and
///   private `GitRead`/`GitResult` snapshots and previews.
/// - 37: `GitOpen::Worktree` identifies the Git tab whose worktree list was used.
///   Git snapshots include sidebar refs and submodules. `GitQuery::Reference` selects a tip.
/// - 38: paged Git history, frozen revision checks, file history and blame, object and path
///   selection, comparison controls and explicit editor requests.
/// - 39: workspace window ownership, directory creation and moving workspaces between windows.
/// - 40: Git tab presence in workspace summaries, persistent repository trust, operation
///   preview, confirmation, progress, interaction and recovery. Git snapshots carry
///   ongoing conflict state and receive coalesced change notifications.
/// - 41: history rewriting and recovery, repository settings, tools and media.
/// - 42: selected stashes, patch export, ignore proposals and checked worktree folders.
/// - 43: workspace tabs carry the focused directory and whether their title was renamed.
/// - 44: the server notifies the window when a retained Git snapshot expires.
/// - 45: installed agents and shells (`Installed`, `RescanInstalled`, `AttachTo::Profiles`).
/// - 46: Git tag details and reviewed fast-forwards for inactive branches.
/// - 47: workspace summaries include the explicitly chosen directory.
/// - 48: File Browser targets and the dedicated repository tree page.
/// - 49: Private Git hosting queries and results (`ClientMsg::Hosting`, `ServerMsg::HostingResult`).
/// - 50: detected agents carry the adapter's optional tab icon (`AgentView.icon`).
/// - 51: File Tree requests and replies carry the directory sort order.
/// - 52: Git snapshots include the default branches recorded by remote-tracking HEADs.
/// - 53: `ClientMsg::Resize` applies from a window that previews the terminal, an empty window's included; the last
///   resize the server received wins (no new message).
/// - 54: missing upstreams, folder deletions and repository fetch preferences.
/// - 55: reviewed Trash action for a standalone nested repository.
/// - 56: `ClientMsg::Resize` includes the measured physical cell size. `TermUpdate` can carry visible images.
/// - 57: pane layers, swaps, broadcasts and reviewed layout launches. The terminal view now carries the
///   folder in both the workspace and Overview.
/// - 58: palette snapshots, styled underlines, desktop theme and clipboard questions, writes and answers.
/// - 59: shell navigation, dropping paths in a local pane, quick selection and terminal progress.
/// - 60: indexed terminal images and PNG payloads with a zlib wrapper.
/// - 61: image snapshots include optional playback state and frame operations.
/// - 62: `ServerMsg::ClipboardWrite::request` is optional: `None` for a write the settings allow without a question.
/// - 63: `Style::flags` carries overline (SGR 53) in bit 11.
/// - 64: workspace summaries count the terminals that need the user.
/// - 65: `TermUpdate::failed_rows` and `SpanKind::PreviousFailed` (#115).
/// - 66: messages between agents: `SubscribeMessages` with `ServerMsg::AgentMessages`, `SetPairStopped`,
///   `DiscardMessage`, `SetTerminalMessages`, `SetAgentMessages` with `KindView::change`, and `AgentView::messages`.
///   Consent for them: `ConsentView::kind`, `ConsentView::file_exists`, `Consent::about` and `ServerMsg::ConsentWithdrawn`.
/// - 67: every terminal view carries its title, in place of the Overview terminal's own title and the tab's folder.
/// - 68: a terminal view can carry the place its front program works in, an ssh host or a database (#806).
/// - 69: `UndeliveredView::AgentExited` and `Unanswered`: why a message held for a question failed (#817).
pub const PROTO_VERSION: u32 = 69;
