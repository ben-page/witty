//! Taking terminals from the keeper: the orphans as the server starts (`TakeOrphans`) and an upgrade's terminals
//! (`TakeTerminals`), each waited for in one bounded call. The reader hands them over until a take has returned;
//! an orphan that comes later is handed to the router after the take of the orphans, closed in the keeper after an
//! upgrade's whole take, or after an incomplete one only dropped here ([`Late`]). The take of the orphans also
//! brings the terminals the keeper reports ended during the restart (#439); one reported once the take has returned
//! is logged and dropped: the restore it was for has run.

use std::sync::Mutex;
use std::sync::PoisonError;
use std::time::Instant;

use crossbeam_channel::RecvTimeoutError;
use jetty_protocol::keeper::ToKeeper;
use jetty_server::{EndedOrphan, Orphan, TakeIncomplete, TakenOrphans};

use super::{KeeperLink, Queue};

/// What the reader hands [`TerminalKeeper::take_orphans`].
pub(super) enum OrphanNews {
    One(Orphan),
    /// A terminal whose program ended during the restart (`FromKeeper::Ended`).
    Ended(EndedOrphan),
    Done,
}

/// Logs and drops a terminal the keeper reported ended once no take waits for it: the restore it was for has run.
pub(super) fn ended_late(ended: EndedOrphan) {
    tracing::info!(
        terminal = ended.id.get(),
        code = ?ended.code,
        "the keeper reported a terminal ended during the restart after the take; dropped it"
    );
}

/// What becomes of an orphan the reader receives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Late {
    /// No take has returned yet: it is handed over.
    Taking,
    /// An upgrade's take returned whole: it is closed in the keeper, since nothing will take it over
    /// ([`Queue::close_late`]).
    Close,
    /// The take of the orphans returned: it is handed to the router, which takes it over ([`Takeover::hand`]). The
    /// reader keeps its exit code's sender, as for one handed over in the take.
    Hand,
    /// An upgrade's take returned incomplete, so the upgrade aborts and the keeper gives the terminals back to the
    /// older server: only this process's copies are dropped, the keeper keeps holding it.
    Drop,
}

/// Where the reader hands the orphans over, until a take ([`KeeperLink::take_orphans`],
/// [`TerminalKeeper::take_terminals`]) has returned; from then on what comes is handed to the router, closed or
/// dropped (`Late`). Both sides decide under its lock, so none is left in the channel unread.
pub(super) struct Takeover {
    pub(super) late: Mutex<Late>,
    /// Hands a late orphan to the router (`KeeperEvents::late_orphan`): it only queues.
    pub(super) hand: Box<dyn Fn(Orphan) + Send + Sync>,
}

