//! Upgrades and ending terminals. An upgrade pairs a new server (`TakeOver`) with the old one, gives each an end
//! of a fresh socketpair (`HandoffRequested`, `HandoffChannel`), moves the old server's terminals to the new one
//! (`TakeTerminals`), and tells the starter that started the new server how it ended (`TakeOverDone`): when the new
//! server reports it (`TakeOverResult`), or when it exits first (`exits`). The keeper waits on no peer for any of
//! it: each step is an answer to a message, and an upgrade whose new server never reports ends at that server's
//! exit. `End` hangs a terminal's program up and kills it [`KILL_WAIT`] later, on the main loop's timer.

use std::time::{Duration, Instant};

use jetty_platform::{Signal, seq_pair};
use jetty_protocol::TerminalId;
use jetty_protocol::handoff::TAKEOVER_TEXT;
use jetty_protocol::keeper::FromKeeper;

use super::{Hold, Keeper, Outbox, Processes, send_copies};
use crate::conn::Out;
use crate::{Flow, TakeoverError};

/// How long an ended program (`End`) has after its `SIGHUP` before the keeper sends `SIGKILL`.
pub const KILL_WAIT: Duration = Duration::from_secs(2);

/// `TakeOverDone`'s text when no server can hand over.
const NO_SERVER: &str = "no running server can hand its terminals over";
/// `TakeOverDone`'s text when the old server has no connection that speaks the upgrade.
const NOT_CONNECTED: &str = "the running server is not connected to the keeper";
/// `TakeOverDone`'s text when the new server exits before it reports.
pub(super) const NEW_EXITED: &str = "the new server exited before it took over";

/// A program told to hang up (`End`): what was held for it (its master copy closed), and when it is killed unless
/// it has exited.
pub(super) struct Ending<H> {
    held: H,
    kill_at: Instant,
}

impl<H: Hold, P: Processes> Keeper<H, P> {
    /// Server `peer` says what it speaks. Its build is cut to [`TAKEOVER_TEXT`] bytes, so the `Server` item that
    /// repeats it always fits a packet.
    pub(super) fn server_info(&mut self, peer: u32, takeover_proto: u32, mut build: String) {
        build.truncate(build.floor_char_boundary(TAKEOVER_TEXT));
        tracing::info!(server = peer, takeover_proto, %build, "a server said what it speaks");
        self.table.server_info(peer, takeover_proto, build);
    }

    /// Server `new` (on `out`) asks to take over: pairs it with the old server and gives each an end of the
    /// channel, or answers `Busy` (to it and its starter) while another upgrade runs, or ends the upgrade at once
    /// when no server can hand over.
    pub(super) fn take_over(&mut self, new: u32, out: &Outbox, client: Vec<u8>) {
        let old = match self.table.begin_takeover(new) {
            Ok(old) => old,
            Err(TakeoverError::Busy) => {
                tracing::info!(server = new, "an upgrade asked while another runs: busy");
                out.send(Out::plain(FromKeeper::Busy));
                if let Some(&starter) = self.starters.get(&new) {
                    self.send(starter, FromKeeper::Busy);
                }
                return;
            }
            Err(TakeoverError::NoServer) => {
                self.refuse_takeover(new, out, NO_SERVER.into());
                return;
            }
        };
        let request = FromKeeper::HandoffRequested { client };
        let to_old = self
            .server_conns
            .get(&old)
            .and_then(|conn| self.conns.get(conn))
            .map(|c| c.out.clone())
            .filter(|o| o.speaks(&request));
        let Some(to_old) = to_old else {
            self.table.end_takeover(false);
            self.refuse_takeover(new, out, NOT_CONNECTED.into());
            return;
        };
        let (a, b) = match seq_pair() {
            Ok(pair) => pair,
            Err(e) => {
                self.table.end_takeover(false);
                self.refuse_takeover(new, out, format!("no channel for the upgrade: {e}"));
                return;
            }
        };
        tracing::info!(old, new, "an upgrade begins");
        to_old.send(Out {
            msg: request,
            fds: vec![a.into()],
        });
        out.send(Out {
            msg: FromKeeper::HandoffChannel { old },
            fds: vec![b.into()],
        });
        self.takeover_starter = self.starters.get(&new).copied();
    }

