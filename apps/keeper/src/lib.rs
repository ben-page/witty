//! The decisions of `jetty-keeper`, the per-user process that starts every server, holds a copy of each terminal's
//! PTY master and a handle on its program, reaps orphans and restarts a crashed server (ADR-0037). The table and
//! the role rules live here, free of OS calls, so they are unit-tested; `main.rs` is the wiring (sockets, signals,
//! threads, processes).
//!
//! Depends only on `jetty-protocol` (the keeper's messages). It never depends on `jetty-server`: the keeper is
//! frozen and tiny, and a server build must not be pulled into it.

mod table;

pub use table::{Decision, MAX_RESTARTS, RESTART_WINDOW, Table};

use jetty_protocol::keeper::{Role, ToKeeper};

/// Whether a connection that said `Hello { role }` may send `msg`. A starter may only start a server; a server may
/// register, close and take terminals; either may list them. A second `Hello` is never allowed.
#[must_use]
pub fn allows(role: Role, msg: &ToKeeper) -> bool {
    match msg {
        ToKeeper::Hello { .. } => false,
        ToKeeper::StartServer { .. } => role == Role::Starter,
        ToKeeper::Register { .. } | ToKeeper::Close { .. } | ToKeeper::TakeOrphans => {
            role == Role::Server
        }
        ToKeeper::List => true,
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
