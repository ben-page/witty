//! What a client asks to attach to or launch.

use crate::{SplitDir, TerminalId, WorkspaceId};
use serde::{Deserialize, Serialize};

/// Which workspace a new connection's window shows. Later variants (the
/// switcher, the Overview) append.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum AttachTo {
    /// The most recently detached workspace, else a new one.
    #[default]
    Default,
    /// This workspace, if it exists and is detached.
    Workspace(WorkspaceId),
    /// A new workspace with one tab (New Window, New Workspace); never a
    /// detached one.
    NewWorkspace {
        /// The tab starts in this terminal's folder (it may belong to
        /// another window; only its folder is read). `None` or unknown: the
        /// default folder.
        cwd_from: Option<TerminalId>,
        /// The name the user gave it, taken as a rename takes one (trimmed
        /// and cut; it is then never named after its repo). `None` or blank:
        /// a generated name.
        name: Option<String>,
    },
    /// A window with no workspace yet, showing only the Overview. Only `Attach` takes it. The window then picks a
    /// workspace with `SwitchWorkspace`.
    Overview,
    /// The tray helper: no window, no workspace; it receives the Overview and raises. Only `Attach` takes it.
    Tray,
    /// A launch in single window mode (ADR-0031): with a window connected, the server carries out `request` in the
    /// window used most recently, raises it with `activation_token`, and answers [`ServerMsg::HandedOff`](crate::ServerMsg::HandedOff); with none,
    /// this connection attaches as [`HandoffRequest::attach_to`] says. Only `Attach` takes it.
    Handoff {
        /// What the launch asks for.
        request: HandoffRequest,
        /// The desktop activation token the launch was started with (at most 256 bytes of
        /// printable ASCII), for the raise.
        activation_token: Option<String>,
    },
}

/// What a launch in single window mode hands to the window used most recently ([`AttachTo::Handoff`]).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum HandoffRequest {
    /// Only raise it (a plain `jetty`).
    #[default]
    Raise,
    /// Switch it to a new workspace (`jetty --new-workspace`), its tab started in `cwd_from`'s
    /// folder.
    NewWorkspace {
        /// As for [`AttachTo::NewWorkspace`].
        cwd_from: Option<TerminalId>,
    },
    /// Switch it to this workspace (`jetty --attach-workspace`).
    Workspace(WorkspaceId),
}

impl HandoffRequest {
    /// The attach this request makes when no window is connected: `Default`, `NewWorkspace` or
    /// `Workspace`, as the same launch outside single window mode.
    #[must_use]
    pub fn attach_to(self) -> AttachTo {
        match self {
            Self::Raise => AttachTo::Default,
            Self::NewWorkspace { cwd_from } => AttachTo::NewWorkspace {
                cwd_from,
                name: None,
            },
            Self::Workspace(id) => AttachTo::Workspace(id),
        }
    }
}

/// What the Overview is opened for.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum OverviewRequest {
    /// Just show it.
    #[default]
    Show,
    /// Show it with the "quit Jetty" confirmation raised.
    ConfirmQuitAll,
}

/// Where a launched terminal starts.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum LaunchCwd {
    /// The server's default folder.
    #[default]
    Default,
    /// The working directory of this terminal (it may belong to another
    /// window; only its folder is read). Unknown: the default folder.
    FromTerminal(TerminalId),
    /// This absolute path, already resolved by the client.
    Path(String),
}

/// The launching client's session variables (ADR-0030's list), each `None` when the client has none. The server starts
/// the tray helper with the latest window's `session_bus`; applying the rest to shells is #294.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct ClientEnv {
    /// `DISPLAY`.
    pub display: Option<String>,
    /// `WAYLAND_DISPLAY`.
    pub wayland_display: Option<String>,
    /// `SSH_AUTH_SOCK`.
    pub ssh_auth_sock: Option<String>,
    /// `DBUS_SESSION_BUS_ADDRESS`: the D-Bus session bus the tray helper connects to.
    pub session_bus: Option<String>,
}

/// What to start: a profile resolved by the client, sent as plain data.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct LaunchSpec {
    /// Profile name (at most 256 chars; empty for none): kept with the
    /// terminal, and named in the notice when its command fails right after
    /// starting.
    pub profile: String,
    /// Program and arguments; empty means the user's shell.
    pub command: Vec<String>,
    /// Where it starts.
    pub cwd: LaunchCwd,
    /// Extra environment variables, applied in order.
    pub env: Vec<(String, String)>,
    /// Whether to inject shell integration when the program is a shell.
    pub shell_integration: bool,
    /// Opaque agent id (at most 64 bytes) when the profile hosts an agent.
    pub agent: Option<String>,
}

/// Where a launched terminal goes.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum LaunchPlace {
    /// A new tab.
    #[default]
    NewTab,
    /// A split of an existing terminal.
    Split {
        /// Terminal to split.
        term: TerminalId,
        /// Split direction.
        dir: SplitDir,
    },
}
