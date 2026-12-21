//! The session's ops (`crate::term_op`): the scrolls and resizes its window asked, run in the order the router handed
//! them over, each under its terminal's lock.
//!
//! They run in passes: one at the start of every round of the session, before its pushes, and one before every query
//! step. A pass runs the ops that waited when it began. Those taken in while it waits for a lock are left for the next,
//! which comes without sleeping, so a window flooding ops still gets its updates and its answers between passes. An op
//! taken in during a push's or a query step's lock wait runs once that push (the whole paced batch) or step is done.
//!
//! While this server hands itself to a newer build's, every op is held (`OpTurn`). The first one held ends the pass:
//! it stays first in the line, and those behind it wait for it, as the queries and `Sync`s behind it do. The session
//! sleeps meanwhile, unless a query handed over before that op is still to be stepped; the pushes go on. The router
//! sends the window a message after it lets the ops run again, which wakes the session, and each round starts with a
//! pass.
//!
//! An op waits for its terminal's lock as a push does (`lock_responsive`): the router's messages are written meanwhile,
//! what it hands over joins the line, and a close ends the wait and drops the op. The wait does hold up this window's
//! own pushes and queries, of its other terminals too, as a push's wait does; no other window's.
//!
//! An op is done when it ran, when it was skipped (its terminal has ended, this session no longer reads it, or `OpTurn`
//! drops it: a scroll's window lost the terminal, or a resize received later ran) or when it panicked. A panic is
//! contained (standards §2): the session never reads the terminal again, and the router is told once, so it stops the
//! terminal. Whichever it was, the op is uncounted and the `Sync`s that waited only for it are written.

use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::sync::Arc;

use witty_core::TerminalId;
use witty_term::ports::TerminalIo;

use super::{Session, lock_responsive};
use crate::term_op::{Ready, TermOp};

/// How a pass of the ops ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Pass {
    /// It did all it took on.
    Done,
    /// The op that is now first in the line is held.
    Held,
}

impl Session {
    /// One pass: runs the ops waiting now, up to the first one held (see the module docs).
    pub(super) fn run_ops(&mut self) -> io::Result<Pass> {
        for _ in 0..self.line.ops() {
            if self.run_next_op()? == Pass::Held {
                return Ok(Pass::Held);
            }
        }
        Ok(Pass::Done)
    }

    /// Runs the next op, or skips it, and takes it from the line; one that is held stays. An error is a failed write,
    /// or a close.
    fn run_next_op(&mut self) -> io::Result<Pass> {
        let Some(op) = self.line.next_op() else {
            return Ok(Pass::Done);
        };
        let state = op.state().clone();
        // Only a query's wait gives up, and this wait is not one; were it to,
        // the op would stay first for the next pass, never dropped.
        let Some(mut guard) = lock_responsive(
            &state,
            &mut self.stream,
            &self.out,
            &mut self.deferred,
            &mut self.line,
            None,
        )?
        else {
            return Ok(Pass::Done);
        };
        // The same op: what came meanwhile joined the line behind it.
        let Some(op) = self.line.next_op() else {
            return Ok(Pass::Done);
        };
        let (t, what) = (op.term(), op.what());
        let (handle, skip) = match decide(&self.panicked, op) {
            Verdict::Run(handle) => (Some(handle), None),
            Verdict::Skip { handle, why } => (handle, Some(why)),
            Verdict::Wait(handle) => {
                drop(guard);
                // As below: never under the lock.
                drop(handle);
                return Ok(Pass::Held);
            }
        };
        // Contained so one terminal's bug does not end this window's session.
        // What a panic leaves is safe to touch: the terminal's lock is a
        // `parking_lot` mutex, which unlocks on unwind and does not poison; the
        // op is dropped; and this session never reads the terminal again.
        let ran = handle
            .as_deref()
            .filter(|_| skip.is_none())
            .map(|io| panic::catch_unwind(AssertUnwindSafe(|| op.run(io, &mut guard))));
        drop(guard);
        match ran {
            Some(Ok(true)) => op.mark_damaged(),
            Some(Ok(false)) => {}
            Some(Err(p)) => self.stop_reading(t, what, &*p),
            None => tracing::debug!(
                terminal = t.get(),
                window = op.window().get(),
                what,
                why = skip,
                "skipped a scroll or a resize"
            ),
        }
        // Last, with the lock let go: the router may have dropped its copy meanwhile, and the drop of the last one
        // ends the program and may take the terminal's lock.
        drop(handle);
        self.line.op_done(&mut self.stream, &self.out.latest)?;
        Ok(Pass::Done)
    }
}

/// What the op first in the line is to do, decided under its terminal's lock.
enum Verdict {
    /// Run it on this handle.
    Run(Arc<dyn TerminalIo>),
    /// It is held: it stays first in the line. The handle is let go after the lock.
    Wait(Arc<dyn TerminalIo>),
    /// Drop it unrun, for `why`. The handle, if the terminal has one, is let go after the lock.
    Skip {
        handle: Option<Arc<dyn TerminalIo>>,
        why: &'static str,
    },
}

/// Decides what `op` is to do. Taken under the lock, so an op whose terminal ended while it waited is skipped. The
/// session may hear of the exit in that wait, too (`panicked`): the op has no handle then, though another session may
/// hold a copy.
fn decide(panicked: &[TerminalId], op: &TermOp) -> Verdict {
    let handle = if panicked.contains(&op.term()) {
        None
    } else {
        op.handle()
    };
    match handle {
        None => Verdict::Skip {
            handle: None,
            why: "the terminal ended or is no longer read",
        },
        Some(handle) => match op.ready() {
            Ready::Run => Verdict::Run(handle),
            Ready::Wait => Verdict::Wait(handle),
            Ready::Gone => Verdict::Skip {
                handle: Some(handle),
                why: op.gone_why(),
            },
        },
    }
}

#[cfg(test)]
mod random_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod turn_tests;
