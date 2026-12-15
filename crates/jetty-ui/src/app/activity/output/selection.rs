//! An output's selection: one range of byte offsets into the whole text,
//! whichever chunks are drawn, and what the pointer, Escape and copy do to
//! it (see the parent module).
//!
//! A drag held past the view's top or bottom edge keeps scrolling the view
//! (#537), at the rate [`EdgeScroll`] gives, while the pointer is still or
//! gone from the window (its last position in the drag stands in): whole
//! rows, with no animation, and a repaint asked for when the next row is
//! due, only while the view can still scroll that way.

use std::ops::Range;

use egui::style::ScrollAnimation;
use egui::text_selection::text_cursor_state::is_word_char;
use egui::{CursorIcon, Event, Key, OutputCommand, Pos2, Rect, Ui, vec2};

use super::OutputState;
use super::chunks::Chunk;
use crate::pointer::{EdgeScroll, Room, past_edge};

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

/// Whether `selected` covers the newline between chunk `i` of `chunks` and
/// the next. That newline is in neither chunk's galley, so the selection
/// painted in them does not show it; the draw loop marks it as egui marks one
/// in a galley. A long line's cut has no newline, so it gets no mark.
pub(super) fn join_mark(chunks: &[Chunk], i: usize, selected: &Range<usize>) -> bool {
    let newline = chunks[i].bytes.end;
    chunks
        .get(i + 1)
        .is_some_and(|next| next.bytes.start == newline + 1)
        && selected.contains(&newline)
}

/// The line around byte `at` of `text`, without its newline.
fn line_at(text: &str, at: usize) -> Range<usize> {
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    start..end
}

/// The pointer's, Escape's and copy's effects on `state`'s selection,
/// whose text's content `resp` covers (its top left the content's origin),
/// `view` of it shown. A drag held beyond the view keeps scrolling it (see
/// [`drag_head`]). They act only when `input` (nothing covers the panes:
/// the panels draw before a dialog or the Overview takes its press, #579);
/// without it, or when the window loses focus, a drag held ends as its
/// release would.
pub(super) fn select(
    ui: &Ui,
    resp: &egui::Response,
    view: Rect,
    text: &str,
    state: &mut OutputState,
    input: bool,
) {
    if !input {
        release(ui, text, state);
        return;
    }
    let (pressed, down, escape, copy) = ui.input(|i| {
        // egui clears only the keys when the window loses focus, so the
        // button reads as still down: the focus loss is the drag's release.
        let unfocused = i
            .events
            .iter()
            .any(|e| matches!(e, Event::WindowFocused(false)));
        (
            i.pointer.primary_pressed(),
            i.pointer.primary_down() && !unfocused,
            i.key_pressed(Key::Escape),
            i.events
                .iter()
                .any(|e| matches!(e, Event::Copy | Event::Cut)),
        )
    });
    let seen = ui.ctx().pointer_interact_pos();
    let pointer = seen.map(|p| p - resp.rect.min.to_vec2());
    if resp.hovered() || state.dragging {
        ui.set_cursor_icon(CursorIcon::Text);
    }
    if pressed && resp.hovered() {
        if let Some(at) = pointer.and_then(|p| state.locate(text, p)) {
            press(ui, state, at);
        }
    } else if escape || (ui.input(|i| i.pointer.any_pressed()) && !resp.hovered()) {
        state.selection = None;
        stop(state);
    }
    if state.dragging && down && !pressed {
        drag_head(ui, resp.rect, view, text, state, seen);
    }
    multi_click(resp, text, state);
    if !down {
        release(ui, text, state);
    }
    if copy && let Some(r) = state.selected() {
        ui.ctx().copy_text(text[r].to_owned());
    }
}

/// The drag, if any, stops: the head and the auto-scroll with it.
pub(super) fn stop(state: &mut OutputState) {
    state.dragging = false;
    state.auto = EdgeScroll::default();
    state.last = None;
}

/// The button is up, or the input lost: the drag stops and a selection
/// changed since it was last given becomes the primary selection.
fn release(ui: &Ui, text: &str, state: &mut OutputState) {
    stop(state);
    if state.unsettled {
        state.unsettled = false;
        if let Some(r) = state.selected() {
            let t = text[r].to_owned();
            ui.ctx().send_cmd(OutputCommand::TextSelectionSettled(t));
        }
    }
}

/// How far from an end of the content the view must be for room that way,
/// in points: egui clamps the offset to the content less the view, and the
/// view's bottom (offset + height) can land an ulp short of the content's.
const ROOM_SLACK: f32 = 0.5;

/// Whether `view` (in the content) can scroll toward the start and toward
/// the end of content `height` points high: by more than [`ROOM_SLACK`].
pub(super) fn room(view: Rect, height: f32) -> Room {
    Room {
        up: view.top() > ROOM_SLACK,
        down: view.bottom() + ROOM_SLACK < height,
    }
}

/// A press on the text at byte `at`: the selection starts there, or a
/// shift-press extends it there, and a drag starts.
fn press(ui: &Ui, state: &mut OutputState, at: usize) {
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
    state.auto = EdgeScroll::default();
    state.last = None;
}

/// A double-click on `resp` selects the word at the head, a triple-click
/// its line.
fn multi_click(resp: &egui::Response, text: &str, state: &mut OutputState) {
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
}

/// One frame of a held drag over `content` (on screen), `view` of it shown
/// (in the content), the pointer `seen` there or, gone from the window, at
/// its last position in the drag. Held past the view's top or bottom edge
/// with text that way, the view scrolls the rows due and a repaint is asked
/// for when the next one is. The head follows the pointer, clamped to the row
/// just past the view's edge.
fn drag_head(
    ui: &Ui,
    content: Rect,
    view: Rect,
    text: &str,
    state: &mut OutputState,
    seen: Option<Pos2>,
) {
    let Some(at) = seen.or(state.last) else {
        return;
    };
    state.last = Some(at);
    let p = at - content.min.to_vec2();
    let room = room(view, content.height());
    let past = past_edge(p.y, view.top(), view.bottom());
    let step = state.auto.tick(past, room, ui.input(|i| i.time));
    if step.rows != 0 {
        // Rows down (positive) move the content up.
        #[expect(
            clippy::cast_precision_loss,
            reason = "a frame scrolls at most 15 rows (see EdgeScroll::tick)"
        )]
        let dy = -(step.rows as f32) * state.row_h;
        ui.scroll_with_delta_animation(vec2(0.0, dy), ScrollAnimation::none());
    }
    if let Some(delay) = step.repaint {
        ui.ctx().request_repaint_after(delay);
    }
    let half = state.row_h / 2.0;
    let held = Pos2::new(p.x, p.y.clamp(view.top() - half, view.bottom() + half));
    if let Some(head) = state.locate(text, held)
        && let Some(s) = &mut state.selection
        && s.head != head
    {
        s.head = head;
        state.unsettled = true;
    }
}
