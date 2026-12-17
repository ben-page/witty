//! Children's exits. A server's exit is decided (restart, wait or exit) only once every message it sent before
//! dying has been handled: its connections' end (`Gone`) follows every packet it sent, so the decision waits for
//! them. A `Register` read after the server was reaped is applied as any other and becomes an orphan at the
//! decision; its descriptors may be the program's last copy of its master.

use std::time::{Duration, Instant};

use witty_platform::ChildExit;
use witty_protocol::keeper::{FromKeeper, SERVER_HANDED_OVER};

use super::{Flow, Hold, Keeper, Outbox, Processes};
use crate::{Decision, OrphanExit, ServerEnd, ServerId, Table};

/// How long a reaped server that never had a connection accepted is given for one it made before dying (still in
/// the listener's queue) to be accepted. Short: it delays the restart of a server that crashed as it started.
pub const UNCONNECTED_WAIT: Duration = Duration::from_millis(500);

/// The most a reaped server's exit waits for its connections to end. They end once the process is gone, unless a
/// copy of its socket outlives it: past this, the exit is decided anyway.
pub const DECIDE_WAIT: Duration = Duration::from_secs(2);

/// A server reaped whose exit is not decided yet.
#[derive(Debug, Clone, Copy)]
pub(super) struct Reaped {
    /// Its place in reap order.
    sequence: u64,
    /// When it was reaped.
    at: Instant,
    /// How it ended, by its exit code.
    end: ServerEnd,
}

/// A take waits for exactly the exits already pending when the request arrived. The
/// sequence number captures that set in constant space without extending any deadline.
pub(super) struct Take {
    pub(super) conn: u64,
    server: ServerId,
    through: u64,
}

impl<H: Hold, P: Processes> Keeper<H, P> {
    pub(super) fn request_orphans(&mut self, server: ServerId, conn: u64, out: &Outbox) {
        if self.server_conns.get(&server) != Some(&conn) || self.reaped.contains_key(&server) {
            return;
        }
        if self.reaped.is_empty() {
            self.take_orphans(server, out);
        } else if !self.takes.iter().any(|t| t.conn == conn) {
            self.takes.push_back(Take {
                conn,
                server,
                through: self.reap_count,
            });
        }
    }

    /// The oldest pending exit blocks all takes at or after its sequence. Earlier
    /// requests can now receive a complete answer, in order, if their server still runs.
    fn answer_takes(&mut self) {
        let oldest = self.reaped.values().map(|r| r.sequence).min();
        while let Some(take) = self.takes.front() {
            if oldest.is_some_and(|seq| seq <= take.through) {
                break;
            }
            let Take { conn, server, .. } = *take;
            self.takes.pop_front();
            if let Some(c) = self.conns.get(&conn)
                && self.server_conns.get(&server) == Some(&conn)
                && !self.reaped.contains_key(&server)
                && self.table.runs(server)
            {
                self.take_orphans(server, &c.out.clone());
            }
        }
    }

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

    /// Process `pid`, a child, was reaped at `now`. It is a server's exit only if a server not reaped yet has that pid:
    /// a reaped server's pid is free, so the process is another, an orphan.
    fn on_exit(&mut self, pid: u32, exit: ChildExit, now: Instant) -> Flow {
        let code = match exit {
            ChildExit::Code(code) => Some(code),
            ChildExit::Signal(_) => None,
        };
        let server = self.table.server_named(pid);
        let Some(server) = server.filter(|id| !self.reaped.contains_key(id)) else {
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
        };
        tracing::info!(pid, ?exit, "a server exited");
        if let Some(conn) = self.starters.remove(&server) {
            self.send(conn, FromKeeper::ServerExited { code });
        }
        let end = match exit {
            ChildExit::Code(0) => ServerEnd::Clean,
            ChildExit::Code(SERVER_HANDED_OVER) => ServerEnd::HandedOver,
            ChildExit::Code(_) | ChildExit::Signal(_) => ServerEnd::Crashed,
        };
        // A keeper cannot reap 2^64 servers in its lifetime.
        self.reap_count += 1;
        self.reaped.insert(
            server,
            Reaped {
                sequence: self.reap_count,
                at: now,
                end,
            },
        );
        self.decide_due(now)
    }

