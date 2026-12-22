//! Keyboard selection of visible spans. The server sends positions only.
//! Opening re-resolves the chosen range through the ordinary link policy.

use super::{ClientApp, link_worker::Job, search::pending_paste_after};
use crate::{
    key_mode::KeyMode,
    key_units::KeyUnit,
    links::{DesktopCheck, Hover},
    selection::{CopyTarget, Selection},
    term_view::range_cells,
};
use egui::{Event, Key, Ui, vec2};
use witty_protocol::{ClientMsg, LinkTargetView, LinkView, PosRange, QuickMatchView, TerminalId};

#[derive(Debug)]
pub(crate) struct Quick {
    pub(super) term: TerminalId,
    pub(super) keyboard: Option<TerminalId>,
    request: u32,
    stage: Stage,
}

#[derive(Debug)]
enum Stage {
    Waiting,
    Labels {
        items: Vec<QuickMatchView>,
        prefix: Option<usize>,
        open: bool,
    },
    Resolving(PosRange),
    File(LinkView, PosRange),
    // The user may be halfway through a label as the screen changes.
    // Keep consuming input until they explicitly leave the mode.
    Changed,
}

const LETTERS: &[u8; 26] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";

impl ClientApp {
    pub(super) fn begin_quick_select(&mut self, term: TerminalId) {
        if !self.shown_terminal(term) {
            return;
        }
        let Some(&top) = self.mirror.term(term).and_then(|v| v.row_starts.first()) else {
            return;
        };
        let request = self.next_request_id();
        self.enter_mode(KeyMode::Quick(Quick {
            term,
            keyboard: self.key_target(),
            request,
            stage: Stage::Waiting,
        }));
        self.selection.forget_span();
        self.pointer.end_selection_drag();
        self.drop_link_hover();
        let mut patterns = witty_protocol::QuickExpressions::default();
        for expr in &self.settings.get().selection.quick_select_patterns {
            let Ok(text) = witty_protocol::WireText::try_new(expr.as_str()) else {
                continue;
            };
            if patterns.try_push(text).is_err() {
                break;
            }
        }
        self.send(ClientMsg::QuickSelect {
            term,
            request,
            top,
            patterns,
        });
    }

    pub(super) fn expire_quick(&mut self, term: TerminalId) {
        if let KeyMode::Quick(q) = &mut self.mode
            && q.term == term
        {
            q.stage = Stage::Changed;
        }
    }

    pub(super) fn quick_matches(
        &mut self,
        term: TerminalId,
        request: u32,
        mut items: Vec<QuickMatchView>,
    ) {
        let KeyMode::Quick(q) = &self.mode else {
            return;
        };
        if q.term != term || q.request != request || !matches!(q.stage, Stage::Waiting) {
            return;
        }
        // Assign letters to visible spans only. Check again when painting
        // and activating since a layer can move without a terminal redraw.
        if !self.mirror.needs_layout(self.mirror.area()) {
            items.retain(|m| self.visible_match(term, m.range).is_some());
        }
        if items.is_empty() {
            self.end_mode();
            self.show_notice("No visible matches for Quick Select.");
            return;
        }
        let KeyMode::Quick(q) = &mut self.mode else {
            return;
        };
        q.stage = Stage::Labels {
            items,
            prefix: None,
            open: false,
        };
    }

