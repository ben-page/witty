//! Client and server messages, and the view types they carry.
//!
//! Ids and [`SplitDir`] mirror the `witty-core` types so serde never enters the core crate;
//! `From` conversions exist both ways. Both peers are built from this workspace, so the types are exhaustive: a
//! match on a wire enum names every variant, and a new variant is a compile error wherever one is matched.

mod agent_messages;
mod client;
mod git;
mod ids;
mod launch;
mod layout;
mod server;
mod term;
mod views;

pub use agent_messages::{
    AgentMessageView, DeliveryView, KindChangeView, KindView, MAX_AGENT_KINDS, MAX_AGENT_MESSAGES,
    MAX_AGENT_PAIRS, MAX_MESSAGE_TEXT, MAX_MESSAGES_PART, MAX_NOT_YET, MAX_RESTART_COMMAND,
    MessagesStateView, MessagesView, PairView, PartyView, UndeliveredView, asks_line,
};
pub use client::{BroadcastChoice, BroadcastInput, ClientMsg, LayoutLaunch, PaneAction, PaneLayer};
pub use git::{
    GitAnswer, GitCommit, GitFile, GitOpen, GitOperationView, GitPageView, GitQuery, GitRefKind,
    GitReference, GitSnapshot, GitWorktree, TabContentView,
};
pub use ids::{SessionId, TabId, TerminalId, WindowId, WorkspaceId};
pub use launch::{
    AttachTo, ClientEnv, HandoffRequest, LAUNCH_TOKEN_VAR, LaunchCwd, LaunchPlace, LaunchSpec,
    OverviewRequest,
};
pub use layout::{LayoutError, LayoutNode, LayoutView, MAX_LAYOUT_DEPTH, SplitDir};
pub use server::{InstalledAgent, InstalledShell, MAX_INSTALLED, ServerMsg};
pub use term::{
    CursorShape, CursorView, Modes, MouseEvent, MouseKind, MouseMode, ScreenColors, TermUpdate,
};
pub use views::{
    ActivityEntryView, AgentView, AttentionView, BranchView, ClientPrefs, CloseTarget,
    ConsentAbout, ConsentChoice, ConsentKindView, ConsentView, ContextView, CrashProtectionOffView,
    DesktopServicesView, EntryStateView, LinkTargetView, LinkView, NotificationView,
    NotifySourceView, OccasionView, OverviewTab, OverviewTerminal, OverviewView, OverviewWorkspace,
    PlaceView, PlacedView, ProgressView, ScratchView, SessionView, StatusView, TabView,
    TerminalView, UrgencyView, WindowModeView, WorkspaceSummary, WorkspaceTarget, WorkspaceView,
    needs_user,
};
