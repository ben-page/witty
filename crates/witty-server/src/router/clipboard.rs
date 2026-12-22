//! Only the focused terminal's window may release a single OSC 52 write.
//! The server holds the bytes until Allow once. No question survives a
//! disconnect, change of focus, upgrade or timeout.

use super::Router;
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

#[derive(Default)]
pub(super) struct Clipboard {
    next: u64,
    pending: HashMap<WindowId, Question>,
}

impl Clipboard {
    pub(super) fn cancel(&mut self, term: TerminalId) {
        self.pending.retain(|_, q| q.term != term);
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        self.pending.values().map(|q| q.until).min()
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
        if self.clipboard.pending.is_empty() {
            return;
        }
        let mut pending = std::mem::take(&mut self.clipboard.pending);
        pending.retain(|&w, q| self.now.at < q.until && self.clipboard_target(w, q.term));
        self.clipboard.pending = pending;
    }

    pub(super) fn ask_clipboard(&mut self, term: TerminalId, text: String) {
        let Some(w) = self.connections.holder_of(term) else {
            return;
        };
        if self.clipboard.pending.contains_key(&w) || !self.clipboard_target(w, term) {
            return;
        }
        let Ok(text) = WireText::try_new(text) else {
            return;
        };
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
                    request,
                    text: q.text,
                },
            );
        }
    }
}