    /// An upgrade asked by server `new` (on `out`) that cannot happen: it and its starter are told why.
    fn refuse_takeover(&mut self, new: u32, out: &Outbox, text: String) {
        tracing::warn!(server = new, %text, "an upgrade cannot happen");
        let done = FromKeeper::TakeOverDone { ok: false, text };
        out.send(Out::plain(done.clone()));
        if let Some(&starter) = self.starters.get(&new) {
            self.send(starter, done);
        }
    }

    /// Server `peer` (on `out`) takes server `from`'s terminals, as the upgrade's new server; any other asker is
    /// sent none. A terminal whose copies cannot be made leaves the list without its end (`OrphansDone`): the new
    /// server, which owns it now but cannot read it, takes the list as incomplete and aborts, and its failed result
    /// gives every terminal back to the old server (`end_takeover`). Ended, the list would let the program run with
    /// no server reading it.
    pub(super) fn take_terminals(&mut self, peer: u32, out: &Outbox, from: u32) {
        if self.table.takeover() != Some((from, peer)) {
            tracing::warn!(
                server = peer,
                from,
                "took terminals outside its upgrade; sent none"
            );
        }
        let taken = self.table.take_terminals(from, peer);
        if send_copies(out, peer, taken) {
            out.send(Out::plain(FromKeeper::OrphansDone));
        } else {
            tracing::warn!(
                server = peer,
                from,
                "a terminal could not be handed over; the list stays unended, so the upgrade aborts"
            );
        }
    }

    /// Server `peer` reports its upgrade's end: the table settles who owns what, and the starter is told.
    pub(super) fn take_over_result(&mut self, peer: u32, ok: bool, text: String) {
        if self.table.takeover().map(|(_, new)| new) != Some(peer) {
            tracing::warn!(
                server = peer,
                "an upgrade result from no upgrade's new server; ignored"
            );
            return;
        }
        if let Some((old, new)) = self.table.end_takeover(ok) {
            tracing::info!(old, new, ok, %text, "an upgrade ended");
        }
        self.takeover_done(ok, text);
    }

    /// Tells the starter waiting for the upgrade that it ended.
    pub(super) fn takeover_done(&mut self, ok: bool, text: String) {
        if let Some(starter) = self.takeover_starter.take() {
            self.send(starter, FromKeeper::TakeOverDone { ok, text });
        }
    }

    /// Answers `ListServers` on `out`: each running server, in start order, then `ServersDone`.
    pub(super) fn list_servers(&self, out: &Outbox) {
        for (pid, takeover_proto, build) in self.table.servers() {
            out.send(Out::plain(FromKeeper::Server {
                pid,
                takeover_proto,
                build: build.to_owned(),
            }));
        }
        out.send(Out::plain(FromKeeper::ServersDone));
    }

    /// Ends `terminal` of `server`, at `now`: its program gets `SIGHUP` through its pidfd and the keeper's copy of
    /// its master is closed at once; it is killed [`KILL_WAIT`] later unless it has exited. Nothing for a terminal
    /// `server` does not own.
    pub(super) fn end(&mut self, server: u32, terminal: TerminalId, now: Instant) {
        let Some((mut held, orphan)) = self.table.end(server, terminal) else {
            tracing::debug!(
                server,
                terminal = terminal.0,
                "end of a terminal not held for it"
            );
            return;
        };
        if let Err(e) = held.signal(Signal::Hup) {
            tracing::debug!(terminal = terminal.0, error = %e, "no hangup sent");
        }
        held.close_master();
        if let Some(pid) = orphan {
            self.ended_orphans.insert(pid, (server, terminal));
        }
        tracing::info!(server, terminal = terminal.0, "ended a terminal");
        self.ending.push(Ending {
            held,
            kill_at: now + KILL_WAIT,
        });
    }

    /// When the next ended program is due to be killed.
    pub(super) fn next_kill(&self) -> Option<Instant> {
        self.ending.iter().map(|e| e.kill_at).min()
    }

    /// Kills, at `now`, every ended program whose time has come and that has not exited, and lets go of it.
    pub fn kill_due(&mut self, now: Instant) -> Flow {
        let (due, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.ending)
            .into_iter()
            .partition(|e| e.kill_at <= now);
        self.ending = waiting;
        for ending in due {
            if !ending.held.has_exited()
                && let Err(e) = ending.held.signal(Signal::Kill)
            {
                tracing::warn!(error = %e, "an ended program could not be killed");
            }
        }
        self.exit_if_empty()
    }
}
