//! What a client asks to attach to or launch.

use crate::{
    MAX_AGENT_ID, MAX_ARG, MAX_ARGS, MAX_ENV, SplitDir, TerminalId, WireName, WirePath, WireText,
    WireToken, WireVec, WorkspaceId,
};
use serde::{Deserialize, Serialize};

/// The environment variable the server sets on the tray helper it launches: the launch token the helper sends back in
/// [`AttachTo::Tray`].
pub const LAUNCH_TOKEN_VAR: &str = "WITTY_TRAY_LAUNCH_TOKEN";

/// Which workspace a new connection's window shows. Later variants (the
/// switcher, the Overview) append.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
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
        name: Option<WireName>,
    },
    /// A window with no workspace yet, showing only the Overview. Only `Attach` takes it. The window then picks a
    /// workspace with `SwitchWorkspace`.
    Overview,
    /// The tray helper: no window, no workspace; it receives the Overview and raises. Only `Attach` takes it.
    Tray {
        /// The token the server put in the helper's environment ([`LAUNCH_TOKEN_VAR`]) when it launched it: which
        /// launch this connection is. `None` from a tray started by hand.
        launch_token: Option<WireToken>,
    },
    /// A launch in single window mode (ADR-0031): the server carries out `request` in the window used most recently,
    /// unless that one said another mode, raises it with `activation_token`, and answers
    /// [`ServerMsg::HandedOff`](crate::ServerMsg::HandedOff). A workspace a window shows has that window raised,
    /// whatever its mode. With no such window, this connection attaches as [`HandoffRequest::attach_to`] says. Only
    /// `Attach` takes it.
    Handoff {
        /// What the launch asks for.
        request: HandoffRequest,
        /// The desktop activation token the launch was started with, for the raise.
        activation_token: Option<WireToken>,
    },
    /// Read the installed profiles before resolving a launch. The only reply after
    /// the handshake is [`ServerMsg::Installed`](crate::ServerMsg::Installed), then the connection closes.
    Profiles,
}

/// What a launch in single window mode hands to the window used most recently ([`AttachTo::Handoff`]).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum HandoffRequest {
    /// Only raise it (a plain `witty`).
    #[default]
    Raise,
    /// Switch it to a new workspace (`witty --new-workspace`), its tab started in `cwd_from`'s
    /// folder.
    NewWorkspace {
        /// As for [`AttachTo::NewWorkspace`].
        cwd_from: Option<TerminalId>,
    },
    /// Switch it to this workspace (`witty --attach-workspace`).
    Workspace(WorkspaceId),
}

impl HandoffRequest {
    /// The attach this request makes when no window carries it out: `Default`, `NewWorkspace` or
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
pub enum OverviewRequest {
    /// Just show it.
    #[default]
    Show,
    /// Show it with the "quit Witty" confirmation raised.
    ConfirmQuitAll,
}

/// Where a launched terminal starts.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub enum LaunchCwd {
    /// The server's default folder.
    #[default]
    Default,
    /// The working directory of this terminal (it may belong to another
    /// window; only its folder is read). Unknown: the default folder.
    FromTerminal(TerminalId),
    /// This absolute path, already resolved by the client.
    Path(WirePath),
}

/// The launching client's session variables (ADR-0030's list), each `None` when the client has none. The server starts
/// the tray helper with the latest window's `session_bus`; applying the rest to shells is #294. A value is at most
/// [`MAX_ARG`] bytes; `validate_client_msg` refuses an empty one or one holding NUL.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct ClientEnv {
    /// `DISPLAY`.
    pub display: Option<WireText<MAX_ARG>>,
    /// `WAYLAND_DISPLAY`.
    pub wayland_display: Option<WireText<MAX_ARG>>,
    /// `SSH_AUTH_SOCK`.
    pub ssh_auth_sock: Option<WireText<MAX_ARG>>,
    /// `DBUS_SESSION_BUS_ADDRESS`: the D-Bus session bus the tray helper connects to.
    pub session_bus: Option<WireText<MAX_ARG>>,
}

/// What to start: a profile resolved by the client, sent as plain data. Its texts and lists refuse over their caps;
/// `validate_client_msg` refuses NUL in any of them and an empty or `=`-holding environment key.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct LaunchSpec {
    /// Profile name (empty for none): kept with the terminal, and named in the notice when its command fails right
    /// after starting.
    pub profile: WireName,
    /// Program and arguments; empty means the user's shell.
    pub command: WireVec<WireText<MAX_ARG>, MAX_ARGS>,
    /// Where it starts.
    pub cwd: LaunchCwd,
    /// Extra environment variables, applied in order.
    pub env: WireVec<(WireText<MAX_ARG>, WireText<MAX_ARG>), MAX_ENV>,
    /// Whether to inject shell integration when the program is a shell.
    pub shell_integration: bool,
    /// Opaque agent id when the profile hosts an agent.
    pub agent: Option<WireText<MAX_AGENT_ID>>,
}

/// Where a launched terminal goes.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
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
