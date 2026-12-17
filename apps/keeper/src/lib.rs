//! The keeper, `witty-keeper`: the per-user process that starts every server, holds a copy of each terminal's PTY
//! master and a handle on its program, reaps orphans and restarts a crashed server (ADR-0037). `main.rs` is the
//! composition only: the lock, the log, the session, the subreaper, the socket and the threads.
//!
//! - [`Table`] (`table`): the servers and the terminals held, the upgrade in progress, and what to do when a
//!   process ends. Pure.
//! - [`Keeper`] (`keeper`): the main thread's state machine over the table and the connections. Behind its seams
//!   ([`Hold`], [`Processes`], each connection's [`Link`], an upgrade's socketpair, and `now` given to each
//!   handler), it makes no OS call, so it is unit-tested.
//! - `conn`: the accept thread and each connection's reader and writer threads.
//! - `os`: the OS side of the seams ([`Held`], [`OsProcesses`]).
//!
//! Depends on `witty-protocol` (the keeper's messages) and `witty-platform` (sockets and processes). It never
//! depends on `witty-server`: the keeper is frozen and tiny, and a server build must not be pulled into it.

mod conn;
mod keeper;
mod os;
mod table;

pub use conn::{Event, HELLO_WAIT, Link, Out, accept_loop};
pub use keeper::{
    DECIDE_WAIT, Flow, Hold, IDLE_GRACE, Keeper, Processes, TAKEOVER_BOUND, UNCONNECTED_WAIT,
};
pub use os::{Held, OsProcesses, open_append};
pub use table::{
    Closed, Decision, Exited, MAX_ENDED, MAX_RESTARTS, OrphanExit, RESTART_WINDOW, ServerEnd,
    ServerId, Table, TakeoverEnd, TakeoverError,
};

use witty_protocol::keeper::{Role, ToKeeper};

/// Whether a connection that said `Hello { role }` may send `msg`. A starter may only start a server; a server may
/// register, close, take and end terminals, say what it speaks and ask for and report an upgrade; either may list
/// the terminals and the servers. A second `Hello` is never allowed. A starter waits for its upgrade's end
/// (`TakeOverDone`) without asking anything.
#[must_use]
pub fn allows(role: Role, msg: &ToKeeper) -> bool {
    match msg {
        ToKeeper::Hello { .. } => false,
        ToKeeper::StartServer { .. } | ToKeeper::StartServerEnv { .. } => role == Role::Starter,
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
    use witty_protocol::TerminalId;
    use witty_protocol::keeper::KEEPER_PROTO;

    #[test]
    fn each_role_may_send_only_its_own_messages() {
        let start = ToKeeper::StartServer {
            exe: b"/bin/true".to_vec(),
            args: vec![],
            env: vec![],
            log: b"/dev/null".to_vec(),
        };
        let start_env = ToKeeper::StartServerEnv {
            exe: b"/bin/true".to_vec(),
            args: vec![],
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
        let info = ToKeeper::ServerInfo {
            takeover_proto: 1,
            build: String::new(),
        };
        let take_over = ToKeeper::TakeOver { client: vec![] };
        let take = ToKeeper::TakeTerminals { from: 1 };
        let end = ToKeeper::End {
            server: 1,
            terminal: TerminalId(1),
        };
        let result = ToKeeper::TakeOverResult {
            ok: true,
            text: String::new(),
        };
        for (msg, starter, server) in [
            (&start, true, false),
            (&start_env, true, false),
            (&register, false, true),
            (&close, false, true),
            (&ToKeeper::TakeOrphans, false, true),
            (&ToKeeper::List, true, true),
            (&hello, false, false),
            (&info, false, true),
            (&take_over, false, true),
            (&take, false, true),
            (&ToKeeper::ListServers, true, true),
            (&end, false, true),
            (&result, false, true),
        ] {
            assert_eq!(allows(Role::Starter, msg), starter, "starter: {msg:?}");
            assert_eq!(allows(Role::Server, msg), server, "server: {msg:?}");
        }
    }
}
