//! An expanded row's output: monospace text in its own scroll area, at most
//! [`OUTPUT_MAX_H`] high, laid out only where that area's view shows it; and
//! the text of a message between agents, which its own list scrolls
//! ([`OutputCache::message_ui`]) and which is laid out whole while it is in view.
//!
//! An answer is split once into chunks of whole lines (`chunks`), whatever the
//! width; only a line far longer than any a log prints is cut, so every line
//! wraps as it would in one galley of the whole text. A frame lays out (or
//! takes from the cache) only the chunks in the view, and a row beyond each
//! edge for a drag that scrolls. Every other chunk counts as its height when
//! last laid out at this width, scale and font, or else as an estimate: each
//! of its lines' characters at the font's advance, wrapped at the width, at
//! the font's row height. So a new width lays out a view's worth of text, not
//! the whole of it.
//!
//! The selection is one range of byte offsets into the whole text, held here
//! for every chunk: egui's selection across labels ends when either end is not
//! drawn, and copies only the labels drawn. A press, a drag, a shift-press, a
//! double-click (a word) or a triple-click (a line) sets it. Once
//! the button is up, that slice of the whole text becomes the primary
//! selection (egui's `TextSelectionSettled`); the Copy command copies it
//! (`selected_text`). egui's `Copy` and `Cut` events do nothing here: Ctrl+C
//! is the program's, as in the panes (#663). A selected newline between two
//! chunks (it is in neither's galley) shows as egui shows one in a galley: a mark half a
//! row wide after the first chunk's last row. Escape routed to the panes
//! (after menus and keyboard modes), or a press elsewhere on
//! the panes, ends it, as do select mode and Select All; a press on the menu
//! bar, the tab bar or anything drawn over the panes leaves it, so Edit › Copy
//! can copy it (#665). A drag held past the view's top or
//! bottom edge keeps scrolling it, whole rows at a time, while the pointer is
//! still. While a dialog, the Overview or menu mode over it covers the panes,
//! or covered them as the frame started (an Escape that closed the Overview),
//! none of that acts (the panels draw before them, #579), and a drag held then
//! ends as its release would, as one does when the window loses focus.
//!
//! Known limits: a selection does not continue into another label; while one
//! is held, the chunk it is drawn on is cloned each frame (up to 16 KiB, not
//! measured); a single line over 16 KiB shows a row break at each cut; on the
//! frame that corrects the offset after a height estimate changes, the scroll
//! bar's thumb lags by one frame (the text does not move).
//!
//! The module `chunks` splits the text; `selection` holds the selection and
//! what acts on it; `state` holds one output's chunks, heights and selection
//! and lays its chunks out; `tests` draws an output alone and drives it with
//! egui's events.

use std::collections::HashMap;
use std::sync::Arc;

use egui::epaint::TextShape;
use egui::epaint::text::ByteIndex;
use egui::text::CCursor;
use egui::text_selection::CCursorRange;
use egui::text_selection::text_cursor_state::char_index_from_byte_index;
use egui::text_selection::visuals::paint_text_selection;
use egui::{
    CornerRadius, FontId, Frame, Galley, Id, Margin, Pos2, Rect, Role, ScrollArea, Sense, Ui,
    WidgetInfo, vec2,
};
use witty_protocol::{AgentMessageView, TerminalId};

use super::PanelFrame;
use crate::activity::{ActivityPanel, OutputView, RowView};
use crate::galley_cache::{AtlasState, LayoutCache, LayoutKey};
use crate::messages::MessageFeed;

/// Most height of an expanded entry's output, in points.
const OUTPUT_MAX_H: f32 = 300.0;

/// A text drawn here, by what it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::app) enum OutputId {
    /// A command's output: its terminal and entry.
    Command(TerminalId, u64),
    /// A message between agents.
    Message {
        /// The terminal whose panel shows it, since two panels can show one
        /// message; `None` on a page of all conversations.
        place: Option<TerminalId>,
        /// The message.
        id: u64,
    },
}