impl Takeover {
    /// Runs `f` with what becomes of a late orphan, under the lock.
    pub(super) fn with<R>(&self, f: impl FnOnce(&mut Late) -> R) -> R {
        // A panic while held leaves only a plain value, which is whole.
        f(&mut self.late.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// An orphan that came once a take had returned, handled as `late` says: handed to the router, closed in the
    /// keeper through `queue` ([`Queue::close_late`]), or only its copies here dropped.
    pub(super) fn late(&self, late: Late, orphan: Orphan, queue: &Queue) {
        match late {
            Late::Hand => {
                tracing::info!(
                    terminal = orphan.id.get(),
                    pid = orphan.pid,
                    "an orphan came after the take; handed to the router"
                );
                (self.hand)(orphan);
            }
            Late::Drop => {
                tracing::debug!(
                    terminal = orphan.id.get(),
                    "an orphan came after an incomplete take; left with the keeper"
                );
            }
            // `Taking` is never passed: while taking, the reader sends the orphan into the take, and a take that
            // returned sets another. It would be closed too, as nothing here takes it over.
            Late::Close | Late::Taking => queue.close_late(orphan),
        }
    }
}

impl Queue {
    /// Closes in the keeper an orphan that came once an upgrade's whole take had returned: nothing will take it
    /// over, so its copies here are dropped and the keeper's closed, and its program gets its hangup instead of
    /// running unseen.
    #[allow(clippy::needless_pass_by_value)] // owned so that its copies drop here
    fn close_late(&self, orphan: Orphan) {
        tracing::warn!(
            terminal = orphan.id.get(),
            pid = orphan.pid,
            "an orphan came after the takeover; closed it"
        );
        let terminal = jetty_protocol::TerminalId(orphan.id.get());
        self.send(ToKeeper::Close { terminal }, Vec::new());
    }
}

impl KeeperLink {
    /// [`TerminalKeeper::take_orphans`], waiting until `deadline`: what came by then, and whether the keeper ended
    /// the list. Once it returns, an orphan that comes later is handed to the router ([`Takeover::hand`]).
    pub(super) fn take_orphans_by(&self, deadline: Instant) -> TakenOrphans {
        let (orphans, ended, whole) = self.wait_for_orphans(ToKeeper::TakeOrphans, deadline);
        self.stop_taking(Late::Hand);
        TakenOrphans {
            orphans,
            ended,
            whole: whole.is_ok(),
        }
    }

    /// [`TerminalKeeper::take_terminals`], waiting until `deadline`. Once it returns, an orphan that comes later is
    /// closed in the keeper; after an incomplete list it is only dropped here: the upgrade aborts, and the keeper
    /// gives the terminals back to the older server.
    pub(super) fn take_terminals_by(
        &self,
        from: u32,
        deadline: Instant,
    ) -> Result<Vec<Orphan>, TakeIncomplete> {
        // The keeper reports ended terminals only to the take of the orphans; one here has no restore to go to.
        let (taken, ended, whole) =
            self.wait_for_orphans(ToKeeper::TakeTerminals { from }, deadline);
        ended.into_iter().for_each(ended_late);
        match (taken, whole) {
            (taken, Ok(())) => {
                self.stop_taking(Late::Close);
                Ok(taken)
            }
            (_partial, Err(why)) => {
                self.stop_taking(Late::Drop);
                Err(TakeIncomplete(why))
            }
        }
    }

    /// A take returned: from now on a late orphan is handled as `late` says, those already in the channel too.
    fn stop_taking(&self, late: Late) {
        self.takeover.with(|now| {
            *now = late;
            for news in self.orphans.try_iter() {
                match news {
                    OrphanNews::One(orphan) => self.takeover.late(late, orphan, &self.queue),
                    OrphanNews::Ended(ended) => ended_late(ended),
                    OrphanNews::Done => {}
                }
            }
        });
    }

    /// The orphans `ask` brings by `deadline`, or by the keeper's `OrphansDone`, and the terminals it reports
    /// ended by then; `Err` says why the list is not known to be whole (no `OrphansDone` by `deadline`, the keeper
    /// gone).
    fn wait_for_orphans(
        &self,
        ask: ToKeeper,
        deadline: Instant,
    ) -> (Vec<Orphan>, Vec<EndedOrphan>, Result<(), String>) {
        let (mut taken, mut ended) = (Vec::new(), Vec::new());
        if self.is_lost() {
            return (taken, ended, Err("the keeper is gone".to_owned()));
        }
        self.queue(ask, Vec::new());
        let why = loop {
            match self.orphans.recv_deadline(deadline) {
                Ok(OrphanNews::One(orphan)) => taken.push(orphan),
                Ok(OrphanNews::Ended(e)) => ended.push(e),
                Ok(OrphanNews::Done) => return (taken, ended, Ok(())),
                Err(RecvTimeoutError::Disconnected) => {
                    break "the keeper went before the list ended";
                }
                Err(RecvTimeoutError::Timeout) => {
                    tracing::warn!(
                        taken = taken.len(),
                        "the keeper did not finish listing the orphans in time"
                    );
                    break "the keeper did not end the list in time";
                }
            }
        };
        (taken, ended, Err(why.to_owned()))
    }
}
