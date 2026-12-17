//! The text selection of one terminal (pure positions, no screen access),
//! and the window's selection state around it ([`SelectionState`]).

use std::collections::VecDeque;

use witty_protocol::{Pos, PosRange, TerminalId};

use crate::paste_check::PasteKind;

/// How the selection grows while dragging.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelKind {
    /// Cell by cell.
    Cell,
    /// From a double-click: the double-clicked word stays selected whole,
    /// and the far end follows the pointer by cell (see
    /// [`Selection::drag_to`]).
    Word,
    /// Whole lines.
    Line,
    /// The rectangle with the anchor and the head as corners (Ctrl+Alt+drag).
    Block,
}

/// A selection in one terminal. Ends are [`Pos`]itions: they name the same
/// text while output streams and across a resize, until the engine evicts
/// it. The app clears a selection that stops naming its text (see
/// [`crate::term_view::TermView::selection_survives`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    /// The terminal the selection is in.
    pub term: TerminalId,
    /// Where the selection started.
    pub anchor: Pos,
    /// Where it currently ends (may be before the anchor).
    pub head: Pos,
    /// How it grows.
    pub kind: SelKind,
    /// The double-clicked word a [`SelKind::Word`] selection keeps whole,
    /// once the server has found it; `None` for the other kinds.
    pub word: Option<PosRange>,
}

impl Selection {
    /// A cell selection of one position (a click before any drag).
    #[must_use]
    pub fn new(term: TerminalId, at: Pos) -> Self {
        Self {
            term,
            anchor: at,
            head: at,
            kind: SelKind::Cell,
            word: None,
        }
    }

    /// Moves the far end to `at`, the cell under a dragging pointer. A word
    /// selection whose word is known keeps that word whole: `at` before it
    /// selects from `at` to the word's end, after it from the word's start
    /// to `at`, inside it just the word.
    pub fn drag_to(&mut self, at: Pos) {
        let Some(word) = self.word.filter(|_| self.kind == SelKind::Word) else {
            self.head = at;
            return;
        };
        (self.anchor, self.head) = if at < word.start {
            (word.end, at)
        } else if at > word.end {
            (word.start, at)
        } else {
            (word.start, word.end)
        };
    }

    /// True for a cell or block selection that has not moved off its anchor.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        matches!(self.kind, SelKind::Cell | SelKind::Block) && self.anchor == self.head
    }

    /// True for a rectangular selection: its text is one line per row, cut
    /// at the corners' columns.
    #[must_use]
    pub fn is_block(&self) -> bool {
        self.kind == SelKind::Block
    }

    /// The selected span, ordered, both ends included. A line selection
    /// spans whole logical lines: offset 0 to `u32::MAX`, which the server
    /// clamps to the line's end.
    #[must_use]
    pub fn range(&self) -> PosRange {
        let (start, end) = if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        };
        if self.kind == SelKind::Line {
            PosRange::new(
                Pos::new(start.screen, start.line, 0),
                Pos::new(end.screen, end.line, u32::MAX),
            )
        } else {
            PosRange::new(start, end)
        }
    }

    /// [`range`](Self::range) with its start clamped to `oldest`, the oldest
    /// position the screen still holds: a line selection floors its start
    /// to offset 0, which is before `oldest` when eviction took the first
    /// rows of the line. A range wholly before `oldest`, or on another
    /// screen, is returned as is (it names evicted text).
    #[must_use]
    pub fn range_within(&self, oldest: Pos) -> PosRange {
        let mut range = self.range();
        if range.start.screen == oldest.screen && range.start < oldest && range.end >= oldest {
            range.start = oldest;
        }
        range
    }

    /// Turns this into a word selection over the span the server found. A
    /// drag that moved the head before the span arrived keeps its head:
    /// the selection runs from it to the word's far end.
    pub fn apply_span(&mut self, range: PosRange) {
        self.kind = SelKind::Word;
        self.word = Some(range);
        self.drag_to(self.head);
    }
}

/// Where a requested text goes when the server answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CopyTarget {
    Clipboard,
    Primary,
}

/// The window's selection: the selection itself, the word-span request whose
/// answer is still wanted, who asked for each outstanding `SelectRange`, and
/// the paste waiting for the clipboard's text. [`SelectionState`] is their
/// one writer; a reconnect replaces it whole (the new server answers none
/// of the old requests).
#[derive(Debug, Default)]
pub(crate) struct SelectionState {
    selection: Option<Selection>,
    /// The word-span request whose answer is still wanted: its terminal and id.
    pending_span: Option<(TerminalId, u32)>,
    /// Who asked for each outstanding `SelectRange`, in request order: the
    /// server answers every request exactly once, in order.
    copy_targets: VecDeque<CopyTarget>,
    /// The terminal (and kind of paste) the clipboard text asked for will go to.
    paste: Option<(TerminalId, PasteKind)>,
}

