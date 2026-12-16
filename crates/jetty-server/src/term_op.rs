//! A scroll or a resize of one terminal, as the router hands it to the session of the window that asked
//! (`crate::session`), which runs it under the terminal's lock. The router only checks that the window may reach the
//! terminal: the wait for the lock is the asking window's alone.
//!
//! An op carries all it needs of its terminal, so it applies to one its window does not show: a background tab, a
//! hidden scratch terminal, one that another window previews. It does not keep the terminal alive. The router's copy
//! of the handle does, and letting go of a terminal's last handle ends its program.
//!
//! The ops of two windows on one terminal run on two threads, in any order. Each terminal has an [`OpTurn`], which says
//! whether an op may still run: one of a window that has lost the terminal to another is dropped, so however late it
//! comes, it does not undo what the other window did.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use jetty_core::{TerminalId, WindowId};
use jetty_protocol::Pos;
use jetty_term::TermState;
use jetty_term::ports::{SharedTerm, TerminalIo};

use crate::damage::DamageMap;

/// What an op does to its terminal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum TermAct {
    Resize {
        cols: u16,
        rows: u16,
    },
    /// Scrolls by this many rows; positive is back into history.
    Scroll(i32),
    ScrollToBottom,
    /// Scrolls until the position is visible.
    ScrollTo(Pos),
    /// Scrolls to this many rows back from the live screen.
    ScrollToOffset(u32),
}

impl TermAct {
    /// The act's name in the log.
    pub(crate) fn what(&self) -> &'static str {
        match self {
            Self::Resize { .. } => "resize",
            Self::Scroll(_) => "scroll",
            Self::ScrollToBottom => "scroll to bottom",
            Self::ScrollTo(_) => "scroll to",
            Self::ScrollToOffset(_) => "scroll to offset",
        }
    }
}

/// Whether an op may run now ([`OpTurn::ready`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ready {
    Run,
    /// Another window has the terminal: the op is dropped.
    Gone,
}

/// Which window's ops may run on one terminal, set by the router and asked by the sessions. The router and every op of
/// the terminal share one.
///
/// [`ready`](Self::ready) is asked only under the terminal's lock, so the answer holds for what the op then does:
/// - The router says [`held_by(B)`](Self::held_by) before it takes a command of window B for the terminal, so before
///   B's op is handed over. Once an op of B has had the lock, whoever takes the lock next sees B, or a window after it.
///   So an op of A, the window before, either ran before B's or is dropped.
/// - Asked before the lock, an op of A could be told to run, wait for the lock behind B's op and undo it.
///
/// Every access is `Relaxed`. The order above does not come from the atomic: the router's store happens before its send
/// on the session's channel, that before the session's hold of the lock, and that before the next hold. A load that a
/// store happens before gives that store's value or a later one.
#[derive(Debug, Default)]
pub(crate) struct OpTurn {
    /// The window that has, or last had, the terminal; 0 before the first (the listener numbers windows from 1).
    holder: AtomicU64,
}

impl OpTurn {
    /// Window `w` has the terminal from now on: the ops of every other window are dropped. A window that loses the
    /// terminal to none, as one that detaches, keeps the turn, so its last ops still apply.
    pub(crate) fn held_by(&self, w: WindowId) {
        self.holder.store(w.get(), Ordering::Relaxed);
    }

    /// Whether an op of window `w` may run now. Asked only under the terminal's lock (see the type). It tells windows
    /// apart, not stays: the ops of a window that lost the terminal and has it again run.
    pub(crate) fn ready(&self, w: WindowId) -> Ready {
        match self.holder.load(Ordering::Relaxed) {
            0 => Ready::Run,
            holder if holder == w.get() => Ready::Run,
            _ => Ready::Gone,
        }
    }
}

/// One act on one terminal, asked by one window.
pub(crate) struct TermOp {
    term: TerminalId,
    window: WindowId,
    act: TermAct,
    state: SharedTerm,
    /// `None` once the session was told the terminal exited ([`drop_handle`](Self::drop_handle)).
    handle: Option<Weak<dyn TerminalIo>>,
    turn: Arc<OpTurn>,
    /// Who shows the terminal, to wake them once the act is done.
    damage: Arc<DamageMap>,
}

impl TermOp {
    pub(crate) fn new(
        term: TerminalId,
        window: WindowId,
        act: TermAct,
        state: SharedTerm,
        handle: Weak<dyn TerminalIo>,
        turn: Arc<OpTurn>,
        damage: Arc<DamageMap>,
    ) -> Self {
        Self {
            term,
            window,
            act,
            state,
            handle: Some(handle),
            turn,
            damage,
        }
    }

    pub(crate) fn term(&self) -> TerminalId {
        self.term
    }

    /// The window that asked.
    pub(crate) fn window(&self) -> WindowId {
        self.window
    }

    /// The act's name in the log.
    pub(crate) fn what(&self) -> &'static str {
        self.act.what()
    }

    /// The terminal's state, whose lock [`run`](Self::run) needs.
    pub(crate) fn state(&self) -> &SharedTerm {
        &self.state
    }

    /// The terminal's handle; `None` once it has ended. It may be the last copy: dropping that one ends the program
    /// and may take the terminal's lock, so it is never dropped while the lock is held.
    pub(crate) fn handle(&self) -> Option<Arc<dyn TerminalIo>> {
        self.handle.as_ref().and_then(Weak::upgrade)
    }

    /// Lets go of the terminal, which has exited: [`handle`](Self::handle) is `None` from now on, even while another
    /// session still holds a copy for the length of its own op.
    pub(crate) fn drop_handle(&mut self) {
        self.handle = None;
    }

    /// Whether the op may run now. Asked only under the terminal's lock ([`OpTurn`]).
    pub(crate) fn ready(&self) -> Ready {
        self.turn.ready(self.window)
    }

    /// Runs the act on `state`, this op's terminal's own, locked by the caller, with the terminal's handle `io`.
    /// Whether the terminal's damage is to be marked ([`mark_damaged`](Self::mark_damaged)) once the lock is let go:
    /// always for a resize and the relative scrolls, and for the absolute ones when the viewport moved.
    pub(crate) fn run(&self, io: &dyn TerminalIo, state: &mut TermState) -> bool {
        let before = state.viewport_offset();
        match self.act {
            TermAct::Resize { cols, rows } => {
                if let Err(e) = io.resize(state, cols, rows) {
                    tracing::warn!(terminal = self.term.get(), error = %e, "resize failed");
                }
                true
            }
            TermAct::Scroll(delta) => {
                state.scroll(delta);
                true
            }
            TermAct::ScrollToBottom => {
                state.scroll_to_bottom();
                true
            }
            TermAct::ScrollTo(at) => state.scroll_to(at) && state.viewport_offset() != before,
            TermAct::ScrollToOffset(offset) => {
                state.scroll_to_offset(offset);
                state.viewport_offset() != before
            }
        }
    }

    /// Wakes every session that shows the terminal to push what the act changed. Not under the terminal's lock: each
    /// would only wait for it.
    pub(crate) fn mark_damaged(&self) {
        self.damage.mark(self.term);
    }
}

#[cfg(test)]
impl TermOp {
    pub(crate) fn act(&self) -> TermAct {
        self.act
    }
}

#[cfg(test)]
mod tests;