    /// Even a visible first cell can be the start of a covered link.
    /// Check each occupied row, including the final glyph's spacer.
    fn visible_match(&self, term: TerminalId, range: PosRange) -> Option<witty_render::SelRange> {
        // Keyboard input and replies can arrive after a workspace update
        // but before the new geometry has been laid out for this frame.
        if self.mirror.needs_layout(self.mirror.area()) {
            return None;
        }
        let view = self.mirror.term(term)?;
        let cols = view.grid.cols();
        let cells = range_cells(range, &view.row_starts, cols)?;
        let drawn = self.drawn_of(term)?;
        let clip = self.shown_of(term)?;
        let covers = self.pane_covers(term);
        let cell = vec2(self.cell_px.0, self.cell_px.1) / self.ppp;
        let (first, left) = cells.start;
        let (last, right) = cells.end;
        if last >= view.grid.rows() || first > last {
            return None;
        }
        for row in first..=last {
            let start = if row == first { left } else { 0 };
            let mut end = if row == last { right + 1 } else { cols };
            let line = view.grid.row(row);
            if line.get(usize::from(end)).is_some_and(|c| c.wide_spacer) {
                end += 1;
            }
            let span = line.get(usize::from(start)..usize::from(end))?;
            if span.is_empty()
                || span
                    .iter()
                    .any(|c| c.style.flags & witty_protocol::flags::HIDDEN != 0)
            {
                return None;
            }
            let rect = egui::Rect::from_min_max(
                drawn.min + vec2(f32::from(start) * cell.x, f32::from(row) * cell.y),
                drawn.min + vec2(f32::from(end) * cell.x, f32::from(row + 1) * cell.y),
            );
            if !clip.contains_rect(rect)
                || covers
                    .clone()
                    .any(|cover| cover.intersect(rect).is_positive())
            {
                return None;
            }
        }
        Some(cells)
    }

    /// All input belongs to this mode, including unpaired IME commits.
    pub(super) fn quick_event(&mut self, unit: &KeyUnit<'_>) -> bool {
        self.selection
            .update_queued_paste(|paste| pending_paste_after(unit.event, paste));
        let Event::Key {
            key,
            pressed: true,
            repeat: false,
            modifiers,
            ..
        } = unit.event
        else {
            return true;
        };
        if *key == Key::Escape {
            self.end_mode();
            return true;
        }
        if modifiers.alt || modifiers.ctrl || modifiers.mac_cmd {
            return true;
        }
        let KeyMode::Quick(q) = &mut self.mode else {
            return true;
        };
        let Stage::Labels {
            items,
            prefix,
            open,
        } = &mut q.stage
        else {
            return true;
        };
        if *key == Key::Backspace {
            *prefix = None;
            *open = false;
            return true;
        }
        let [ch] = key.name().as_bytes() else {
            return true;
        };
        let Some(n) = LETTERS.iter().position(|c| *c == ch.to_ascii_uppercase()) else {
            return true;
        };
        if items.len() > 26 && prefix.is_none() {
            if 26 * n < items.len() {
                *prefix = Some(n);
                *open = modifiers.shift;
            }
            return true;
        }
        let index = prefix.take().unwrap_or(0) * 26 + n;
        let opening = modifiers.shift || *open;
        *open = false;
        let Some(&item) = items.get(index) else {
            return true;
        };
        let term = q.term;
        if self.visible_match(term, item.range).is_none() {
            return true;
        }
        if !opening {
            self.end_mode();
            let mut sel = Selection::new(term, item.range.start);
            sel.head = item.range.end;
            self.request_text(&sel, CopyTarget::Clipboard);
        } else if item.link {
            let request = self.next_request_id();
            if let KeyMode::Quick(q) = &mut self.mode {
                q.stage = Stage::Resolving(item.range);
                q.request = request;
            }
            self.send(ClientMsg::LinkAt {
                term,
                request,
                at: item.range.start,
            });
        } else {
            self.end_mode();
            self.show_notice("This match can only be copied.");
        }
        true
    }

    pub(super) fn quick_opening(&self, term: TerminalId, request: u32) -> bool {
        matches!(&self.mode,KeyMode::Quick(q) if q.term==term && q.request==request && matches!(q.stage,Stage::Resolving(_)))
    }

    pub(super) fn apply_quick_link(
        &mut self,
        term: TerminalId,
        request: u32,
        link: Option<LinkView>,
    ) {
        let KeyMode::Quick(q) = &self.mode else {
            return;
        };
        let Stage::Resolving(range) = q.stage else {
            return;
        };
        let Some(link) =
            link.filter(|l| l.ranges.contains(&range) && self.visible_match(term, range).is_some())
        else {
            self.end_mode();
            self.show_notice("The link is no longer available.");
            return;
        };
        if let LinkTargetView::File { path, .. } = &link.target {
            let path = path.to_string();
            if let KeyMode::Quick(q) = &mut self.mode {
                q.stage = Stage::File(link, range);
            }
            let desktop_check = self.wants_desktop_check(&path);
            self.link_worker.send(Job::Facts {
                term,
                request,
                path,
                desktop_check,
            });
        } else {
            self.end_mode();
            self.open_link(&Hover {
                term,
                link,
                facts: None,
                app: None,
                desktop: DesktopCheck::NotAsked,
                armed: true,
                cells: Vec::new(),
            });
        }
    }

