//! Text requests: asking the server for the selected text, the word around a
//! click, and selecting a terminal's whole scrollback. `next_request` has
//! one writer here, [`ClientApp::next_request_id`].

use witty_protocol::{ClientMsg, Pos, SpanKind, TerminalId, WireText};

use super::ClientApp;
use crate::selection::{CopyTarget, SelKind, Selection};

impl ClientApp {
    /// Copies an activity output's selection, which the window holds, if
    /// one has a selection; otherwise asks the server for the terminal's
    /// selected text, copied when it arrives. The terminal's selection names
    /// positions, so output arriving meanwhile cannot shift it.
    pub(super) fn copy(&mut self) {
        if let Some(text) = self
            .activity_outputs
            .selected_text(self.mirror.activity_panels(), self.messages.feed())
        {
            let text = text.to_owned();
            self.set_clipboard(CopyTarget::Clipboard, text);
            return;
        }
        let Some(sel) = self.selection.current().cloned() else {
            return;
        };
        self.request_text(&sel, CopyTarget::Clipboard);
    }

    /// Queues `target` for the answer and asks the server for the text of
    /// `sel`. Every `SelectRange` goes through here: answers arrive once
    /// each, in order, and `SelectedText` pops the queue.
    pub(super) fn request_text(&mut self, sel: &Selection, target: CopyTarget) {
        if self.mirror.term(sel.term).is_none() {
            return;
        }
        let Some(v) = self.mirror.term(sel.term) else {
            return;
        };
        // No range starts before what the engine still holds: it answers
        // such a start with nothing.
        let range = sel.range_within(v.oldest);
        self.selection.copy_requested(target);
        self.send(ClientMsg::SelectRange {
            term: sel.term,
            range,
            block: sel.is_block(),
        });
    }

    /// The id for the next `Span` or `LinkAt` request: each request this
    /// window makes carries its own.
    pub(super) fn next_request_id(&mut self) -> u32 {
        let request = self.next_request;
        self.next_request = request.wrapping_add(1);
        request
    }

    /// Asks the server for the word around `at` with the configured word
    /// characters (the loader caps them to fit the request);
    /// the selection state remembers which answer is wanted
    /// ([`SelectionState::span_requested`](crate::selection::SelectionState::span_requested)).
    pub(super) fn request_span(&mut self, term: TerminalId, at: Pos) {
        // The config keeps `word_chars` within the wire's cap.
        let word_chars = match WireText::try_new(self.settings.get().selection.word_chars.as_str())
        {
            Ok(word_chars) => word_chars,
            Err(e) => {
                self.show_notice(format!("Not selected: {e}"));
                return;
            }
        };
        let request = self.next_request_id();
        self.selection.span_requested(term, request);
        self.send(ClientMsg::Span {
            term,
            request,
            at,
            kind: SpanKind::Word,
            word_chars,
        });
    }

    pub(super) fn select_all(&mut self, term: TerminalId) {
        let Some(v) = self.mirror.term(term) else {
            return;
        };
        let Some(last) = v.row_starts.last() else {
            return;
        };
        let sel = Selection {
            term,
            anchor: v.oldest,
            head: Pos::new(last.screen, last.line, u32::MAX),
            kind: SelKind::Line,
            word: None,
        };
        self.selection.forget_span();
        // A drag still under way would move the new selection's head.
        self.pointer.end_selection_drag();
        // The selection made last is the one copied.
        self.activity_outputs.end_selection();
        self.selection.set(Some(sel.clone()));
        self.request_text(&sel, CopyTarget::Primary);
    }
}
