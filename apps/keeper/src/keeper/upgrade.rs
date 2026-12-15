//! Upgrades. An upgrade pairs a new server (`TakeOver`) with the old one, gives each an end
//! of a fresh socketpair (`HandoffRequested`, `HandoffChannel`), moves the old server's terminals to the new one
//! (`TakeTerminals`), and tells the starter that started the new server how it ended (`TakeOverDone`): when the new
//! server reports it (`TakeOverResult`), or when it exits first (`exits`). The keeper waits on no peer for any of
//! it: each step is an answer to a message, and an upgrade whose new server never reports ends at that server's
//! exit, or at [`TAKEOVER_BOUND`], when the keeper kills it.

use std::time::{Duration, Instant};

use jetty_protocol::handoff::TAKEOVER_TEXT;
use jetty_protocol::keeper::FromKeeper;

use super::terminals::send_copies;
use super::{Hold, Keeper, Outbox, Processes};
use crate::conn::Out;
use crate::{ServerId, TakeoverEnd, TakeoverError};

/// How long an upgrade may run, from its `TakeOver`, before the keeper fails it and kills its new server: the
/// starter's own wait for its end, past the new server's bounds from `TakeOver` to listening (ADR-0055).
pub const TAKEOVER_BOUND: Duration = Duration::from_secs(60);

/// `TakeOverDone`'s text when no server can hand over.
const NO_SERVER: &str = "no running server can hand its terminals over";
/// `TakeOverDone`'s text when the old server has no connection that speaks the upgrade.
const NOT_CONNECTED: &str = "the running server is not connected to the keeper";
/// `TakeOverDone`'s text when the new server exits before it reports.
pub(super) const NEW_EXITED: &str = "the new server exited before it took over";
/// `TakeOverDone`'s text when the upgrade runs past [`TAKEOVER_BOUND`].
const PAST_BOUND: &str = "the new server did not take over in time; it was stopped";

impl<H: Hold, P: Processes> Keeper<H, P> {
    /// Server `peer` says what it speaks. Its build is cut to [`TAKEOVER_TEXT`] bytes, so the `Server` item that
    /// repeats it always fits a packet.
    pub(super) fn server_info(&mut self, peer: ServerId, takeover_proto: u32, mut build: String) {
        build.truncate(build.floor_char_boundary(TAKEOVER_TEXT));
        tracing::info!(server = peer.pid(), takeover_proto, %build, "a server said what it speaks");
        self.table.server_info(peer, takeover_proto, build);
    }

