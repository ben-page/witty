//! The control socket: how the MCP servers and waiting hooks of the agents in Witty's terminals list, message
//! and wait for each other (ADR-0022).
//!
//! JSON lines both ways: one [`ControlRequest`] or [`ControlReply`] each. The clients live as long as their
//! agent and outlive upgrades, so an old client meets a new server and the reverse: fields are only ever added,
//! each with a default, and unknown ones are ignored. The [`ControlListener`] serves the socket and hands every
//! request to a [`ControlSink`]; the [`ControlClient`] is the other end.

use std::path::{Path, PathBuf};

mod client;
mod connection;
mod listener;
mod wire;

pub use client::{ControlClient, ControlCloser};
pub use connection::{Ancestor, Ancestors, ConnectionId, ControlCall, ControlSink};
pub use listener::{ControlListenError, ControlListener};
pub use wire::{AgentRow, Caller, ControlReply, ControlRequest, MessageRow};

/// The control socket's file name.
pub const CONTROL_SOCKET: &str = "control.sock";

/// The control socket's path: in the folder of the hook socket, whose path terminals have in their environment.
#[must_use]
pub fn control_socket_beside(hook_socket: &Path) -> PathBuf {
    hook_socket.with_file_name(CONTROL_SOCKET)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_control_socket_is_beside_the_hook_socket() {
        assert_eq!(
            control_socket_beside(Path::new("/run/user/1000/witty/hooks.sock")),
            Path::new("/run/user/1000/witty/control.sock")
        );
    }
}
