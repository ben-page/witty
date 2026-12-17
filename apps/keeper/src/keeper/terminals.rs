//! What a server tells the keeper about its terminals: `Register`, `Close`, `TakeOrphans` and `List`.

use std::os::fd::OwnedFd;

use witty_protocol::TerminalId;
use witty_protocol::keeper::{FromKeeper, HELD_PER_PACKET, HeldTerminal};

use super::{Hold, Keeper, Outbox, Processes};
use crate::conn::Out;
use crate::{Closed, ServerId};

impl<H: Hold, P: Processes> Keeper<H, P> {
    /// Holds `terminal` (program `pid`) for server `peer`, with the master and pidfd it sent.
    pub(super) fn register(
        &mut self,
        conn: u64,
        peer: ServerId,
        terminal: TerminalId,
        pid: u32,
        fds: Vec<OwnedFd>,
    ) {
        let Ok([master, pidfd]) = <[OwnedFd; 2]>::try_from(fds) else {
            // The reader checked the count.
            tracing::error!(conn, "a register without its two descriptors");
            return;
        };
        let held = H::from_fds(master, pidfd);
        if self.table.register(peer, terminal, pid, held).is_ok() {
            tracing::debug!(
                server = peer.pid(),
                terminal = terminal.0,
                pid,
                "holding a terminal"
            );
        } else {
            // The copies it sent drop here; the copy held stays, so a live program is never hung up.
            tracing::warn!(
                server = peer.pid(),
                terminal = terminal.0,
                pid,
                "refused a register of a terminal held already"
            );
        }
    }

    /// Lets go of `terminal`, held for server `peer` (on `out`). A terminal `peer` took over is not its child, so it
    /// can never reap the program's exit code: it is answered `Exited` with no code at once, rather than left to
    /// wait for an exit that never comes. Its own terminal's code it reaps itself, so that close gets no answer.
    ///
    /// The old server of an upgrade closing a terminal that moved to the new one lets go of nothing yet
    /// ([`Closed::Noted`]), but the answer is the same: the keeper tells that program's exit to the new server, or to
    /// nobody once the terminal is let go.
    pub(super) fn close(&mut self, peer: ServerId, out: &Outbox, terminal: TerminalId) {
        let exit_unseen = match self.table.close(peer, terminal) {
            Some(Closed::TakenOver(_held)) => {
                tracing::debug!(
                    server = peer.pid(),
                    terminal = terminal.0,
                    "closed a terminal taken over; its exit answered"
                );
                true
            }
            Some(Closed::Own(_held)) => {
                tracing::debug!(
                    server = peer.pid(),
                    terminal = terminal.0,
                    "closed a terminal"
                );
                false
            }
            Some(Closed::Noted { taken_over }) => {
                tracing::debug!(
                    server = peer.pid(),
                    terminal = terminal.0,
                    "the old server of an upgrade closed a terminal the new one has; let go if the upgrade fails"
                );
                taken_over
            }
            None => {
                tracing::debug!(
                    server = peer.pid(),
                    terminal = terminal.0,
                    "close of a terminal not held for it"
                );
                false
            }
        };
        if exit_unseen {
            out.send(Out::plain(FromKeeper::Exited {
                terminal,
                code: None,
            }));
        }
    }