    /// When the next reaped server's exit is due to be decided at the latest: its wait runs out.
    pub(super) fn next_decision(&self) -> Option<Instant> {
        self.reaped
            .iter()
            .map(|(&server, r)| r.at + self.wait_for(server))
            .min()
    }

    /// How long reaped server `server`'s exit may wait: for its connections to end, or for a first one to be
    /// accepted.
    fn wait_for(&self, server: ServerId) -> Duration {
        if self.connected.contains(&server) {
            DECIDE_WAIT
        } else {
            UNCONNECTED_WAIT
        }
    }

    /// Decides, at `now`, the exit of every reaped server that is due: each of its connections accepted has
    /// ended and it had one, or its wait has run out.
    pub fn decide_due(&mut self, now: Instant) -> Flow {
        let mut due: Vec<(ServerId, ServerEnd)> = self
            .reaped
            .iter()
            .filter(|&(&server, r)| {
                let ended = !self.has_open(server) && self.connected.contains(&server);
                ended || now >= r.at + self.wait_for(server)
            })
            .map(|(&server, r)| (server, r.end))
            .collect();
        due.sort_unstable_by_key(|&(server, _)| server);
        for (server, end) in due {
            self.reaped.remove(&server);
            if self.has_open(server) {
                tracing::warn!(
                    pid = server.pid(),
                    "a reaped server's connection is still open; deciding its exit anyway"
                );
            }
            if self.decide(server, end, now) == Flow::Exit {
                return Flow::Exit;
            }
        }
        self.answer_takes();
        Flow::Go
    }

    /// Whether a connection of `server`'s is accepted and has not ended.
    fn has_open(&self, server: ServerId) -> bool {
        self.open.values().any(|&of| of == Some(server))
    }

    /// Decides reaped server `server`'s exit (ended as `end`) at `now`, and acts on it. The new server of an upgrade
    /// in progress exiting fails the upgrade ([`Table::end_takeover`]), and its starter is told.
    fn decide(&mut self, server: ServerId, end: ServerEnd, now: Instant) -> Flow {
        self.server_conns.remove(&server);
        self.connected.remove(&server);
        let was_new = self.table.takeover().map(|(_, new)| new) == Some(server);
        let decision = decide_server_exit(&mut self.table, &self.term, server, end, now);
        if was_new {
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
                            exited = server.pid(),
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

/// Server `server` has exited (as `end` says) at `now`: what to do. A `SIGTERM` waiting on `term` is applied first:
/// `select!` picks among ready arms at random, so at logout the server's exit may be handled before the keeper's own
/// `SIGTERM`, and that server must not be restarted. A clean exit lets go of what the server still owned, and is
/// never restarted; after a handover or a crash it stays held, unless restarts are stopped and no server is left.
/// Orphans whose program has exited are dropped, their ends kept for the next server ([`Table::server_exited`]).
pub(super) fn decide_server_exit<H: Hold>(
    table: &mut Table<H>,
    term: &crossbeam_channel::Receiver<()>,
    server: ServerId,
    end: ServerEnd,
    now: Instant,
) -> Decision {
    if term.try_recv().is_ok() {
        tracing::info!("SIGTERM: a server that exits from now on is not restarted");
        table.stop_restarts();
    }
    let exited = table.server_exited(server, now, H::has_exited, end);
    if let Some(failed) = exited.failed {
        tracing::warn!(
            server = server.pid(),
            "the new server exited mid-upgrade; the upgrade failed"
        );
        super::upgrade::log_let_go(failed);
    }
    match exited.let_go {
        Some(let_go) => tracing::info!(
            server = server.pid(),
            terminals = let_go,
            "a clean exit: not restarted, and the terminals it still owned are let go"
        ),
        None if end == ServerEnd::HandedOver => {
            tracing::info!(
                server = server.pid(),
                "it had handed over to a newer build's server"
            );
        }
        None => {}
    }
    exited.decision
}
