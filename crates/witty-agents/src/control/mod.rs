//! The control socket: how the MCP servers and waiting hooks of the agents in Witty's terminals list, message
//! and wait for each other (ADR-0022).
//!
//! JSON lines both ways: one [`ControlRequest`] or [`ControlReply`] each. A client connects for each request. The
//! [`ControlListener`] serves the socket and hands every request to a [`ControlSink`]; the [`ControlClient`] is the
//! other end.
//!
//! # Old and new builds
//!
//! The clients live as long as their agent and outlive upgrades, so an old client meets a new server and the reverse:
//! - Fields are only ever added, each with a default, and unknown ones are ignored.
//! - An old server refuses a new request with `unknown_op`.
//! - An old client cannot read a new kind of reply: [`ControlClient::recv`] fails with `InvalidData`. So a new kind may
//!   only answer a request, or a field of one, that an old client never sends.
//! - A waiter that gets `InvalidData` all the same ends quietly, as it does for [`ControlReply::Replaced`]. It must not
//!   connect again, or it would get the same reply at once, over and over. Its agent's next turn starts a waiter of the
//!   installed build.
//!
//! # Sending again
//!
//! A client may send a request again after a failed connect, or an error for which [`ControlReply::is_not_taken`] is true.
//! After any other end without a reply it may have been carried out, so a message must not be sent again then. `List`
//! and `Wait` change nothing and can always be repeated.

use std::path::{Path, PathBuf};

mod client;
mod connection;
mod listener;
mod wire;

pub use client::{ControlClient, ControlCloser};
pub use connection::{
    Ancestor, Ancestors, ConnectionClosed, ConnectionId, ControlCall, ControlSink, ReplySender,
    agent_among,
};
pub use listener::{ControlListenError, ControlListener};
pub use wire::{AgentRow, Caller, ControlReply, ControlRequest, MessageRow, NOT_SHOWN};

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