    /// Hands server `peer` (on `out`) the terminals no server holds, then the exits kept for the next server
    /// (`Ended`), then ends the list. A peer too old to hear exits consumes them anyway (logged).
    pub(super) fn take_orphans(&mut self, peer: ServerId, out: &Outbox) {
        let mut failed = Vec::new();
        self.table.offer_orphans(peer, |terminal, pid, held| {
            match send_copy(out, peer, terminal, pid, held) {
                Transfer::Queued => true,
                Transfer::WriterGone => false,
                Transfer::CopyFailed => {
                    // A descriptor limit affects all askers. Take the terminal to close it below.
                    failed.push(terminal);
                    true
                }
            }
        });
        for terminal in failed {
            self.table.close(peer, terminal);
            tracing::warn!(
                server = peer.pid(),
                terminal = terminal.0,
                "a terminal that could not be handed over was let go"
            );
        }
        let mut untold = 0usize;
        self.table.offer_ended(|terminal, code| {
            let ended = FromKeeper::Ended { terminal, code };
            if out.speaks(&ended) {
                tracing::debug!(
                    server = peer.pid(),
                    terminal = terminal.0,
                    ?code,
                    "told a terminal's exit"
                );
                out.send(Out::plain(ended))
            } else {
                untold += 1;
                true
            }
        });
        if untold > 0 {
            tracing::info!(
                server = peer.pid(),
                proto = out.proto,
                ended = untold,
                "terminals that exited while no server owned them; the server's version cannot be told"
            );
        }
        out.send(Out::plain(FromKeeper::OrphansDone));
    }

    /// Answers a `List` on `out` with what is held, in parts that fit a packet.
    pub(super) fn list(&self, out: &Outbox) {
        for part in held_parts(self.table.held(), HELD_PER_PACKET, out.proto) {
            out.send(Out::plain(part));
        }
    }
}

/// The answer to a `List`, for a peer speaking `proto`: from version 3, `HeldMore` parts of `per` terminals and a
/// final `Held` with the rest (empty when nothing is held). Before it, one `Held` of the first `per`: a `Held` over
/// the packet cap cannot be sent, and the older peer cannot read parts (a `warn` when it is cut). A `per` of 0 is
/// taken as 1, so the parts end.
pub(super) fn held_parts(mut held: Vec<HeldTerminal>, per: usize, proto: u32) -> Vec<FromKeeper> {
    let per = per.max(1);
    if proto < 3 {
        if held.len() > per {
            tracing::warn!(
                held = held.len(),
                sent = per,
                "the held list is cut for a peer that cannot read it in parts"
            );
            held.truncate(per);
        }
        return vec![FromKeeper::Held { terminals: held }];
    }
    let mut parts = Vec::new();
    while held.len() > per {
        let rest = held.split_off(per);
        parts.push(FromKeeper::HeldMore { terminals: held });
        held = rest;
    }
    parts.push(FromKeeper::Held { terminals: held });
    parts
}

/// Sends server `server` (on `out`) copies of each terminal it was given, as `Orphan` items, and no end of the list
/// (`OrphansDone`): the caller decides that. The terminals whose copies could not be made (logged), which the list
/// misses; empty when it is whole.
pub(super) fn send_copies<H: Hold>(
    out: &Outbox,
    server: ServerId,
    taken: Vec<(TerminalId, u32, &H)>,
) -> Vec<TerminalId> {
    taken
        .into_iter()
        .filter_map(|(terminal, pid, held)| {
            (matches!(
                send_copy(out, server, terminal, pid, held),
                Transfer::CopyFailed
            ))
            .then_some(terminal)
        })
        .collect()
}

enum Transfer {
    Queued,
    WriterGone,
    CopyFailed,
}

/// A copy failure affects all connections. A stopped writer leaves the original
/// descriptors available for the next connection.
fn send_copy<H: Hold>(
    out: &Outbox,
    server: ServerId,
    terminal: TerminalId,
    pid: u32,
    held: &H,
) -> Transfer {
    let fds = match held.copies() {
        Ok(fds) => fds,
        Err(e) => {
            tracing::error!(terminal = terminal.0, error = %e, "a terminal's descriptors cannot be copied");
            return Transfer::CopyFailed;
        }
    };
    if !out.send(Out {
        msg: FromKeeper::Orphan { terminal, pid },
        fds: fds.into(),
    }) {
        return Transfer::WriterGone;
    }
    tracing::debug!(
        server = server.pid(),
        terminal = terminal.0,
        pid,
        "handed over a terminal"
    );
    Transfer::Queued
}