/// A chunk of an output: the output and the chunk's index.
type ChunkId = (OutputId, usize);

/// Where a text is drawn, and which of its chunks are laid out.
#[derive(Clone, Copy)]
enum Place {
    /// Next in its `Ui`, as wide as that: the chunks in the view, while the
    /// others count as their estimated heights.
    Next,
    /// From a point, so wide, as the widget of an id: every chunk, so its
    /// height is exact.
    At(Pos2, f32, Id),
}

/// The input the outputs' selections take in a frame.
#[derive(Clone, Copy, Debug, Default)]
pub(in crate::app) enum OutputInput {
    /// A dialog, the Overview or menu mode over it covers the panes
    /// (`covers_panes`, the panes' own rule): none.
    #[default]
    Covered,
    /// The pointer and Escape act.
    Open {
        /// Whether a button was pressed on the panes: in their area, with
        /// nothing drawn over them there (`ClientApp::pressed_panes`).
        pressed_panes: bool,
        /// Escape reached the panes after popups, modes and shortcuts.
        escape: bool,
    },
}

/// The activity panels' expanded outputs and messages: their chunks' layouts (kept while
/// drawn, laid out again when the answer, width, scale, font or text color
/// change or egui rebuilds its font atlas) and each output's chunks, heights
/// and selection (kept while drawn).
#[derive(Default)]
pub(in crate::app) struct OutputCache {
    galleys: LayoutCache<Arc<Galley>, ChunkId>,
    outputs: HashMap<OutputId, OutputState>,
    frame: u64,
    /// What this frame's pointer and Escape do to a selection.
    input: OutputInput,
    /// Whether the panes were covered when the frame started, before the
    /// key pass: a key there that ends the cover (Escape closing the
    /// Overview) is still the cover's when the outputs draw (#579).
    covered_at_start: bool,
    /// The key pass routed an Escape to the panes this frame.
    pane_escape: bool,
}

impl OutputCache {
    /// Starts a frame; `atlas` is read as [`LayoutCache::begin_frame`] reads
    /// it. `input`: what the pointer and Escape do to a selection.
    pub(in crate::app) fn begin_frame(
        &mut self,
        atlas: impl FnOnce() -> AtlasState,
        input: OutputInput,
    ) {
        self.frame += 1;
        self.input = input;
        self.galleys.begin_frame(atlas);
    }

    /// Notes whether the panes are covered as the frame starts, before the
    /// key pass; [`Self::take_covered_at_start`] reads it once.
    pub(in crate::app) fn note_covered_at_start(&mut self, covered: bool) {
        self.covered_at_start = covered;
        self.pane_escape = false;
    }

    /// Only an Escape the panes got may end an activity selection.
    pub(in crate::app) fn note_pane_escape(&mut self) {
        self.pane_escape = true;
    }

    /// Whether the key pass sent an Escape to the panes this frame.
    pub(in crate::app) fn take_pane_escape(&mut self) -> bool {
        std::mem::take(&mut self.pane_escape)
    }

    /// Whether the panes were covered as this frame started; false once
    /// read, so a cover never outlasts its frame.
    pub(in crate::app) fn take_covered_at_start(&mut self) -> bool {
        std::mem::take(&mut self.covered_at_start)
    }

    /// Ends a frame: drops what it did not draw.
    pub(in crate::app) fn end_frame(&mut self, atlas: impl FnOnce() -> AtlasState) {
        let frame = self.frame;
        self.outputs.retain(|_, s| s.frame == frame);
        self.galleys.end_frame(atlas);
    }

    /// Draws message `id`'s text in `font` in `rect`, `view` (from the text's
    /// top left) of it shown, with the selection, which the pointer and Escape
    /// act on here. The whole text is laid out, so it is as high as
    /// [`Self::message_height`] says. It takes no space in `ui`.
    pub(in crate::app) fn message_ui(
        &mut self,
        ui: &mut Ui,
        (rect, view): (Rect, Rect),
        id: OutputId,
        text: OutputView<'_>,
        font: &FontId,
    ) {
        let place = Place::At(rect.min, rect.width(), ui.scope_id().with(id));
        self.text_ui(ui, view, id, text, (font, place));
    }