impl SelectionState {
    /// The selection, if any.
    pub(crate) fn current(&self) -> Option<&Selection> {
        self.selection.as_ref()
    }

    /// The selection, to change in place (a drag, a word span).
    pub(crate) fn current_mut(&mut self) -> Option<&mut Selection> {
        self.selection.as_mut()
    }

    /// Whether there is a selection.
    pub(crate) fn is_some(&self) -> bool {
        self.selection.is_some()
    }

    /// Makes `selection` the selection (`None`: no selection).
    pub(crate) fn set(&mut self, selection: Option<Selection>) {
        self.selection = selection;
    }

    /// Drops the selection.
    pub(crate) fn clear(&mut self) {
        self.selection = None;
    }

    /// A word span was asked of the server for `term`, as request `id`: its
    /// answer is the one wanted, and any earlier request's is not.
    pub(crate) fn span_requested(&mut self, term: TerminalId, id: u32) {
        self.pending_span = Some((term, id));
    }

    /// No word-span answer is wanted any more.
    pub(crate) fn forget_span(&mut self) {
        self.pending_span = None;
    }

    /// Whether a word-span answer is still wanted.
    pub(crate) fn span_pending(&self) -> bool {
        self.pending_span.is_some()
    }

    /// Whether a `Span` answer is the one wanted: it is for the pending
    /// request, which is then done. Any other answer changes nothing.
    pub(crate) fn span_answered(&mut self, term: TerminalId, request: u32) -> bool {
        span_answer(&mut self.pending_span, term, request)
    }

    /// A `SelectRange` was sent for `target`.
    pub(crate) fn copy_requested(&mut self, target: CopyTarget) {
        self.copy_targets.push_back(target);
    }

    /// The server's answer to the oldest outstanding `SelectRange`: its
    /// target and the text, or `None` for an empty answer (it consumes its
    /// target) or one nobody asked for.
    pub(crate) fn copy_answered(&mut self, text: String) -> Option<(CopyTarget, String)> {
        route_selected_text(&mut self.copy_targets, text)
    }

    /// The clipboard's text is asked for, to be pasted into `term` as `kind`.
    pub(crate) fn queue_paste(&mut self, term: TerminalId, kind: PasteKind) {
        self.paste = Some((term, kind));
    }

    /// The paste waiting for the clipboard's text, now due: it is no longer
    /// queued.
    pub(crate) fn queued_paste_due(&mut self) -> Option<(TerminalId, PasteKind)> {
        self.paste.take()
    }

    /// The paste still queued after `after` decides on it (the search bar or
    /// select mode took an event).
    pub(crate) fn update_queued_paste(
        &mut self,
        after: impl FnOnce(Option<(TerminalId, PasteKind)>) -> Option<(TerminalId, PasteKind)>,
    ) {
        self.paste = after(self.paste);
    }
}

#[cfg(test)]
impl SelectionState {
    /// The word-span request whose answer is still wanted.
    pub(crate) fn pending_span(&self) -> Option<(TerminalId, u32)> {
        self.pending_span
    }

    /// The paste waiting for the clipboard's text.
    pub(crate) fn queued_paste(&self) -> Option<(TerminalId, PasteKind)> {
        self.paste
    }
}

/// Whether a `Span` answer is the one wanted: it is for the pending request,
/// which is then done. Any other answer leaves `pending` as it was.
fn span_answer(pending: &mut Option<(TerminalId, u32)>, term: TerminalId, request: u32) -> bool {
    if *pending == Some((term, request)) {
        *pending = None;
        true
    } else {
        false
    }
}

