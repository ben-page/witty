//! The keeper, `jetty-keeper`: the per-user process that starts every server, holds a copy of each terminal's PTY
//! master and a handle on its program, reaps orphans and restarts a crashed server (ADR-0037). `main.rs` is the
//! composition only: the lock, the log, the session, the subreaper, the socket and the threads.
//!
//! - [`Table`] (`table`): the servers and the terminals held, and what to do when a process ends. Pure.
//! - [`Keeper`] (`keeper`): the main thread's state machine over the table and the connections. Behind its seams
//!   ([`Hold`], [`Processes`], each connection's [`Link`], and `now` given to each handler), it makes no OS call,
//!   so it is unit-tested.
//! - `conn`: the accept thread and each connection's reader and writer threads.
//! - `os`: the OS side of the seams ([`Held`], [`OsProcesses`]).
//!
//! Depends on `jetty-protocol` (the keeper's messages) and `jetty-platform` (sockets and processes). It never
//! depends on `jetty-server`: the keeper is frozen and tiny, and a server build must not be pulled into it.

mod conn;
mod keeper;
mod os;
mod table;

pub use conn::{Event, HELLO_WAIT, Link, Out, accept_loop};
pub use keeper::{DECIDE_WAIT, Flow, Hold, IDLE_GRACE, Keeper, Processes, UNCONNECTED_WAIT};
pub use os::{Held, OsProcesses, open_append};
pub use table::{Decision, MAX_RESTARTS, RESTART_WINDOW, Table};

use jetty_protocol::keeper::{Role, ToKeeper};

/// Whether a connection that said `Hello { role }` may send `msg`. A starter may only start a server; a server may
/// register, close and take terminals; either may list them. A second `Hello` is never allowed.
#[must_use]
pub fn allows(role: Role, msg: &ToKeeper) -> bool {
    match msg {
        ToKeeper::Hello { .. } => false,
        ToKeeper::StartServer { .. } => role == Role::Starter,
        ToKeeper::Register { .. }
        | ToKeeper::Close { .. }
        | ToKeeper::TakeOrphans
        | ToKeeper::ServerInfo { .. }
        | ToKeeper::TakeOver { .. }
        | ToKeeper::TakeTerminals { .. }
        | ToKeeper::End { .. }
        | ToKeeper::TakeOverResult { .. } => role == Role::Server,
        ToKeeper::List | ToKeeper::ListServers => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jetty_protocol::TerminalId;
    use jetty_protocol::keeper::KEEPER_PROTO;

    #[test]
    fn each_role_may_send_only_its_own_messages() {
        let start = ToKeeper::StartServer {
            exe: b"/bin/true".to_vec(),
            args: vec![],
            env: vec![],
            log: b"/dev/null".to_vec(),
        };
        let register = ToKeeper::Register {
            terminal: TerminalId(1),
            pid: 2,
        };
        let close = ToKeeper::Close {
            terminal: TerminalId(1),
        };
        let hello = ToKeeper::Hello {
            proto: KEEPER_PROTO,
            role: Role::Server,
        };
        for (msg, starter, server) in [
            (&start, true, false),
            (&register, false, true),
            (&close, false, true),
            (&ToKeeper::TakeOrphans, false, true),
            (&ToKeeper::List, true, true),
            (&hello, false, false),
        ] {
            assert_eq!(allows(Role::Starter, msg), starter, "starter: {msg:?}");
            assert_eq!(allows(Role::Server, msg), server, "server: {msg:?}");
        }
    }
}