    /// How high message `id`'s text is in `font`, `width` wide: laid out, or
    /// taken from the cache.
    pub(in crate::app) fn message_height(
        &mut self,
        ui: &Ui,
        width: f32,
        id: OutputId,
        text: OutputView<'_>,
        font: &FontId,
    ) -> f32 {
        let key = layout_key(ui, width, text, font);
        let state = state_of(&mut self.outputs, self.frame, id, text);
        state.refit(ui, Fit::of(&key));
        let all = Rect::EVERYTHING;
        state.place(ui, &mut self.galleys, (id, text.text), &key, all, 0.0)
    }

    /// The message shown at `place` that holds a selection, or a drag that
    /// makes one. A text that is not drawn in a frame loses it.
    pub(in crate::app) fn selected_message(&self, place: Option<TerminalId>) -> Option<u64> {
        self.outputs.iter().find_map(|(&id, s)| match id {
            OutputId::Message { place: at, id } if at == place => {
                (s.dragging || s.selection.is_some()).then_some(id)
            }
            OutputId::Message { .. } | OutputId::Command(..) => None,
        })
    }

    /// Draws `output` (not empty) of output `id` in a scroll area's content
    /// `ui`, whose view (in the content) is `view`: the chunks `place` lays
    /// out, and the selection, which the pointer and Escape act on here.
    fn text_ui(
        &mut self,
        ui: &mut Ui,
        view: Rect,
        id: OutputId,
        output: OutputView<'_>,
        (font, place): (&FontId, Place),
    ) {
        let Self {
            galleys,
            outputs,
            frame,
            input,
            ..
        } = self;
        let state = state_of(outputs, *frame, id, output);
        let text = output.text;
        let (width, laid) = match place {
            Place::Next => (ui.available_width(), view),
            Place::At(_, width, _) => (width, Rect::EVERYTHING),
        };
        let key = layout_key(ui, width, output, font);
        let color = key.color;

        // Lay out the chunks in the view and a row beyond it, placing every
        // chunk at its height: as laid out, or estimated. The anchor (the
        // first chunk in view that was laid out, see `OutputState::anchor`)
        // keeps its place on screen however the heights above it change
        // (a new fit, a chunk above laid out): the text is drawn `shift`
        // higher in the content this frame, and the next frame's offset moves
        // by `shift`. A pass that changes the heights above that chunk again
        // places the view again.
        let anchor = state.anchor(view.top(), view.bottom());
        state.refit(ui, Fit::of(&key));
        let moved = |s: &OutputState| anchor.map_or(0.0, |(k, y)| s.top(k) - y);
        let mut shift = moved(state);
        let mut y = 0.0;
        for _ in 0..3 {
            y = state.place(ui, galleys, (id, text), &key, laid, shift);
            let now = moved(state);
            if (now - shift).abs() < 0.01 {
                break;
            }
            shift = now;
        }
        // The shift the shown chunks were placed with.
        if let Some(&(i, top, _)) = state.shown.first() {
            shift = state.top(i) - top;
        }
        state.pending += shift;

        // As a selectable label senses (a drag scrolls a touch screen).
        let touch = ui.input(egui::InputState::has_touch_screen);
        let sense = if touch {
            Sense::click()
        } else {
            Sense::click_and_drag()
        } - Sense::FOCUSABLE;
        // One chunk is as wide as its text, as a label is; more span the
        // width, so a press beside short lines in view lands on the text.
        let wide = if state.chunks.len() > 1 {
            width
        } else {
            state
                .shown
                .iter()
                .map(|(_, _, g)| g.size().x)
                .fold(0.0, f32::max)
        };
        let size = vec2(wide, y);
        let (rect, resp) = match place {
            Place::Next => ui.allocate_exact_size(size, sense),
            Place::At(min, _, id) => {
                let rect = Rect::from_min_size(min, size);
                (rect, ui.interact(rect, id, sense))
            }
        };
        let origin = rect.min;
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, ui.is_enabled(), text));
        select(ui, &resp, view, text, state, *input);

        let selected = state.selected();
        for (i, top, galley) in state.shown.drain(..) {
            let pos = origin + vec2(0.0, top);
            if !ui.is_rect_visible(Rect::from_min_size(pos, galley.size())) {
                continue;
            }
            let mut galley = galley;
            let bytes = &state.chunks[i].bytes;
            if let Some(s) = &selected
                && s.start < bytes.end
                && s.end > bytes.start
            {
                let part = &text[bytes.clone()];
                let char_at =
                    |b: usize| char_index_from_byte_index(part, ByteIndex(b - bytes.start));
                let (from, to) = (
                    char_at(s.start.max(bytes.start)),
                    char_at(s.end.min(bytes.end)),
                );
                let range = CCursorRange::two(CCursor::new(from), CCursor::new(to));
                paint_text_selection(&mut galley, ui.visuals(), &range, None);
            }
            if let Some(s) = &selected
                && join_mark(&state.chunks, i, s)
                && let Some(row) = galley.rows.last()
            {
                // After the last row, half a row wide, as egui marks a
                // selected newline in a galley (`paint_text_selection`).
                let min = pos + row.pos.to_vec2() + vec2(row.size.x, 0.0);
                let mark = Rect::from_min_size(min, vec2(row.height() / 2.0, row.size.y));
                ui.painter()
                    .rect_filled(mark, 0.0, ui.visuals().selection.bg_fill);
            }
            ui.painter().add(TextShape::new(pos, galley, color));
        }
    }

    /// The scroll offset output `id`'s area takes this frame: its last one
    /// moved by the heights corrected above its view, if any were.
    fn take_offset(&mut self, ctx: &egui::Context, id: OutputId) -> Option<f32> {
        let state = self.outputs.get_mut(&id)?;
        if state.pending == 0.0 {
            return None;
        }
        let area = egui::scroll_area::State::load(ctx, state.area?)?;
        let offset = area.unclamped_offset().y + std::mem::take(&mut state.pending);
        Some(offset)
    }

    /// Notes the scroll area output `id` was drawn in.
    fn drawn_in(&mut self, id: OutputId, area: egui::Id) {
        if let Some(state) = self.outputs.get_mut(&id) {
            state.area = Some(area);
        }
    }

    /// The text an output's or a message's selection holds, read from `panels`
    /// (the window's activity panels) and `feed`, if one has a non-empty
    /// selection and its row still shows the answer the selection was made in:
    /// collapsed, or fetched again and not yet drawn, it holds none. A press on
    /// an output ends every other's selection (`select`), so at most one has one.
    pub(in crate::app) fn selected_text<'a>(
        &self,
        panels: &'a HashMap<TerminalId, ActivityPanel>,
        feed: &'a MessageFeed,
    ) -> Option<&'a str> {
        self.outputs.iter().find_map(|(&id, s)| {
            let bytes = s.selected()?;
            let output = match id {
                OutputId::Command(term, entry) => {
                    let mut rows = panels.get(&term)?.rows();
                    rows.find(|r| r.entry.id == entry)?.output
                }
                OutputId::Message { id, .. } => feed.message(id).map(|m| message_text(feed, m)),
            };
            let output = output.filter(|o| o.fetch == s.fetch)?;
            // A range that is not on character boundaries gives nothing.
            output.text.get(bytes)
        })
    }

    /// Ends every output's selection and drag; none becomes the primary
    /// selection. Another selection is taking over (select mode, Select
    /// All).
    pub(in crate::app) fn end_selection(&mut self) {
        for s in self.outputs.values_mut() {
            s.selection = None;
            s.unsettled = false;
            selection::stop(s);
        }
    }

    /// How many chunk layouts are cached: those drawn in the last frame.
    #[cfg(test)]
    pub(in crate::app) fn galleys(&self) -> usize {
        self.galleys.len()
    }

    /// Whether any output drawn has a selection.
    #[cfg(test)]
    pub(in crate::app) fn has_selection(&self) -> bool {
        self.outputs.values().any(|s| s.selection.is_some())
    }

    /// Output `id`'s content height as its scroll area takes it.
    #[cfg(test)]
    fn content_height(&self, id: OutputId) -> Option<f32> {
        self.outputs.get(&id).map(|s| s.heights.iter().sum())
    }
}

