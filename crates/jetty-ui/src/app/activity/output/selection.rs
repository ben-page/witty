//! An output's selection: one range of byte offsets into the whole text,
//! whichever chunks are drawn, and what the pointer, Escape and copy do to
//! it (see the parent module).

use std::ops::Range;

use egui::text_selection::text_cursor_state::is_word_char;
use egui::{CursorIcon, Event, Key, OutputCommand, Pos2, Rect, Ui};

use super::OutputState;

/// The selection: from where it started to where it ends now, as byte
/// offsets into the whole text (either may be the larger).
#[derive(Clone, Copy)]
pub(super) struct Selection {
    pub(super) anchor: usize,
    pub(super) head: usize,
}

impl Selection {
    pub(super) fn range(self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }
}

/// The word around byte `at` of `text` (word characters as egui's labels
/// take them); a single character where there is none.
fn word_at(text: &str, at: usize) -> Range<usize> {
    let start = text[..at]
        .char_indices()
        .rev()
        .take_while(|&(_, c)| is_word_char(c))
        .last()
        .map_or(at, |(i, _)| i);
    let end = text[at..]
        .char_indices()
        .find(|&(_, c)| !is_word_char(c))
        .map_or(text.len(), |(i, _)| at + i);
    if start < end {
        start..end
    } else {
        at..text[at..].chars().next().map_or(at, |c| at + c.len_utf8())
    }
}

/// The line around byte `at` of `text`, without its newline.
fn line_at(text: &str, at: usize) -> Range<usize> {
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    start..end
}

/// The pointer's, Escape's and copy's effects on `state`'s selection,
/// whose text's content `resp` covers from `origin` (on screen), `view` of it
/// shown. A drag beyond the view scrolls a row at a time. Escape and copy act
/// only when `keys` (the frame's keys are the window's, not a dialog's).
pub(super) fn select(
    ui: &Ui,
    resp: &egui::Response,
    origin: Pos2,
    view: Rect,
    text: &str,
    state: &mut OutputState,
    keys: bool,
) {
    let (pressed, down, escape, copy) = ui.input(|i| {
        let copy = keys
            && i.events
                .iter()
                .any(|e| matches!(e, Event::Copy | Event::Cut));
        (
            i.pointer.primary_pressed(),
            i.pointer.primary_down(),
            keys && i.key_pressed(Key::Escape),
            copy,
        )
    });
    let pointer = ui
        .ctx()
        .pointer_interact_pos()
        .map(|p| p - origin.to_vec2());
    if resp.hovered() || state.dragging {
        ui.set_cursor_icon(CursorIcon::Text);
    }
    if pressed && resp.hovered() {
        if let Some((at, _)) = pointer.and_then(|p| state.locate(text, p)) {
            let shift = ui.input(|i| i.modifiers.shift);
            state.selection = Some(match state.selection {
                Some(s) if shift => Selection { head: at, ..s },
                _ => Selection {
                    anchor: at,
                    head: at,
                },
            });
            state.dragging = true;
            state.unsettled = true;
        }
    } else if escape || (ui.input(|i| i.pointer.any_pressed()) && !resp.hovered()) {
        state.selection = None;
        state.dragging = false;
    }
    if state.dragging
        && down
        && !pressed
        && let Some(p) = pointer
    {
        // Beyond the view: the row just past its edge, scrolled into view.
        let half = state.row_h / 2.0;
        let held = Pos2::new(p.x, p.y.clamp(view.top() - half, view.bottom() + half));
        if let Some((at, cursor)) = state.locate(text, held)
            && let Some(s) = &mut state.selection
        {
            if s.head != at {
                s.head = at;
                state.unsettled = true;
            }
            if !view.y_range().contains(p.y) {
                ui.scroll_to_rect(cursor.translate(origin.to_vec2()), None);
            }
        }
    }
    let unit = if resp.triple_clicked() {
        Some(line_at as fn(&str, usize) -> Range<usize>)
    } else if resp.double_clicked() {
        Some(word_at as fn(&str, usize) -> Range<usize>)
    } else {
        None
    };
    if let (Some(unit), Some(s)) = (unit, state.selection) {
        let r = unit(text, s.head);
        state.selection = Some(Selection {
            anchor: r.start,
            head: r.end,
        });
        state.unsettled = true;
    }
    if !down {
        state.dragging = false;
        if state.unsettled {
            state.unsettled = false;
            if let Some(r) = state.selected() {
                let t = text[r].to_owned();
                ui.ctx().send_cmd(OutputCommand::TextSelectionSettled(t));
            }
        }
    }
    if copy && let Some(r) = state.selected() {
        ui.ctx().copy_text(text[r].to_owned());
    }
}
