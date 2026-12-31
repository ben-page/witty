//! Window requests for shell prompts and command output.

use witty_protocol::{ClientMsg, Pos, PosRange, SpanKind, TerminalId, WireText};

use super::ClientApp;
use crate::selection::{CopyTarget, Selection};

#[derive(Default)]
pub(super) struct Navigation {
    pending: Option<Request>,
    // A prompt on the live screen cannot scroll all the way to the top.
    // Remember the landing position for the next step or selection.
    landing: Option<(TerminalId, Pos)>,
}

struct Request {
    term: TerminalId,
    id: u32,
    kind: SpanKind,
    keyboard: Option<TerminalId>,
}

impl ClientApp {
    pub(super) fn reset_navigation(&mut self) {
        self.shell = Navigation::default();
    }

    pub(super) fn shown_terminal(&self, term: TerminalId) -> bool {
        self.shown_scratch().is_some_and(|s| s.term == term)
            || self.mirror.active_tab().is_some_and(|tab| {
                self.mirror.zoomed().is_none_or(|z| z == term)
                    && !tab.hidden_member(term)
                    && crate::command::tab_terms(tab).any(|t| t == term)
            })
    }

    /// Opaque areas above a pane, in the same order used by the pointer
    /// hit test. Headers cover all tab grids. Scratch covers the headers.
    pub(super) fn pane_covers(&self, term: TerminalId) -> impl Iterator<Item = egui::Rect> + Clone {
        let tab = self.mirror.tab_panes();
        let after = tab
            .iter()
            .position(|p| p.term == term)
            .map_or(tab.len(), |i| i + 1);
        let scratch = self.mirror.scratch_pane();
        let on_top = scratch.is_some_and(|p| p.term == term);
        tab[after..]
            .iter()
            .map(|p| p.outer)
            .chain(self.mirror.headers().iter().map(|(_, rect)| *rect))
            .chain(scratch.map(|p| p.outer))
            .filter(move |_| !on_top)
    }

    pub(super) fn shell_request(&mut self, term: TerminalId, kind: SpanKind) {
        if !self.shown_terminal(term) {
            return;
        }
        let Some(v) = self.mirror.term(term) else {
            return;
        };
        let row = if v.viewport_offset == 0 {
            usize::from(v.program_cursor.row)
        } else {
            0
        };
        let Some(&at) = v.row_starts.get(row) else {
            return;
        };
        let at = self
            .shell
            .landing
            .filter(|(t, pos)| *t == term && v.viewport_offset == 0 && v.row_starts.contains(pos))
            .map_or(at, |(_, pos)| pos);
        let request = self.next_request_id();
        self.selection.span_requested(term, request);
        self.shell.pending = Some(Request {
            term,
            id: request,
            kind,
            keyboard: self.key_target(),
        });
        self.send(ClientMsg::Span {
            term,
            request,
            at,
            kind,
            word_chars: WireText::default(),
        });
    }

    pub(super) fn reconcile_shell_target(&mut self) {
        if let Some(request) = &self.shell.pending
            && (request.keyboard != self.key_target() || !self.shown_terminal(request.term))
        {
            self.forget_shell();
        }
        if self
            .shell
            .landing
            .is_some_and(|(t, _)| !self.shown_terminal(t))
        {
            self.shell.landing = None;
        }
    }

    pub(super) fn forget_shell(&mut self) {
        if let Some(request) = self.shell.pending.take() {
            self.selection.span_answered(request.term, request.id);
        }
        self.shell.landing = None;
    }

    pub(super) fn apply_shell_span(
        &mut self,
        term: TerminalId,
        request: u32,
        range: Option<PosRange>,
    ) -> bool {
        let Some(pending) = self
            .shell
            .pending
            .take()
            .filter(|r| r.id == request && r.term == term)
        else {
            return false;
        };
        if pending.keyboard != self.key_target() || !self.shown_terminal(term) {
            return true;
        }
        let Some(range) = range.filter(|r| {
            self.mirror
                .term(term)
                .is_some_and(|v| r.start.screen == v.oldest.screen && r.start >= v.oldest)
        }) else {
            self.show_notice(if pending.kind == SpanKind::PreviousFailed {
                "No failed command above."
            } else {
                "No matching shell marks in this terminal."
            });
            return true;
        };
        match pending.kind {
            SpanKind::PreviousPrompt
            | SpanKind::NextPrompt
            | SpanKind::PreviousFailed
            | SpanKind::CommandPrompt => {
                self.shell.landing = Some((term, range.start));
                self.send(ClientMsg::ScrollToTop {
                    term,
                    at: range.start,
                });
            }
            SpanKind::CommandOutput | SpanKind::LastCommandOutput => {
                let mut sel = Selection::new(term, range.start);
                sel.head = range.end;
                if pending.kind == SpanKind::CommandOutput {
                    self.pointer.end_selection_drag();
                    self.activity_outputs.end_selection();
                    self.selection.set(Some(sel.clone()));
                    self.request_text(&sel, CopyTarget::Primary);
                } else {
                    self.request_text(&sel, CopyTarget::Clipboard);
                }
            }
            SpanKind::Line | SpanKind::Word => return false,
        }
        true
    }
}
#[cfg(test)]
mod tests {
    use super::super::ClientApp;
    use super::super::test_support::{tabs, term, term_view};
    use crate::command::Command;
    use crate::selection::CopyTarget;
    use witty_protocol::{ClientMsg, Pos, PosRange, ScreenView, ServerMsg, SpanKind};

