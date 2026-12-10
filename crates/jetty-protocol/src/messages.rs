//! Client and server messages, and the view types they carry.
//!
//! Ids and [`SplitDir`] mirror the `jetty-core` types so serde never enters the core crate;
//! `From` conversions exist both ways. All public enums and structs are `#[non_exhaustive]`:
//! match enums with a `_` arm, and build structs with `Default` plus field assignment.

mod client;
mod ids;
mod launch;
mod layout;
mod server;
mod term;
mod views;

pub use client::ClientMsg;
pub use ids::{SessionId, TabId, TerminalId, WindowId, WorkspaceId};
pub use launch::{
    AttachTo, ClientEnv, HandoffRequest, LaunchCwd, LaunchPlace, LaunchSpec, OverviewRequest,
};
pub use layout::{LayoutError, LayoutNode, LayoutView, MAX_LAYOUT_DEPTH, SplitDir};
pub use server::ServerMsg;
pub use term::{CursorShape, CursorView, Modes, MouseEvent, MouseKind, MouseMode, TermUpdate};
pub use views::{
    ActivityEntryView, AgentView, AttentionView, BranchView, ClientPrefs, ConsentChoice,
    ConsentView, ContextView, DesktopServicesView, EntryStateView, LinkTargetView, LinkView,
    NotificationView, NotifySourceView, OccasionView, OverviewTab, OverviewTerminal, OverviewView,
    OverviewWorkspace, ScratchView, SessionView, StatusView, TabView, TerminalView, UrgencyView,
    WindowModeView, WorkspaceSummary, WorkspaceTarget, WorkspaceView,
};