/// The text of `m`, of `feed`, as it is drawn here.
pub(in crate::app) fn message_text<'a>(
    feed: &MessageFeed,
    m: &'a AgentMessageView,
) -> OutputView<'a> {
    OutputView {
        text: &m.text,
        truncated: false,
        fetch: feed.generation(),
    }
}

/// The state of text `id`, made anew when `output` is another answer, and kept
/// for `frame`.
fn state_of<'a>(
    outputs: &'a mut HashMap<OutputId, OutputState>,
    frame: u64,
    id: OutputId,
    output: OutputView<'_>,
) -> &'a mut OutputState {
    let state = outputs
        .entry(id)
        .or_insert_with(|| OutputState::new(output));
    if state.fetch != output.fetch {
        *state = OutputState::new(output);
    }
    state.frame = frame;
    state
}

/// What `output`'s chunks are laid out with, `width` wide in `font`.
fn layout_key(ui: &Ui, width: f32, output: OutputView<'_>, font: &FontId) -> LayoutKey {
    LayoutKey {
        fetch: output.fetch,
        wrap_width: width,
        ppp: ui.pixels_per_point(),
        font: font.clone(),
        color: ui.visuals().text_color(),
    }
}

/// An expanded row's output: "Loading…" until it arrives, then its text
/// (or "No output.") in a scroll area at most [`OUTPUT_MAX_H`] high, and
/// "Output cut short." under it when the server cut it.
pub(super) fn output_ui(ui: &mut Ui, row: RowView<'_>, mono: &FontId, f: &mut PanelFrame<'_>) {
    let term = f.term;
    Frame::new()
        // A text field's fill: chrome text reads on it, and the scroll
        // bar's track (`extreme_bg_color`) shows on it.
        .fill(ui.visuals().text_edit_bg_color())
        .inner_margin(Margin::same(4))
        .corner_radius(CornerRadius::same(2))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let Some(output) = row.output else {
                ui.weak("Loading…");
                return;
            };
            // Not animated: a scroll asked for in a pass (a drag held past
            // the edge) moves the offset at that pass's end, so the next
            // pass's view shows it. egui moves an animated one in the next
            // pass, after placing its view, so the view would lag a pass
            // behind the rows asked for, and that pass's correction of the
            // heights above the view (`take_offset`) would be overwritten.
            let mut area = ScrollArea::vertical()
                .id_salt(("witty-activity-output", term.0, row.entry.id))
                .max_height(OUTPUT_MAX_H)
                .auto_shrink([false, true])
                .animated(false);
            if output.text.is_empty() {
                area.show(ui, |ui| ui.weak("No output."));
            } else {
                let id = OutputId::Command(term, row.entry.id);
                if let Some(offset) = f.outputs.take_offset(ui.ctx(), id) {
                    area = area.vertical_scroll_offset(offset);
                }
                let shown = area.show_viewport(ui, |ui, view| {
                    f.outputs.text_ui(ui, view, id, output, (mono, Place::Next));
                });
                f.outputs.drawn_in(id, shown.id);
            }
            if output.truncated {
                ui.weak("Output cut short.");
            }
        });
    ui.add_space(2.0);
}

mod chunks;
mod selection;
mod state;
use selection::{join_mark, select};
use state::{Fit, OutputState};

#[cfg(test)]
mod tests;