    /// Server `new` (on `out`) asks to take over at `now`: pairs it with the old server and gives each an end of
    /// the channel, the upgrade bounded by [`TAKEOVER_BOUND`]; or answers `Busy` (to it and its starter) while
    /// another upgrade runs; or ends the upgrade at once when no server can hand over. A repeat from the upgrade's
    /// own new server is ignored: it is no other upgrade, and its starter would report `Busy` as one. With no way to
    /// ask the old server (not connected, or no channel), the pairing is cancelled: no upgrade began, so nobody
    /// retires.
    pub(super) fn take_over(&mut self, new: ServerId, out: &Outbox, client: Vec<u8>, now: Instant) {
        if self.table.takeover().is_some_and(|(_, n)| n == new) {
            tracing::warn!(
                server = new.pid(),
                "a repeated TakeOver from the upgrade's own new server; ignored"
            );
            return;
        }
        let old = match self.table.begin_takeover(new) {
            Ok(old) => old,
            Err(TakeoverError::Busy) => {
                tracing::info!(
                    server = new.pid(),
                    "an upgrade asked while another runs: busy"
                );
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
            self.table.cancel_takeover();
            self.refuse_takeover(new, out, NOT_CONNECTED.into());
            return;
        };
        let (a, b) = match (self.pair)() {
            Ok(pair) => pair,
            Err(e) => {
                self.table.cancel_takeover();
                self.refuse_takeover(new, out, format!("no channel for the upgrade: {e}"));
                return;
            }
        };
        tracing::info!(old = old.pid(), new = new.pid(), "an upgrade begins");
        to_old.send(Out {
            msg: request,
            fds: vec![a.into()],
        });
        out.send(Out {
            msg: FromKeeper::HandoffChannel { old: old.pid() },
            fds: vec![b.into()],
        });
        self.takeover_starter = self.starters.get(&new).copied();
        self.takeover_deadline = Some(now + TAKEOVER_BOUND);
    }

    /// An upgrade asked by server `new` (on `out`) that cannot happen: it and its starter are told why.
    fn refuse_takeover(&mut self, new: ServerId, out: &Outbox, text: String) {
        tracing::warn!(server = new.pid(), %text, "an upgrade cannot happen");
        let done = FromKeeper::TakeOverDone { ok: false, text };
        out.send(Out::plain(done.clone()));
        if let Some(&starter) = self.starters.get(&new) {
            self.send(starter, done);
        }
    }

    /// Server `peer` (on `out`) takes the terminals of the server with pid `from`, as the upgrade's new server from its
    /// old one; any other asker, or one that names another pid, is sent none. A terminal whose copies cannot be made
    /// leaves the list without its end (`OrphansDone`): the new server, which owns it now but cannot read it, takes the
    /// list as incomplete and aborts, and its failed result gives the terminals back to the old server
    /// (`end_takeover`). Ended, the list would let the program run with no server reading it.
    pub(super) fn take_terminals(&mut self, peer: ServerId, out: &Outbox, from: u32) {
        let upgrade = self.table.takeover();
        let old = upgrade.and_then(|(old, new)| (new == peer && old.pid() == from).then_some(old));
        if old.is_none() {
            tracing::warn!(
                server = peer.pid(),
                from,
                "took terminals outside its upgrade; sent none"
            );
        }
        let taken = old.map_or_else(Vec::new, |old| self.table.take_terminals(old, peer));
        if send_copies(out, peer, taken).is_empty() {
            out.send(Out::plain(FromKeeper::OrphansDone));
        } else {
            tracing::warn!(
                server = peer.pid(),
                from,
                "a terminal could not be handed over; the list stays unended, so the upgrade aborts"
            );
        }
    }

    /// Server `peer` reports its upgrade's end: the table settles who owns what, and the starter is told.
    pub(super) fn take_over_result(&mut self, peer: ServerId, ok: bool, text: String) {
        if self.table.takeover().map(|(_, new)| new) != Some(peer) {
            tracing::warn!(
                server = peer.pid(),
                "an upgrade result from no upgrade's new server; ignored"
            );
            return;
        }
        if let Some(end) = self.table.end_takeover(ok) {
            tracing::info!(old = end.old.pid(), new = end.new.pid(), ok, %text, "an upgrade ended");
            log_let_go(end);
        }
        self.takeover_done(ok, text);
    }

    /// When the upgrade in progress fails if it has not ended by then: [`TAKEOVER_BOUND`] after its `TakeOver`.
    /// `None` with no upgrade in progress.
    #[must_use]
    pub fn next_takeover_deadline(&self) -> Option<Instant> {
        self.table.takeover().and(self.takeover_deadline)
    }

    /// Fails the upgrade in progress if it is past its bound at `now`: the table settles who owns the terminals moved,
    /// the starter is told, and the new server, which has outlived every bound of its own, is sent `SIGKILL`; its
    /// exit is then handled as any failed new server's. One already reaped is not signalled: its pid may name
    /// another process by now.
    pub fn expire_takeover(&mut self, now: Instant) {
        if self
            .next_takeover_deadline()
            .is_none_or(|deadline| now < deadline)
        {
            return;
        }
        self.takeover_deadline = None;
        let Some(end) = self.table.end_takeover(false) else {
            return;
        };
        let new = end.new;
        tracing::warn!(
            old = end.old.pid(),
            new = new.pid(),
            bound = ?TAKEOVER_BOUND,
            "an upgrade ran past its bound; it failed, and its new server is killed"
        );
        log_let_go(end);
        self.takeover_done(false, PAST_BOUND.into());
        if self.reaped.contains_key(&new) {
            return;
        }
        if let Err(e) = self.procs.kill(new.pid()) {
            tracing::error!(server = new.pid(), error = %e, "the new server could not be killed");
        }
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
}

/// Logs the terminals a failed upgrade let go of, and why: its old server had closed them, or had stopped.
pub(super) fn log_let_go(end: TakeoverEnd) {
    if end.closed > 0 {
        tracing::info!(
            old = end.old.pid(),
            new = end.new.pid(),
            terminals = end.closed,
            "the upgrade failed: the terminals its old server had closed while the new one had them are let go"
        );
    }
    if let Some(let_go) = end.let_go {
        tracing::info!(
            old = end.old.pid(),
            new = end.new.pid(),
            terminals = let_go,
            "the upgrade failed after its old server had stopped: the other terminals moved from it are let go"
        );
    }
}
