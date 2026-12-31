//! Host input (keys, text, paste, focus and mouse), turned into the bytes a program receives with the
//! terminal's input modes and written to its PTY. It never waits for the terminal's lock: the modes are the copy
//! published as that lock was last let go. The router writes every input itself, one message at a time, so a
//! program reads input whole and in the order the router got it.

mod broadcast;

use witty_core::{StatusInput, TerminalId as CoreTerminalId, WindowId};
use witty_protocol::{KeyCode, KeyEvent, KeyKind, KeyName, MouseEvent, TerminalId};
use witty_term::InputModes;
use witty_term::ports::TerminalIo;

use super::Router;
use super::commands::Reach;

impl Router {
    /// Encodes one input event for terminal `term` of window `w` and writes the bytes. `true` when bytes were
    /// written. A terminal `w` cannot `reach`, or whose encoder panicked, is left alone (see `guarded_in`).
    fn encode_and_write(
        &mut self,
        reach: Reach,
        w: WindowId,
        term: TerminalId,
        what: &'static str,
        encode: impl FnOnce(&InputModes, &mut Vec<u8>),
    ) -> bool {
        self.guarded_in(reach, w, term.into(), what, |h| write_encoded(h, encode))
            .unwrap_or(false)
    }

    /// Records user activity on `term` for input that produced bytes; `enter` for the Enter key alone.
    fn typed(&mut self, term: TerminalId, wrote: bool, enter: bool) {
        if wrote {
            let t = CoreTerminalId::from(term);
            self.status_input(t, StatusInput::UserInput);
            self.typed_to_agent(t, enter);
        }
    }

    /// The clock for a key's stamp, read before its bytes are encoded and queued so the stamp does not
    /// include the encode and the queueing; `None` (no clock read) while the latency trace is off.
    fn key_clock(&self) -> Option<u64> {
        self.latency.on().then(witty_platform::monotonic_ns)
    }

    /// Stamps a key at `at` (from [`Self::key_clock`]) if its bytes were queued for `term`, for the latency
    /// trace (see `crate::latency`).
    fn stamp_key(&self, term: TerminalId, wrote: bool, at: Option<u64>) {
        if let (true, Some(at)) = (wrote, at) {
            self.latency.key(CoreTerminalId::from(term), at);
        }
    }

    pub(super) fn key(&mut self, w: WindowId, term: TerminalId, event: &KeyEvent) {
        let at = self.key_clock();
        let wrote = self.encode_and_write(Reach::Shown, w, term, "key", |modes, out| {
            modes.encode_key(event, out);
        });
        let pressed = wrote && event.kind != KeyKind::Release;
        self.stamp_key(term, pressed, at);
        self.typed(term, pressed, is_enter(event));
    }

    pub(super) fn text(&mut self, w: WindowId, term: TerminalId, text: &str) {
        let at = self.key_clock();
        let wrote = self.encode_and_write(Reach::Shown, w, term, "text", |modes, out| {
            modes.encode_text(text, out);
        });
        self.stamp_key(term, wrote, at);
        self.typed(term, wrote, false);
    }

    pub(super) fn paste(&mut self, w: WindowId, term: TerminalId, text: &str) {
        let wrote = self.encode_and_write(Reach::Shown, w, term, "paste", |modes, out| {
            modes.encode_paste(text, out);
        });
        self.typed(term, wrote, false);
    }

    /// A paste that keeps control characters (the Paste Raw command).
    pub(super) fn paste_raw(&mut self, w: WindowId, term: TerminalId, text: &str) {
        let wrote = self.encode_and_write(Reach::Shown, w, term, "paste raw", |modes, out| {
            modes.encode_paste_raw(text, out);
        });
        self.typed(term, wrote, false);
    }

    pub(super) fn focus_report(&mut self, w: WindowId, term: TerminalId, focused: bool) {
        self.encode_and_write(Reach::Shown, w, term, "focus", |modes, out| {
            modes.encode_focus(focused, out);
        });
    }

    /// A mouse event from window `w` for `term`; a press reported to the
    /// program is held until its release (see `held_presses`).
    pub(super) fn mouse(&mut self, w: WindowId, term: TerminalId, event: MouseEvent) {
        let t = CoreTerminalId::from(term);
        let wrote = self.guarded_in(Reach::Workspace, w, t, "mouse", |h| {
            write_encoded(h, |modes, out| modes.encode_mouse(&event, out))
        });
        if let Some(wrote) = wrote {
            self.held_presses.note(w, t, event, wrote);
        }
    }

    /// Releases every held press whose window can no longer reach its
    /// terminal (the tab moved to another window or workspace, the window
    /// switched workspace or closed): the release is encoded and written to
    /// the terminal directly, since its window cannot send it. A press whose
    /// terminal is gone or stopped after a panic is dropped unwritten. Run
    /// after every loop turn except while an upgrade runs, and as one
    /// begins: a press lost during an upgrade is released after an abort,
    /// never after a success. Nothing to do (and no allocation) while no
    /// press is held.
    pub(super) fn release_lost_presses(&mut self) {
        if self.held_presses.is_empty() {
            return;
        }
        // Taken out so the reach check can read the router; nothing below
        // notes a press (checked before it goes back).
        let mut held = std::mem::take(&mut self.held_presses);
        while let Some(lost) = held.take_lost(|w, t| self.owned(w, t).is_some()) {
            if self.terminals.is_stopped(lost.term) {
                continue;
            }
            let release = lost.release();
            self.guarded_term(lost.term, "mouse", |h| {
                write_encoded(h, |modes, out| modes.encode_mouse(&release, out))
            });
        }
        debug_assert!(
            self.held_presses.is_empty(),
            "a press was noted while the held presses were taken out"
        );
        self.held_presses = held;
    }
}

/// Whether `event` is a press of the Enter key with no modifier held. The locks do not count, nor does a key held down:
/// it was pressed for what was on the screen before.
fn is_enter(event: &KeyEvent) -> bool {
    /// Shift, alt, ctrl, super, hyper and meta ([`KeyEvent::mods`]).
    const HELD: u8 = 0b0011_1111;
    event.kind == KeyKind::Press
        && matches!(event.key, KeyCode::Named(KeyName::Enter | KeyName::KpEnter))
        && event.mods & HELD == 0
}

/// Encodes input with `encode` from terminal `h`'s published input modes and
/// writes the bytes. `true` when bytes were written.
fn write_encoded(h: &dyn TerminalIo, encode: impl FnOnce(&InputModes, &mut Vec<u8>)) -> bool {
    let mut bytes = Vec::new();
    encode(&h.shared().input_modes(), &mut bytes);
    if bytes.is_empty() {
        return false;
    }
    h.write(bytes);
    true
}

#[cfg(test)]
mod tests;
