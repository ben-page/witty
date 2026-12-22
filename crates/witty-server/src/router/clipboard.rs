//! OSC 52 writes, from the focused terminal only. `[clipboard]
//! program_writes` sends each to its window at once, asks first or drops it.
//! Writes it allows are paced, so a program that floods them cannot fill the
//! window's queue. When it asks, the server holds the bytes until Allow once, and no question
//! survives a disconnect, change of focus, upgrade or timeout.

use super::Router;
use crate::ClipboardWrites;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use witty_core::{TerminalId, WindowId};
use witty_protocol::{MAX_CLIPBOARD_BYTES, ServerMsg, WireText};

#[cfg(test)]
mod tests;

struct Question {
    term: TerminalId,
    request: u64,
    text: WireText<MAX_CLIPBOARD_BYTES>,
    until: Instant,
}

/// The least time between two writes sent to a window without a question.
const PACE: Duration = Duration::from_millis(100);

/// A window that was sent a write without a question less than [`PACE`] ago.
struct Paced {
    until: Instant,
    /// The newest write since, sent at `until`.
    held: Option<(TerminalId, WireText<MAX_CLIPBOARD_BYTES>)>,
}

#[derive(Default)]
pub(super) struct Clipboard {
    pub(super) writes: ClipboardWrites,
    next: u64,
    pending: HashMap<WindowId, Question>,
    paced: HashMap<WindowId, Paced>,
}

impl Clipboard {
    pub(super) fn cancel(&mut self, term: TerminalId) {
        self.pending.retain(|_, q| q.term != term);
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        let held = self.paced.values().filter(|p| p.held.is_some());
        self.pending
            .values()
            .map(|q| q.until)
            .chain(held.map(|p| p.until))
            .min()
    }
}

impl Router {
    // Whether this window still owns the active pane or shows its scratch
    // terminal. Only the window knows which of these has keyboard focus,
    // so it must also check before asking and again before writing.
    fn clipboard_target(&self, w: WindowId, term: TerminalId) -> bool {
        let Some(c) = self.connections.get(w) else {
            return false;
        };
        let Some(shown) = c.shows() else {
            return false;
        };
        if !c.focus.focused
            || c.subscribed()
            || !shown.visible().contains(&term)
            || self.owned(w, term).is_none()
            || self.ending
            || self.takeover.is_active()
            || self.takeover.replaying()
        {
            return false;
        }
        self.model.workspace(shown.workspace).is_some_and(|ws| {
            ws.scratch.is_some_and(|s| s.shown && s.terminal == term)
                || ws
                    .tabs
                    .get(ws.active_tab)
                    .is_some_and(|tab| tab.focused() == Some(term))
        })
    }

    pub(super) fn expire_clipboard(&mut self) {
        self.send_held_clipboard();
        if self.clipboard.pending.is_empty() {
            return;
        }
        let mut pending = std::mem::take(&mut self.clipboard.pending);
        pending.retain(|&w, q| self.now.at < q.until && self.clipboard_target(w, q.term));
        self.clipboard.pending = pending;
    }

    /// Sends each held write that is due, and drops those no longer allowed.
    fn send_held_clipboard(&mut self) {
        if self.clipboard.paced.is_empty() {
            return;
        }
        let allowed = self.clipboard.writes == ClipboardWrites::Allow;
        for (w, mut paced) in std::mem::take(&mut self.clipboard.paced) {
            paced
                .held
                .take_if(|(term, _)| !allowed || !self.clipboard_target(w, *term));
            if self.now.at < paced.until {
                self.clipboard.paced.insert(w, paced);
            } else if let Some((term, text)) = paced.held {
                self.send_clipboard(w, term, text);
            }
        }
    }

    /// Sends an allowed write now, or holds it, in place of one already held,
    /// while the last is less than [`PACE`] old.
    fn send_clipboard(
        &mut self,
        w: WindowId,
        term: TerminalId,
        text: WireText<MAX_CLIPBOARD_BYTES>,
    ) {
        if let Some(paced) = self.clipboard.paced.get_mut(&w)
            && self.now.at < paced.until
        {
            paced.held = Some((term, text));
            return;
        }
        let until = self.now.at + PACE;
        self.clipboard.paced.insert(w, Paced { until, held: None });
        self.connections.send(
            w,
            ServerMsg::ClipboardWrite {
                term: term.into(),
                request: None,
                text,
            },
        );
    }

    /// A program's write: sent, asked about or dropped, as the setting says.
    pub(super) fn program_clipboard(&mut self, term: TerminalId, text: String) {
        let Some(w) = self.connections.holder_of(term) else {
            return;
        };
        if !self.clipboard_target(w, term) {
            return;
        }
        let Ok(text) = WireText::try_new(text) else {
            return;
        };
        match self.clipboard.writes {
            ClipboardWrites::Allow => self.send_clipboard(w, term, text),
            ClipboardWrites::Ask => self.ask_clipboard(w, term, text),
            ClipboardWrites::Deny => {}
        }
    }

    fn ask_clipboard(
        &mut self,
        w: WindowId,
        term: TerminalId,
        text: WireText<MAX_CLIPBOARD_BYTES>,
    ) {
        if self.clipboard.pending.contains_key(&w) {
            return;
        }
        let Ok(bytes) = u32::try_from(text.len()) else {
            return;
        };
        self.clipboard.next = self.clipboard.next.wrapping_add(1);
        let request = self.clipboard.next;
        self.clipboard.pending.insert(
            w,
            Question {
                term,
                request,
                text,
                until: self.now.at + Duration::from_secs(15),
            },
        );
        self.connections.send(
            w,
            ServerMsg::ClipboardQuestion {
                term: term.into(),
                request,
                bytes,
            },
        );
    }

    pub(super) fn answer_clipboard(&mut self, w: WindowId, request: u64, allow: bool) {
        if self
            .clipboard
            .pending
            .get(&w)
            .is_none_or(|q| q.request != request)
        {
            return;
        }
        let Some(q) = self.clipboard.pending.remove(&w) else {
            return;
        };
        if allow && self.now.at < q.until && self.clipboard_target(w, q.term) {
            self.connections.send(
                w,
                ServerMsg::ClipboardWrite {
                    term: q.term.into(),
                    request: Some(request),
                    text: q.text,
                },
            );
        }
    }
}