    fn window(offset: u32) -> ClientApp {
        let mut app = ClientApp::for_test();
        app.show(tabs(&[(1, 1), (2, 2)], 0));
        let mut v = term_view(20, 4, 100, offset);
        v.program_cursor.row = 3;
        v.program_cursor.visible = true;
        app.add_term(term(1), v);
        app.add_term(term(2), term_view(20, 4, 0, 0));
        app.take_sent();
        app
    }

    fn p(line: u64) -> Pos {
        Pos::new(ScreenView::Primary, line, 0)
    }

    fn ask(app: &mut ClientApp, cmd: Command, expected: SpanKind, start: Pos) -> u32 {
        app.run(cmd);
        let sent = app.take_sent();
        let [
            ClientMsg::Span {
                term: t,
                kind,
                at,
                request,
                word_chars,
            },
        ] = sent.as_slice()
        else {
            panic!("expected a single span request, got {sent:?}");
        };
        assert_eq!((*t, *kind, *at), (term(1), expected, start));
        assert!(word_chars.is_empty());
        *request
    }

    fn answer(app: &mut ClientApp, request: u32, from: u64, to: u64) {
        app.handle(ServerMsg::Span {
            term: term(1),
            request,
            range: Some(PosRange::new(p(from), p(to))),
        });
    }

    #[test]
    fn prompt_steps_start_at_cursor_then_follow_the_last_prompt_on_the_live_screen() {
        let mut app = window(0);
        let t = term(1);
        let request = ask(
            &mut app,
            Command::PreviousPrompt(t),
            SpanKind::PreviousPrompt,
            p(3),
        );
        answer(&mut app, request, 1, 1);
        assert_eq!(
            app.take_sent(),
            [ClientMsg::ScrollToTop { term: t, at: p(1) }]
        );
        let request = ask(&mut app, Command::NextPrompt(t), SpanKind::NextPrompt, p(1));
        answer(&mut app, request, 3, 3);
        assert_eq!(
            app.take_sent(),
            [ClientMsg::ScrollToTop { term: t, at: p(3) }]
        );
    }

    #[test]
    fn select_output_uses_a_precise_range_but_copy_last_keeps_the_selection() {
        let mut app = window(20);
        let t = term(1);
        let request = ask(
            &mut app,
            Command::SelectCommandOutput(t),
            SpanKind::CommandOutput,
            p(0),
        );
        answer(&mut app, request, 1, 2);
        let range = PosRange::new(p(1), p(2));
        assert_eq!(
            app.take_sent(),
            [ClientMsg::SelectRange {
                term: t,
                range,
                block: false
            }]
        );
        assert_eq!(
            app.selection.copy_answered("first".into()),
            Some((CopyTarget::Primary, "first".into()))
        );
        let selected = app.selection.current().cloned();
        assert!(selected.is_some());
        let request = ask(
            &mut app,
            Command::CopyLastOutput(t),
            SpanKind::LastCommandOutput,
            p(0),
        );
        answer(&mut app, request, 9, 11);
        assert_eq!(
            app.take_sent(),
            [ClientMsg::SelectRange {
                term: t,
                range: PosRange::new(p(9), p(11)),
                block: false
            }]
        );
        assert_eq!(
            app.selection.copy_answered("one\ntwo".into()),
            Some((CopyTarget::Clipboard, "one\ntwo".into()))
        );
        assert_eq!(app.selection.current(), selected.as_ref());
    }

    #[test]
    fn previous_failed_goes_on_from_where_it_landed_and_says_when_none_is_left() {
        let mut app = window(0);
        let t = term(1);
        let previous = Command::PreviousFailedCommand(t);
        let request = ask(&mut app, previous, SpanKind::PreviousFailed, p(3));
        answer(&mut app, request, 1, 1);
        assert_eq!(
            app.take_sent(),
            [ClientMsg::ScrollToTop { term: t, at: p(1) }]
        );
        // Still on the live screen: the next search starts above the command it found.
        let request = ask(&mut app, previous, SpanKind::PreviousFailed, p(1));
        app.handle(ServerMsg::Span {
            term: t,
            request,
            range: None,
        });
        assert_eq!(app.take_sent(), []);
        assert_eq!(
            app.notice.as_ref().map(|(text, _)| text.as_str()),
            Some("No failed command above.")
        );
    }

    #[test]
    fn a_replaced_request_missing_mark_or_changed_tab_does_nothing() {
        let mut app = window(10);
        let t = term(1);
        let old = ask(
            &mut app,
            Command::ScrollCommandToTop(t),
            SpanKind::CommandPrompt,
            p(0),
        );
        let request = ask(&mut app, Command::NextPrompt(t), SpanKind::NextPrompt, p(0));
        answer(&mut app, old, 0, 0);
        app.handle(ServerMsg::Span {
            term: t,
            request,
            range: None,
        });
        assert_eq!(app.take_sent(), []);
        let request = ask(
            &mut app,
            Command::CopyLastOutput(t),
            SpanKind::LastCommandOutput,
            p(0),
        );
        app.set_workspace(tabs(&[(1, 1), (2, 2)], 1));
        app.set_workspace(tabs(&[(1, 1), (2, 2)], 0));
        app.take_sent();
        answer(&mut app, request, 1, 2);
        assert_eq!(app.take_sent(), []);
    }
}
