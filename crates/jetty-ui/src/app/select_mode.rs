//! Select mode in the window: entering and ending it (one mode at a time),
//! giving it every input event while it is on, applying its rows
//! owed after a scroll, drawing its cursor over the program's, and the hint
//! over its terminal's pane (an overlay: it never resizes the panes). The
//! model is [`crate::select_mode`].

use egui::Ui;
use jetty_protocol::{ClientMsg, CursorShape, CursorView, Pos, TerminalId};

use super::ClientApp;
use super::search::pending_paste_after;
use crate::cell::Cell;
use crate::key_mode::KeyMode;
use crate::key_units::KeyUnit;
use crate::select_mode::{SelectInput, SelectMode, SelectOutcome, SelectView, start_pos};
use crate::selection::CopyTarget;
use crate::term_view::TermView;
use crate::term_view::cell_of;

/// The hint shown over the pane while select mode is on.
const HINT: &str = "Select Mode — arrows move, Shift extends, Enter copies, Esc exits";

impl ClientApp {
    /// Turns select mode on in `term`, ending the other modes, with
    /// its cursor on the terminal cursor's cell (or the last row's start
    /// when that is hidden or off screen). On already, or with no screen to
    /// select from yet, nothing changes.
    pub(super) fn enter_select_mode(&mut self, term: TerminalId) {
        if self.select_mode_in(term) {
            return;
        }
        let Some(v) = self.mirror.term(term) else {
            return;
        };
        let c = v.program_cursor;
        let at = c.visible.then_some(Cell {
            row: c.row,
            col: c.col,
        });
        let Some(start) = start_pos(&v.row_starts, v.grid.cols(), at) else {
            return;
        };
        self.enter_mode(KeyMode::Select(SelectMode::new(term, start)));
        self.selection.forget_span();
        // A drag still under way would fight the mode over the selection.
        self.pointer.end_selection_drag();
        self.selection.clear();
        // The selection the mode makes is the one copied.
        self.activity_outputs.end_selection();
    }

    /// Whether select mode is on in `term`.
    pub(super) fn select_mode_in(&self, term: TerminalId) -> bool {
        self.mode.select().is_some_and(|m| m.term == term)
    }

    /// Whether select mode `mode`'s cursor text is gone: its terminal has no
    /// view, or the text left the screen (a screen switch or eviction). See
    /// [`Self::end_stale_mode`].
    pub(super) fn select_text_gone(&self, mode: &SelectMode) -> bool {
        self.mirror.term(mode.term).is_none_or(|v| {
            mode.text_gone(&select_view(v, &self.settings.get().selection.word_chars))
        })
    }

    /// Gives `unit` to select mode: `true` while the mode is on (it takes
    /// every unit, a press's text with it, so none reaches a terminal or a
    /// shortcut).
    pub(super) fn select_event(&mut self, unit: &KeyUnit<'_>) -> bool {
        let ev = unit.event;
        let Some(mode) = self.mode.select_mut() else {
            return false;
        };
        self.selection
            .update_queued_paste(|paste| pending_paste_after(ev, paste));
        let term = mode.term;
        let Some(v) = self.mirror.term(term) else {
            self.leave_select_mode();
            return true;
        };
        let input = SelectInput {
            bindings: &self.bindings,
            view: select_view(v, &self.settings.get().selection.word_chars),
            now: self.ctx.input(|i| i.time),
        };
        let outcome = mode.key(ev, &input);
        self.carry_out_select(term, outcome);
        true
    }

    /// After an update to `term` was applied: lets select mode apply the
    /// moves it owes (or ask for the scroll or reveal they still need), and
    /// keeps the selection in step: with the window's selection gone (the
    /// update dropped it because a program rewrote its text, the screen
    /// switched or its text was evicted), the mode's anchor goes too. A
    /// queued Shift move (one that waited on a scroll) then takes a new
    /// anchor where the cursor is when it runs, so the selection starts
    /// again from there.
    pub(super) fn select_mode_updated(&mut self, term: TerminalId) {
        let Some(mode) = self.mode.select_mut().filter(|m| m.term == term) else {
            return;
        };
        let Some(v) = self.mirror.term(term) else {
            return;
        };
        if !self.selection.is_some() {
            mode.selection_dropped();
        }
        let outcome = mode.on_view(
            &select_view(v, &self.settings.get().selection.word_chars),
            self.ctx.input(|i| i.time),
        );
        self.carry_out_select(term, outcome);
    }