    pub(super) fn take_quick_file(&mut self, term: TerminalId, request: u32) -> Option<LinkView> {
        let KeyMode::Quick(q) = &self.mode else {
            return None;
        };
        if q.term != term || q.request != request {
            return None;
        }
        let Stage::File(link, range) = &q.stage else {
            return None;
        };
        let link = self.visible_match(term, *range).map(|_| link.clone());
        self.end_mode();
        link
    }

    pub(super) fn draw_quick_hints(&self, ui: &Ui) {
        let KeyMode::Quick(q) = &self.mode else {
            return;
        };
        let term = q.term;
        let Stage::Labels { items, prefix, .. } = &q.stage else {
            let status = match q.stage {
                Stage::Waiting => "Quick Select · Finding matches…",
                Stage::Changed => "Quick Select · Screen changed · Esc to exit",
                _ => "Quick Select · Checking link…",
            };
            self.pane_overlay(ui, term, "quick-select", |ui| {
                ui.label(status);
            });
            return;
        };
        let (Some(drawn), Some(clip)) = (self.drawn_of(term), self.shown_of(term)) else {
            return;
        };
        let (w, h) = (self.cell_px.0 / self.ppp, self.cell_px.1 / self.ppp);
        let painter = ui.painter().with_clip_rect(clip);
        let style = ui.visuals().selection;
        for (n, item) in items.iter().enumerate() {
            if prefix.is_some_and(|p| p != n / 26) {
                continue;
            }
            let Some(cells) = self.visible_match(term, item.range) else {
                continue;
            };
            let (row, col) = cells.start;
            let origin = drawn.min + vec2(f32::from(col) * w, f32::from(row) * h);
            let mut label = String::new();
            if items.len() > 26 && prefix.is_none() {
                label.push(char::from(LETTERS[n / 26]));
            }
            label.push(char::from(LETTERS[n % 26]));
            let pair = label.len() == 2;
            let compact = pair
                && (cells.start == cells.end
                    || cells.start.0 != cells.end.0
                    || origin.x + 2. * w > clip.right());
            let width = if pair && !compact { 2. * w } else { w };
            let rect = egui::Rect::from_min_size(origin, vec2(width, h));
            if clip.intersects(rect) {
                painter.rect_filled(rect, 1., style.bg_fill);
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    label,
                    egui::FontId::monospace((h * 0.82).min(if compact {
                        0.72 * w
                    } else {
                        1.55 * w
                    })),
                    style.stroke.color,
                );
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::super::{
        ClientApp,
        test_support::{tabs, term, term_view},
    };
    use crate::command::Command;
    use crate::test_events::{commit, press, press_with, text};
    use egui::{Key, Modifiers};
    use witty_protocol::{
        ClientMsg, Pos, PosRange, QuickMatchView, ScreenView, ServerMsg, WireVec,
    };

    fn start() -> (ClientApp, u32) {
        let mut app = ClientApp::for_test();
        app.show(tabs(&[(1, 1), (2, 2)], 0));
        app.add_term(term(1), term_view(80, 24, 0, 0));
        app.settle();
        app.run(Command::QuickSelect(term(1)));
        let sent = app.take_sent();
        let [ClientMsg::QuickSelect { request, .. }] = &sent[..] else {
            panic!("{sent:?}")
        };
        (app, *request)
    }

    fn item(offset: u32, link: bool) -> QuickMatchView {
        QuickMatchView {
            range: PosRange {
                start: Pos::new(ScreenView::Primary, 1, offset),
                end: Pos::new(ScreenView::Primary, 1, offset + 1),
            },
            link,
        }
    }

    fn answer(app: &mut ClientApp, request: u32, count: u32) {
        let mut matches = WireVec::default();
        for n in 0..count {
            matches.try_push(item(n * 2, n != 0)).unwrap();
        }
        app.handle(ServerMsg::QuickMatches {
            term: term(1),
            request,
            matches,
        });
    }

    #[test]
    fn quick_select_consumes_input_and_copies_the_lettered_span() {
        let (mut app, id) = start();
        answer(&mut app, id.wrapping_add(1), 1);
        app.frame(vec![press(Key::X), text("x"), commit("é")]);
        assert_eq!(app.take_sent(), []);
        answer(&mut app, id, 27);
        app.frame(vec![press(Key::B), text("b")]);
        assert_eq!(app.take_sent(), []);
        app.frame(vec![press(Key::A), text("a"), commit("é")]);
        assert_eq!(
            app.take_sent(),
            [ClientMsg::SelectRange {
                term: term(1),
                range: item(52, true).range,
                block: false
            }]
        );
        assert!(!app.mode.is_on());
    }

    #[test]
    fn escape_or_a_changed_pane_forgets_the_request() {
        for escape in [true, false] {
            let (mut app, id) = start();
            if escape {
                app.frame(vec![press(Key::Escape)]);
            } else {
                app.show(tabs(&[(1, 1), (2, 2)], 1));
            }
            answer(&mut app, id, 2);
            assert!(!app.mode.is_on());
            assert!(app.take_sent().iter().all(|m| !matches!(
                m,
                ClientMsg::SelectRange { .. } | ClientMsg::LinkAt { .. } | ClientMsg::Key { .. }
            )));
        }
    }

    #[test]
    fn shifted_letter_only_asks_for_a_recognized_link() {
        for key in [Key::A, Key::B] {
            let (mut app, id) = start();
            answer(&mut app, id, 2);
            app.frame(vec![press_with(key, Modifiers::SHIFT), text(key.name())]);
            let sent = app.take_sent();
            if key == Key::B {
                assert!(
                    matches!(&sent[..],[ClientMsg::LinkAt{at,..}] if *at==item(2,true).range.start),
                    "{sent:?}"
                );
            } else {
                assert!(sent.is_empty(), "{sent:?}");
            }
        }
    }

    #[test]
    fn a_held_hint_cannot_type_into_the_terminal_on_repeat() {
        let (mut app, id) = start();
        answer(&mut app, id, 1);
        app.frame(vec![press(Key::A), text("a")]);
        app.take_sent();
        app.frame(vec![
            crate::test_events::key_event(Key::A, true, true, Modifiers::NONE),
            text("a"),
        ]);
        assert_eq!(app.take_sent(), []);
    }

    #[test]
    fn a_redraw_expires_the_labels_but_continues_to_take_hint_keys() {
        let (mut app, id) = start();
        answer(&mut app, id, 1);
        app.expire_quick(term(1));
        app.frame(vec![press(Key::A), text("a"), commit("a")]);
        assert_eq!(app.take_sent(), []);
        app.frame(vec![press(Key::Escape)]);
        assert!(!app.mode.is_on());
    }

    #[test]
    fn adjacent_single_cell_links_keep_both_letter_labels_visible() {
        let (mut app, id) = start();
        let mut matches = WireVec::default();
        for n in 0..27 {
            let mut m = item(n, true);
            m.range.end = m.range.start;
            matches.try_push(m).unwrap();
        }
        app.handle(ServerMsg::QuickMatches {
            term: term(1),
            request: id,
            matches,
        });
        let out = app.frame(vec![]);
        let (_, a) = super::super::test_support::text(&out, "AA");
        let (_, b) = super::super::test_support::text(&out, "AB");
        assert!(a.right() <= b.left(), "{a:?} {b:?}");
    }

    #[test]
    fn quick_select_skips_hidden_stack_members_and_zoomed_out_panes() {
        use witty_protocol::PaneLayer;
        for zoom in [true, false] {
            let mut app = ClientApp::keyboard_on_1();
            if zoom {
                app.zoom_pane(term(1));
            } else {
                let mut ws = app.mirror.workspace().unwrap().clone();
                ws.tabs[0].layers = [
                    (
                        term(1),
                        PaneLayer::Stack {
                            group: 0,
                            active: true,
                        },
                    ),
                    (
                        term(2),
                        PaneLayer::Stack {
                            group: 0,
                            active: false,
                        },
                    ),
                ]
                .into();
                app.show(ws);
            }
            app.settle();
            assert!(app.shown_of(term(2)).is_none());
            app.run(Command::QuickSelect(term(2)));
            assert!(!app.mode.is_on());
            assert_eq!(app.take_sent(), []);
        }
    }

    #[test]
    fn quick_select_rechecks_obstructions_before_following_a_letter() {
        let mut app = ClientApp::keyboard_on_1();
        app.take_sent();
        app.run(Command::QuickSelect(term(1)));
        let sent = app.take_sent();
        let [ClientMsg::QuickSelect { request, .. }] = &sent[..] else {
            panic!("{sent:?}")
        };
        let mut span = item(30, true);
        span.range.start.line = 15;
        span.range.end.line = 15;
        app.quick_matches(term(1), *request, vec![span]);
        assert!(app.mode.is_on());
        let mut ws = app.mirror.workspace().unwrap().clone();
        ws.tabs[0].layers = [(
            term(2),
            witty_protocol::PaneLayer::Float {
                pinned: true,
                order: 0,
            },
        )]
        .into();
        app.show(ws);
        app.settle();
        app.frame(vec![press_with(Key::A, Modifiers::SHIFT)]);
        assert_eq!(app.take_sent(), []);
    }

    #[test]
    fn quick_select_cannot_label_or_activate_a_span_under_a_float_or_scratch() {
        use super::super::test_support::{shapes, with_scratch};
        use witty_protocol::PaneLayer;
        for scratch in [true, false] {
            let mut app = ClientApp::keyboard_on_1();
            let mut ws = app.mirror.workspace().unwrap().clone();
            if scratch {
                app.show(with_scratch(ws, term(9)));
                app.add_term(term(9), term_view(80, 10, 0, 0));
                app.drop_scratch_keyboard();
            } else {
                ws.tabs[0].layers = [(
                    term(2),
                    PaneLayer::Float {
                        pinned: true,
                        order: 0,
                    },
                )]
                .into();
                app.show(ws);
            }
            app.settle();
            let (cols, rows) = app.cells_in(app.mirror.pane(term(1)).unwrap().grid);
            app.add_term(term(1), term_view(cols, rows, 0, 0));
            app.settle();
            let edge = if scratch {
                app.mirror.scratch_rect().unwrap().center()
            } else {
                app.mirror.pane(term(2)).unwrap().outer.left_center()
            };
            let edge = app.cell(term(1), edge).unwrap();
            let at = |row, col| Pos::new(ScreenView::Primary, u64::from(row), u32::from(col));
            let shown = QuickMatchView {
                link: true,
                range: PosRange::new(at(rows - 1, 0u16), at(rows - 1, 1u16)),
            };
            let covered = QuickMatchView {
                link: true,
                range: PosRange::new(at(edge.row, 0u16), at(edge.row, edge.col + 1)),
            };
            app.run(Command::QuickSelect(term(1)));
            let sent = app.take_sent();
            let [ClientMsg::QuickSelect { request, .. }] = &sent[..] else {
                panic!("{sent:?}")
            };
            app.quick_matches(term(1), *request, vec![shown, covered]);
            let out = app.frame(vec![]);
            let label = |s| {
                shapes(&out)
                    .into_iter()
                    .any(|shape| matches!(shape,egui::Shape::Text(t) if t.galley.text()==s))
            };
            assert!(label("A"));
            assert!(!label("B"));
            app.frame(vec![press_with(Key::B, Modifiers::SHIFT)]);
            assert_eq!(app.take_sent(), []);
            app.frame(vec![press(Key::A)]);
            assert!(
                matches!(&app.take_sent()[..], [ClientMsg::SelectRange { range, .. }] if *range == shown.range)
            );
        }
    }
}
