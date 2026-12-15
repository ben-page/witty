//! Children's exits. A server's exit is decided (restart, wait or exit) only once every message it sent before
//! dying has been handled: its connections' end (`Gone`) follows every packet it sent, so the decision waits for
//! them. A `Register` read after the server was reaped is applied as any other and becomes an orphan at the
//! decision; its descriptors may be the program's last copy of its master.

use std::time::{Duration, Instant};

use jetty_platform::ChildExit;
use jetty_protocol::keeper::{FromKeeper, SERVER_HANDED_OVER};

use super::{Flow, Hold, Keeper, Processes};
use crate::{Decision, OrphanExit, ServerEnd, Table};

/// How long a reaped server that never had a connection accepted is given for one it made before dying (still in
/// the listener's queue) to be accepted. Short: it delays the restart of a server that crashed as it started.
pub const UNCONNECTED_WAIT: Duration = Duration::from_millis(500);

/// The most a reaped server's exit waits for its connections to end. They end once the process is gone, unless a
/// copy of its socket outlives it: past this, the exit is decided anyway.
pub const DECIDE_WAIT: Duration = Duration::from_secs(2);

/// A server reaped whose exit is not decided yet.
#[derive(Debug, Clone, Copy)]
pub(super) struct Reaped {
    /// When it was reaped.
    at: Instant,
    /// How it ended, by its exit code.
    end: ServerEnd,
}

impl<H: Hold, P: Processes> Keeper<H, P> {
    /// Reaps every child that has exited (never waiting) and acts on each, at `now`.
    pub fn reap(&mut self, now: Instant) -> Flow {
        loop {
            match self.procs.reap() {
                Ok(Some((pid, exit))) => {
                    if self.on_exit(pid, exit, now) == Flow::Exit {
                        return Flow::Exit;
                    }
                }
                Ok(None) => return Flow::Go,
                Err(e) => {
                    tracing::error!(error = %e, "reaping failed");
                    return Flow::Go;
                }
            }
        }
    }

    fn on_exit(&mut self, pid: u32, exit: ChildExit, now: Instant) -> Flow {
        let code = match exit {
            ChildExit::Code(code) => Some(code),
            ChildExit::Signal(_) => None,
        };
        if !self.table.is_server(pid) {
            match self.table.orphan_exited(pid, code) {
                OrphanExit::Tell { server, terminal } => {
                    if let Some(&conn) = self.server_conns.get(&server) {
                        self.send(conn, FromKeeper::Exited { terminal, code });
                    } else {
                        tracing::info!(
                            terminal = terminal.0,
                            ?exit,
                            "an orphan exited; its server is not connected"
                        );
                    }
                }
                OrphanExit::Kept(terminal) => tracing::info!(
                    terminal = terminal.0,
                    ?exit,
                    "an orphan no running server owns exited; its exit is kept for the next server"
                ),
                OrphanExit::Unknown => {
                    tracing::info!(pid, ?exit, "reaped an orphan no server is told about");
                }
            }
            return self.exit_if_empty();
        }
        tracing::info!(pid, ?exit, "a server exited");
        if let Some(conn) = self.starters.remove(&pid) {
            self.send(conn, FromKeeper::ServerExited { code });
        }
        let end = match exit {
            ChildExit::Code(0) => ServerEnd::Clean,
            ChildExit::Code(SERVER_HANDED_OVER) => ServerEnd::HandedOver,
            ChildExit::Code(_) | ChildExit::Signal(_) => ServerEnd::Crashed,
        };
        self.reaped.insert(pid, Reaped { at: now, end });
        self.decide_due(now)
    }

    /// When the next reaped server's exit is due to be decided at the latest: its wait runs out.
    pub(super) fn next_decision(&self) -> Option<Instant> {
        self.reaped
            .iter()
            .map(|(pid, r)| r.at + self.wait_for(*pid))
            .min()
    }

