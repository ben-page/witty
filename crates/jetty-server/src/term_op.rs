//! A scroll or a resize of one terminal, as the router hands it to the session of the window that asked
//! (`crate::session`), which runs it under the terminal's lock. The router only checks that the window may reach the
//! terminal: the wait for the lock is the asking window's alone.
//!
//! An op carries all it needs of its terminal, so it applies to one its window does not show: a background tab, a
//! hidden scratch terminal, one that another window previews. It does not keep the terminal alive. The router's copy
//! of the handle does, and letting go of a terminal's last handle ends its program.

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

/// One act on one terminal, asked by one window.
pub(crate) struct TermOp {
    term: TerminalId,
    window: WindowId,
    act: TermAct,
    state: SharedTerm,
    /// `None` once the session was told the terminal exited ([`drop_handle`](Self::drop_handle)).
    handle: Option<Weak<dyn TerminalIo>>,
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
        damage: Arc<DamageMap>,
    ) -> Self {
        Self {
            term,
            window,
            act,
            state,
            handle: Some(handle),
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
