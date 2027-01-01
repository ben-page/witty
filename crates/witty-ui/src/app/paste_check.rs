//! The glue of [`crate::paste_check`]: a paste reaches a terminal here, sent at once or after the paste dialog's
//! question, with the clipboard request that starts it and the terminal's paste mode it is checked against.

use witty_protocol::{ClientMsg, MAX_PASTE, TerminalId, WireText};

use super::paste_dialog::paste_dialog;
use super::{ClientApp, PasteFrom};
use crate::input::PasteError;
use crate::paste_check::{self, PasteCheck, PasteKind};

impl ClientApp {
    /// Clipboard text arrived; it is pasted only if the paste action asked
    /// for it.
    pub(super) fn paste_text(&mut self, text: &str) {
        let Some((term, kind)) = self.selection.queued_paste_due() else {
            return;
        };
        self.paste_to(term, text, kind);
    }

    /// Asks the clipboard for its text, to be pasted into `term` as `kind` when it arrives.
    pub(super) fn request_paste(&mut self, term: TerminalId, kind: PasteKind) {
        self.selection.queue_paste(term, kind);
        self.ctx
            .send_viewport_cmd(egui::ViewportCommand::RequestPaste);
    }

    /// Pastes `text` into `term` from the window, as [`Self::paste_from`] does.
    pub(super) fn paste_to(&mut self, term: TerminalId, text: &str, kind: PasteKind) {
        self.paste_from(term, text, kind, PasteFrom::Window);
    }

    /// `term`'s paste mode as a paste `from` there sees it: the window's view of it, or the Overview's previewed
    /// screen; off with none, and while the previewed one's is not known (see [`Self::previewed_bracketed`]).
    pub(super) fn paste_mode(&self, term: TerminalId, from: PasteFrom) -> bool {
        match from {
            PasteFrom::Window if self.broadcast.is_some() => self.broadcast_bracketed(),
            PasteFrom::Window | PasteFrom::Drop => self
                .mirror
                .term(term)
                .is_some_and(|v| v.modes.bracketed_paste),
            PasteFrom::OverviewPreview => self.previewed_bracketed(term),
        }
    }

    /// The one way a paste reaches a terminal: trims and checks `text` against `[paste]` and `term`'s paste mode (as
    /// [`Self::paste_mode`] looks it up for `from`), then sends it at once or opens the paste dialog. A paste that must
    /// ask while another dialog is open is not sent; one over `MAX_PASTE` never is.
    pub(super) fn paste_from(
        &mut self,
        term: TerminalId,
        text: &str,
        kind: PasteKind,
        from: PasteFrom,
    ) {
        let bracketed = self.paste_mode(term, from);
        match paste_check::check(text, kind, bracketed, &self.settings.get().paste) {
            Ok(PasteCheck::Send(text)) => self.send_paste(term, kind, text, from),
            Ok(PasteCheck::Ask { text, reasons }) => {
                if !self.open_dialog(paste_dialog(term, kind, from, text, reasons)) {
                    self.show_notice("Not pasted: another dialog is open.".to_owned());
                }
            }
            Err(e @ PasteError::TooLarge { .. }) => self.show_notice(format!("Not pasted: {e}")),
        }
    }

    /// Returns `term` to its live screen and sends it `text` as a `kind` paste; the server frames it for the
    /// program.
    pub(super) fn send_paste(
        &mut self,
        term: TerminalId,
        kind: PasteKind,
        text: WireText<MAX_PASTE>,
        from: PasteFrom,
    ) {
        self.note_paste();
        if from == PasteFrom::Window && self.broadcast.is_some() {
            self.send_broadcast(
                term,
                match kind {
                    PasteKind::Plain => witty_protocol::BroadcastInput::Paste(text),
                    PasteKind::Raw => witty_protocol::BroadcastInput::PasteRaw(text),
                },
            );
            return;
        }
        if from == PasteFrom::Drop && !self.shown_terminal(term) {
            self.show_notice("The drop target is no longer visible.");
            return;
        }
        self.scroll_to_live(term);
        let msg = match kind {
            PasteKind::Plain if from == PasteFrom::Drop => ClientMsg::DropPaths { term, text },
            PasteKind::Plain => ClientMsg::Paste { term, text },
            PasteKind::Raw => ClientMsg::PasteRaw { term, text },
        };
        // The window may have got too narrow for the preview since it was asked.
        self.send_about(term, msg);
    }
}