    /// How long reaped server `pid`'s exit may wait: for its connections to end, or for a first one to be
    /// accepted.
    fn wait_for(&self, pid: u32) -> Duration {
        if self.connected.contains(&pid) {
            DECIDE_WAIT
        } else {
            UNCONNECTED_WAIT
        }
    }

    /// Decides, at `now`, the exit of every reaped server that is due: each of its connections accepted has
    /// ended and it had one, or its wait has run out.
    pub fn decide_due(&mut self, now: Instant) -> Flow {
        let mut due: Vec<(u32, ServerEnd)> = self
            .reaped
            .iter()
            .filter(|&(&pid, r)| {
                let open = self.open.values().any(|&p| p == pid);
                let ended = !open && self.connected.contains(&pid);
                ended || now >= r.at + self.wait_for(pid)
            })
            .map(|(&pid, r)| (pid, r.end))
            .collect();
        due.sort_unstable_by_key(|&(pid, _)| pid);
        for (pid, end) in due {
            self.reaped.remove(&pid);
            if self.open.values().any(|&p| p == pid) {
                tracing::warn!(
                    pid,
                    "a reaped server's connection is still open; deciding its exit anyway"
                );
            }
            if self.decide(pid, end, now) == Flow::Exit {
                return Flow::Exit;
            }
        }
        Flow::Go
    }

    /// Decides reaped server `pid`'s exit (ended as `end`) at `now`, and acts on it. The new server of an upgrade
    /// in progress exiting ends the upgrade (the old server keeps everything), and its starter is told.
    fn decide(&mut self, pid: u32, end: ServerEnd, now: Instant) -> Flow {
        self.server_conns.remove(&pid);
        self.connected.remove(&pid);
        let was_new = self.table.takeover().map(|(_, new)| new) == Some(pid);
        let decision = decide_server_exit(&mut self.table, &self.term, pid, end, now);
        if was_new {
            tracing::warn!(
                server = pid,
                "the new server exited mid-upgrade; the upgrade failed"
            );
            self.takeover_done(false, super::upgrade::NEW_EXITED.into());
        }
        match decision {
            Decision::Restart {
                exe,
                args,
                env,
                log,
            } => {
                match self.procs.spawn(&exe, &args, &env, &log) {
                    Ok(new) => {
                        tracing::warn!(
                            exited = pid,
                            pid = new,
                            "restarted the server: it left terminals"
                        );
                        self.table.server_started(new, exe, args, env, log);
                    }
                    Err(e) => {
                        tracing::error!(error = %e, "the server did not restart; its terminals stay held");
                    }
                }
                Flow::Go
            }
            Decision::Wait => {
                tracing::info!("no restart; what is held stays held");
                Flow::Go
            }
            // Unless a program ended is still to be killed.
            Decision::Exit => self.exit_if_empty(),
        }
    }
}

/// Server `pid` has exited (as `end` says) at `now`: what to do. A `SIGTERM` waiting on `term` is applied first:
/// `select!` picks among ready arms at random, so at logout the server's exit may be handled before the keeper's own
/// `SIGTERM`, and that server must not be restarted. A clean exit lets go of what the server still owned, and is
/// never restarted; after a handover or a crash it stays held, unless restarts are stopped and no server is left.
/// Orphans whose program has exited are dropped, their ends kept for the next server ([`Table::server_exited`]).
pub(super) fn decide_server_exit<H: Hold>(
    table: &mut Table<H>,
    term: &crossbeam_channel::Receiver<()>,
    pid: u32,
    end: ServerEnd,
    now: Instant,
) -> Decision {
    if term.try_recv().is_ok() {
        tracing::info!("SIGTERM: a server that exits from now on is not restarted");
        table.stop_restarts();
    }
    let exited = table.server_exited(pid, now, H::has_exited, end);
    match exited.let_go {
        Some(let_go) => tracing::info!(
            server = pid,
            terminals = let_go,
            "a clean exit: not restarted, and the terminals it still owned are let go"
        ),
        None if end == ServerEnd::HandedOver => {
            tracing::info!(server = pid, "it had handed over to a newer build's server");
        }
        None => {}
    }
    exited.decision
}
