//! The keeper link's reading side: what one receive comes to, and the reader thread.

use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use anyhow::Context;
use crossbeam_channel::{Sender, bounded};
use jetty_core::TerminalId;
use jetty_platform::{SeqStream, recv_with_fds};
use jetty_protocol::keeper::{FromKeeper, KEEPER_MAX_FDS, KEEPER_MAX_PACKET, decode};
use jetty_server::{EndedOrphan, Orphan};

use super::take::ended_late;
use super::{Handoff, Late, Lists, Loss, OrphanNews, Queue, TakeOverAnswer, Takeover};

/// What one receive from the keeper came to.
pub(super) enum Received {
    /// A message and its descriptors.
    Msg(FromKeeper, Vec<OwnedFd>),
    /// A packet that is not one message this server knows, or that carries another number of descriptors than its
    /// message says (or more than any does): skipped, its descriptors closed.
    Skipped(String),
    /// The keeper has closed.
    Closed,
}

/// Receives the keeper's next packet, waiting for it, and reads it.
///
/// # Errors
/// The receive failed: the connection cannot go on.
pub(super) fn recv(stream: &SeqStream, buf: &mut [u8]) -> anyhow::Result<Received> {
    let (n, fds) = match recv_with_fds(stream, buf, KEEPER_MAX_FDS) {
        Ok(got) => got,
        // Too long or too many descriptors: the packet is consumed and its descriptors closed.
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
            return Ok(Received::Skipped(e.to_string()));
        }
        Err(e) => return Err(e).context("receive from the keeper"),
    };
    if n == 0 && fds.is_empty() {
        return Ok(Received::Closed);
    }
    let msg: FromKeeper = match decode(&buf[..n]) {
        Ok(msg) => msg,
        Err(e) => return Ok(Received::Skipped(e.to_string())),
    };
    if fds.len() != msg.fd_count() {
        return Ok(Received::Skipped(format!(
            "{} carried {} descriptors, not {}",
            msg.name(),
            fds.len(),
            msg.fd_count()
        )));
    }
    Ok(Received::Msg(msg, fds))
}

/// The reader thread's state.
pub(super) struct Reader {
    pub(super) stream: Arc<SeqStream>,
    pub(super) orphans: Sender<OrphanNews>,
    pub(super) takeover: Arc<Takeover>,
    /// For the closes of orphans that come after a take.
    pub(super) queue: Queue,
    pub(super) handled: Sender<()>,
    /// The keeper's answers to `TakeOver`.
    pub(super) answers: Sender<TakeOverAnswer>,
    /// The exit code senders of the orphans handed over, by terminal.
    pub(super) exits: HashMap<jetty_protocol::TerminalId, Sender<Option<i32>>>,
    pub(super) loss: Arc<Loss>,
    /// Hands each `HandoffRequested` to the router.
    pub(super) handoff: Handoff,
    /// The `List`s answered, counted here.
    pub(super) lists: Arc<Lists>,
}

impl Reader {
    /// Reads until the connection ends, skipping what it cannot read, then reports the link lost. Its senders drop
    /// on return: a wait for orphans ends, and each orphan's exit receiver disconnects.
    pub(super) fn run(mut self) {
        let mut buf = vec![0u8; KEEPER_MAX_PACKET];
        let why = loop {
            match recv(&self.stream, &mut buf) {
                Ok(Received::Msg(msg, fds)) => self.on_msg(msg, fds),
                Ok(Received::Skipped(why)) => {
                    tracing::warn!(why, "skipped a packet from the keeper that cannot be read");
                }
                Ok(Received::Closed) => break "the keeper closed the connection".to_owned(),
                Err(e) => break format!("{e:#}"),
            }
        };
        self.loss.report(&why);
    }

    fn on_msg(&mut self, msg: FromKeeper, fds: Vec<OwnedFd>) {
        match msg {
            FromKeeper::Orphan { terminal, pid } => {
                let Ok([master, pidfd]) = <[OwnedFd; 2]>::try_from(fds) else {
                    // `recv` checked the count.
                    return;
                };
                let (exit_tx, exit) = bounded(1);
                let orphan = Orphan {
                    id: TerminalId::from(terminal.0),
                    pid,
                    master,
                    pidfd,
                    exit,
                };
                self.takeover.with(|late| {
                    // One handed over, in the take or after it, gets its exit code.
                    if matches!(*late, Late::Taking | Late::Hand) {
                        self.exits.insert(terminal, exit_tx);
                    }
                    if *late == Late::Taking {
                        let _ = self.orphans.send(OrphanNews::One(orphan));
                    } else {
                        self.takeover.late(*late, orphan, &self.queue);
                    }
                });
            }
            FromKeeper::Ended { terminal, code } => {
                let ended = EndedOrphan {
                    id: TerminalId::from(terminal.0),
                    code,
                };
                // Under the lock, as an orphan: a take that returned has drained the channel, so none is left in it.
                self.takeover.with(|late| {
                    if *late == Late::Taking {
                        let _ = self.orphans.send(OrphanNews::Ended(ended));
                    } else {
                        ended_late(ended);
                    }
                });
            }
            FromKeeper::OrphansDone => {
                let _ = self.orphans.send(OrphanNews::Done);
            }
            FromKeeper::Exited { terminal, code } => match self.exits.remove(&terminal) {
                Some(exit) => {
                    let _ = exit.send(code);
                }
                None => {
                    tracing::debug!(
                        terminal = terminal.0,
                        ?code,
                        "an exit for a terminal not taken over"
                    );
                }
            },
            FromKeeper::Held { .. } => {
                // Counted before the wake-up, so a waiter woken (or already awake) sees it.
                self.lists.answered.fetch_add(1, Ordering::AcqRel);
                let _ = self.handled.try_send(());
            }
            // A part of a `List`'s answer: only the final `Held` counts it answered.
            FromKeeper::HeldMore { .. } => {}
            FromKeeper::HandoffRequested { client } => {
                let Ok([channel]) = <[OwnedFd; 1]>::try_from(fds) else {
                    // `recv` checked the count.
                    return;
                };
                tracing::info!("the keeper asks for an upgrade");
                (self.handoff)(client, channel);
            }
            FromKeeper::HandoffChannel { old } => {
                let Ok([channel]) = <[OwnedFd; 1]>::try_from(fds) else {
                    // `recv` checked the count.
                    return;
                };
                let _ = self.answers.send(TakeOverAnswer::Channel { old, channel });
            }
            FromKeeper::Busy => {
                let _ = self.answers.send(TakeOverAnswer::Busy);
            }
            FromKeeper::TakeOverDone { ok, text } => {
                if ok {
                    tracing::debug!("the keeper says an upgrade took over");
                } else {
                    let _ = self.answers.send(TakeOverAnswer::Refused(text));
                }
            }
            other => tracing::debug!(msg = other.name(), "an unexpected message from the keeper"),
        }
    }
}
