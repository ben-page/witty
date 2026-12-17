//! What a new window shows: the type the shell opens windows with and the
//! Overview's actions name, below both.

use witty_protocol::{OverviewRequest, TerminalId, WireName, WorkspaceId};

/// What a new window shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WindowTarget {
    /// This detached workspace (Move Tab to New Window, a tab dropped
    /// outside every window).
    Workspace(WorkspaceId),
    /// A new workspace with one tab started in `cwd_from`'s folder (New
    /// Window, New Workspace in window mode); `None` or unknown: the default
    /// folder.
    NewWorkspace {
        /// The terminal whose folder the tab starts in.
        cwd_from: Option<TerminalId>,
        /// The profile the first tab runs (New Tab with
        /// `new_terminal = "window"`); `None`: the default profile.
        profile: Option<String>,
        /// The name the user gave the workspace (New Workspace); `None`: a
        /// generated name.
        name: Option<WireName>,
    },
    /// A window with no workspace showing only the Overview, opened for
    /// `request` (the server's `OpenOverview`: no window to show it in).
    Overview {
        /// What the Overview opens for.
        request: OverviewRequest,
    },
}