/// Pops the target the answer belongs to; empty text consumes its target
/// but sets nothing.
fn route_selected_text(
    targets: &mut VecDeque<CopyTarget>,
    text: String,
) -> Option<(CopyTarget, String)> {
    let target = targets.pop_front()?;
    (!text.is_empty()).then_some((target, text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use witty_protocol::ScreenView;

    fn p(line: u64, offset: u32) -> Pos {
        Pos::new(ScreenView::Primary, line, offset)
    }

    fn sel(anchor: Pos, head: Pos, kind: SelKind) -> Selection {
        Selection {
            term: TerminalId::from(1),
            anchor,
            head,
            kind,
            word: None,
        }
    }

    #[test]
    fn span_answer_applies_only_to_the_pending_request() {
        let t = TerminalId::from(1);
        let mut pending = Some((t, 7));
        assert!(!span_answer(&mut pending, t, 6), "an older request");
        assert!(
            !span_answer(&mut pending, TerminalId::from(2), 7),
            "another terminal"
        );
        assert_eq!(pending, Some((t, 7)));
        assert!(span_answer(&mut pending, t, 7));
        assert_eq!(pending, None);
        assert!(!span_answer(&mut pending, t, 7), "answered once");
    }

    #[test]
    fn answers_go_to_their_targets_in_order() {
        let mut q = VecDeque::from([CopyTarget::Primary, CopyTarget::Clipboard]);
        assert_eq!(
            route_selected_text(&mut q, "a".into()),
            Some((CopyTarget::Primary, "a".into()))
        );
        assert_eq!(
            route_selected_text(&mut q, "b".into()),
            Some((CopyTarget::Clipboard, "b".into()))
        );
        assert!(q.is_empty());
    }

    #[test]
    fn empty_answers_still_consume_a_target() {
        let mut q = VecDeque::from([CopyTarget::Primary, CopyTarget::Clipboard]);
        assert_eq!(route_selected_text(&mut q, String::new()), None);
        assert_eq!(
            route_selected_text(&mut q, "b".into()),
            Some((CopyTarget::Clipboard, "b".into()))
        );
    }

    #[test]
    fn range_orders_the_ends() {
        let range = PosRange::new(p(7, 3), p(8, 1));
        assert_eq!(sel(p(8, 1), p(7, 3), SelKind::Cell).range(), range);
        assert_eq!(sel(p(7, 3), p(8, 1), SelKind::Cell).range(), range);
    }

    #[test]
    fn range_within_clamps_the_start_to_the_oldest_position() {
        let s = sel(p(7, 3), p(8, 1), SelKind::Line);
        assert_eq!(
            s.range_within(p(7, 3)),
            PosRange::new(p(7, 3), p(8, u32::MAX))
        );
        assert_eq!(s.range_within(p(7, 0)), s.range());
        assert_eq!(s.range_within(p(9, 0)), s.range(), "wholly evicted");
        let alt = Pos::new(ScreenView::Alternate, 0, 0);
        assert_eq!(s.range_within(alt), s.range(), "another screen");
    }

    #[test]
    fn line_range_spans_whole_logical_lines() {
        let s = sel(p(7, 3), p(8, 1), SelKind::Line);
        assert_eq!(s.range(), PosRange::new(p(7, 0), p(8, u32::MAX)));
    }

    #[test]
    fn apply_span_sets_a_word_selection() {
        let mut s = Selection::new(TerminalId::from(1), p(7, 6));
        s.apply_span(PosRange::new(p(7, 4), p(7, 10)));
        assert_eq!(
            (s.anchor, s.head, s.kind),
            (p(7, 4), p(7, 10), SelKind::Word)
        );
    }

    #[test]
    fn a_word_drag_keeps_the_word_whole() {
        let mut s = Selection::new(TerminalId::from(1), p(7, 6));
        s.apply_span(PosRange::new(p(7, 4), p(7, 10)));
        s.drag_to(p(7, 1));
        assert_eq!(s.range(), PosRange::new(p(7, 1), p(7, 10)), "before");
        s.drag_to(p(8, 2));
        assert_eq!(s.range(), PosRange::new(p(7, 4), p(8, 2)), "after");
        s.drag_to(p(7, 5));
        assert_eq!(s.range(), PosRange::new(p(7, 4), p(7, 10)), "inside");
    }

    #[test]
    fn a_span_after_a_drag_keeps_the_head() {
        let mut s = Selection::new(TerminalId::from(1), p(7, 6));
        s.kind = SelKind::Word;
        s.drag_to(p(7, 1));
        assert_eq!(s.range(), PosRange::new(p(7, 1), p(7, 6)), "by cell");
        s.apply_span(PosRange::new(p(7, 4), p(7, 10)));
        assert_eq!(s.range(), PosRange::new(p(7, 1), p(7, 10)));
    }

    #[test]
    fn block_click_without_drag_is_empty() {
        let mut s = sel(p(0, 3), p(0, 3), SelKind::Block);
        assert!(s.is_empty() && s.is_block());
        s.head = p(2, 1);
        assert!(!s.is_empty());
        // A block's range orders its corners like any other selection; the
        // columns stay each corner's own.
        assert_eq!(s.range(), PosRange::new(p(0, 3), p(2, 1)));
    }

    #[test]
    fn click_without_drag_is_empty() {
        let mut s = Selection::new(TerminalId::from(1), p(0, 3));
        assert!(s.is_empty());
        s.head = p(0, 4);
        assert!(!s.is_empty());
    }
}