    /// Once a frame: a scroll or reveal select mode is waiting on that has
    /// passed its deadline expires; a frame is asked for at the
    /// next deadline, so expiry needs no input.
    pub(super) fn tick_select_mode(&mut self) {
        let Some(mode) = self.mode.select_mut() else {
            return;
        };
        let term = mode.term;
        let Some(v) = self.mirror.term(term) else {
            return;
        };
        let now = self.ctx.input(|i| i.time);
        let outcome = mode.tick(
            &select_view(v, &self.settings.get().selection.word_chars),
            now,
        );
        let deadline = mode.deadline();
        self.carry_out_select(term, outcome);
        if let Some(at) = deadline {
            let wait = (at - now).max(0.0);
            self.ctx
                .request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
    }

    /// The user scrolled `term`'s viewport (the wheel): a scroll or reveal
    /// select mode is waiting on settles now, so the mode never scrolls
    /// against the user.
    pub(super) fn select_mode_wheel(&mut self, term: TerminalId) {
        let Some(mode) = self.mode.select_mut().filter(|m| m.term == term) else {
            return;
        };
        let Some(v) = self.mirror.term(term) else {
            return;
        };
        let outcome =
            mode.viewport_moved(&select_view(v, &self.settings.get().selection.word_chars));
        self.carry_out_select(term, outcome);
    }

    /// Does what select mode asked for: shows its selection, scrolls or
    /// reveals its cursor, copies, or leaves.
    fn carry_out_select(&mut self, term: TerminalId, outcome: SelectOutcome) {
        let selection = self.mode.select().and_then(SelectMode::selection);
        match outcome {
            SelectOutcome::Consumed => {}
            SelectOutcome::Moved => self.selection.set(selection),
            SelectOutcome::Scroll(rows) => {
                self.selection.set(selection);
                self.scroll(term, Some(rows));
            }
            SelectOutcome::Reveal(at) => {
                self.selection.set(selection);
                self.send(ClientMsg::ScrollTo { term, at });
            }
            SelectOutcome::Copy(sel) => {
                self.request_text(&sel, CopyTarget::Clipboard);
                self.leave_select_mode();
            }
            SelectOutcome::Exit => self.leave_select_mode(),
        }
    }

    /// A pointer press in a pane ends select mode, dropping its selection:
    /// the mouse takes over.
    pub(super) fn end_select_mode_on_press(&mut self) {
        self.leave_select_mode();
    }

    /// Leaves select mode, dropping its selection (every way out does: Esc,
    /// a copy, a press, a mode ending it, focus loss).
    fn leave_select_mode(&mut self) {
        if self.mode.select().is_some() {
            self.end_mode();
        }
    }

    /// Draws select mode's cursor over its terminal's grid, and every other
    /// terminal's own cursor (the program's, which the mode never changes;
    /// the input method's caret while a preedit is drawn there).
    pub(super) fn update_select_cursor(&mut self) {
        let mode = self.mode.select();
        for (t, v) in self.mirror.terms_mut() {
            match mode.filter(|m| m.term == t) {
                Some(m) => v.grid.cursor = mode_cursor(m.cursor, &v.row_starts, v.grid.cols()),
                // The preedit overlay put the cursor at the caret.
                None if v.preedit_drawn() => {}
                None => v.grid.cursor = v.program_cursor,
            }
        }
    }

    /// Draws the hint at its pane's top-right corner.
    pub(super) fn draw_select_hint(&self, ui: &Ui) {
        let Some(mode) = self.mode.select() else {
            return;
        };
        self.pane_overlay(ui, mode.term, "jetty-select-hint", |ui| {
            ui.label(HINT);
        });
    }
}

/// What select mode reads of `v`, with the configured word characters.
fn select_view<'a>(v: &'a TermView, word_chars: &'a str) -> SelectView<'a> {
    SelectView {
        row_starts: &v.row_starts,
        cols: v.grid.cols(),
        cells: v.grid.cells(),
        viewport_offset: v.viewport_offset,
        history: v.history,
        oldest: v.oldest,
        word_chars,
    }
}

/// Select mode's cursor at `pos` as the grid draws it: a block on its cell,
/// hidden when the cell is not on screen.
fn mode_cursor(pos: Pos, row_starts: &[Pos], cols: u16) -> CursorView {
    match cell_of(pos, row_starts, cols) {
        Some(cell) => CursorView {
            row: cell.row,
            col: cell.col,
            visible: true,
            shape: CursorShape::Block,
        },
        None => CursorView {
            row: 0,
            col: 0,
            visible: false,
            shape: CursorShape::Block,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::FrameIn;
    use super::*;
    use crate::select_mode::SETTLE_SECS;
    use crate::test_events::{press, release, text};
    use jetty_protocol::{Pos, ScreenView};

    fn t(n: u64) -> TerminalId {
        TerminalId::from(n)
    }

    fn p(line: u64, offset: u32) -> Pos {
        Pos::new(ScreenView::Primary, line, offset)
    }

    /// Select mode in terminal 1 of a split, its cursor on line 5 (the
    /// screen's rows start at lines 0 to 23), with the frame's keys run.
    fn in_select_mode() -> ClientApp {
        use super::super::test_support::{split, term_view};
        let mut app = ClientApp::for_test();
        app.show(split(jetty_protocol::SplitDir::Right, t(1), t(2)));
        app.add_term(t(1), term_view(80, 24, 0, 0));
        app.mirror.focus(t(1));
        app.enter_select_mode(t(1));
        match &mut app.mode {
            KeyMode::Select(m) => m.cursor = p(5, 2),
            _ => panic!("select mode is on"),
        }
        app.frame(Vec::new());
        assert!(app.mode.select().is_some());
        app
    }

    #[test]
    fn leaving_the_screen_takes_select_mode_with_it() {
        type Change = fn(&mut TermView);
        let cases: [(&str, Change); 3] = [
            ("screen switch", |v| {
                for (line, s) in (0..).zip(&mut v.row_starts) {
                    *s = Pos::new(ScreenView::Alternate, line, 0);
                }
            }),
            ("text evicted", |v| v.oldest = p(6, 0)),
            ("text kept", |v| v.oldest = p(5, 0)),
        ];
        for (why, change) in cases {
            let mut app = in_select_mode();
            change(app.mirror.term_mut(t(1)).expect("a screen"));
            app.frame(Vec::new());
            assert_eq!(app.mode.select().is_none(), why != "text kept", "{why}");
        }
        // No view of its terminal.
        let mut app = in_select_mode();
        app.mirror.remove_term(t(1));
        app.frame(Vec::new());
        assert!(app.mode.select().is_none(), "no view");
    }

    #[test]
    fn no_input_reaches_the_terminal_while_select_mode_is_on() {
        let key = egui::Key::X;
        let units = [
            vec![press(key), text("x")],
            vec![release(key, egui::Modifiers::NONE)],
            // An input method's commit or a Compose result: no press.
            vec![text("é")],
            vec![egui::Event::Paste("p".into())],
            vec![egui::Event::Cut],
        ];
        let mut app = in_select_mode();
        app.take_sent();
        for unit in units {
            app.frame(unit.clone());
            assert!(app.mode.select().is_some(), "{unit:?}");
            assert_eq!(app.take_sent(), [], "{unit:?}");
        }
    }

    /// [`in_select_mode`] with history above and its cursor on the top row,
    /// after an Up press at `now` that waits for the scroll it asked for.
    fn waiting_for_a_scroll(now: f64) -> ClientApp {
        let mut app = in_select_mode();
        app.mirror.term_mut(t(1)).expect("a screen").history = 100;
        app.mode.select_mut().expect("select mode is on").cursor = p(0, 2);
        app.frame(FrameIn::idle().at(now - 1.0));
        app.take_sent();
        app.frame(FrameIn::new(vec![press(egui::Key::ArrowUp)]).at(now));
        assert_eq!(scrolls(&app), 1, "the move asks for a scroll");
        app
    }

    /// The `Scroll`s sent since the last call.
    fn scrolls(app: &ClientApp) -> usize {
        let is_scroll = |m: &&ClientMsg| matches!(m, ClientMsg::Scroll { .. });
        app.take_sent().iter().filter(is_scroll).count()
    }

    #[test]
    fn a_waiting_move_asks_for_a_frame_at_its_deadline() {
        let now = 10.0;
        let mut app = waiting_for_a_scroll(now);
        // The press and the frame after it repaint anyway (egui repaints a
        // pass after any input).
        app.frame(FrameIn::idle().at(now + 0.02));
        let out = app.frame(FrameIn::idle().at(now + 0.05));
        let delay = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        assert!(
            delay.as_secs_f64() > 0.0 && delay.as_secs_f64() <= SETTLE_SECS,
            "a frame in {delay:?}"
        );
        // At the deadline the move is given up: no frame is owed any more.
        app.frame(FrameIn::idle().at(now + SETTLE_SECS + 0.01));
        assert_eq!(app.mode.select().and_then(SelectMode::deadline), None);
    }

    #[test]
    fn the_wheel_settles_a_waiting_move() {
        let mut app = waiting_for_a_scroll(10.0);
        assert!(app.mode.select().and_then(SelectMode::deadline).is_some());
        let over = app.pane_rects(t(1)).0.center();
        app.frame(FrameIn::new(vec![egui::Event::PointerMoved(over)]).at(10.02));
        let wheel = egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, 1.0),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
            source: egui::MouseWheelSource::Wheel,
        };
        app.frame(FrameIn::new(vec![wheel]).at(10.04));
        assert_eq!(scrolls(&app), 1, "the user's scroll");
        assert_eq!(app.mode.select().and_then(SelectMode::deadline), None);
    }

    #[test]
    fn mode_cursor_is_a_block_on_its_cell_or_hidden() {
        let rows = [p(4, 0), p(5, 0), p(6, 0)];
        let c = mode_cursor(p(5, 3), &rows, 10);
        assert_eq!(
            (c.row, c.col, c.visible, c.shape),
            (1, 3, true, CursorShape::Block)
        );
        assert!(!mode_cursor(p(9, 0), &rows, 10).visible, "off screen");
    }
}
