//! An expanded row's output: monospace text in its own scroll area, at most
//! [`OUTPUT_MAX_H`] high, laid out only where that area's view shows it.
//!
//! An answer is split once into chunks of whole lines, at most
//! [`CHUNK_BYTES`] each (a longer line is cut), whatever the width. A frame
//! lays out (or takes from the cache) only the chunks in the view, and a row
//! beyond each edge for a drag that scrolls. Every other chunk counts as its
//! height when last laid out at this width, scale and font, or else as an
//! estimate: each of its lines' characters at the font's advance, wrapped at
//! the width, at the font's row height. So a new width lays out a view's
//! worth of text, not the whole of it.
//!
//! The selection is one range of byte offsets into the whole text, held here
//! for every chunk: egui's selection across labels ends when either end is not
//! drawn, and copies only the labels drawn. A press, a drag, a shift-press, a
//! double-click (a word) or a triple-click (a line) sets it; egui's `Copy` or
//! `Cut` event, and its end (the primary selection, egui's
//! `TextSelectionSettled`), copy that slice of the whole text. Escape or a
//! press elsewhere ends it.
//!
//! The module `selection` holds the selection and what acts on it; `tests`
//! draws an output alone and drives it with egui's events.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use egui::epaint::TextShape;
use egui::epaint::text::ByteIndex;
use egui::text::CCursor;
use egui::text_selection::CCursorRange;
use egui::text_selection::text_cursor_state::{
    byte_index_from_char_index, char_index_from_byte_index,
};
use egui::text_selection::visuals::paint_text_selection;
use egui::{
    CornerRadius, FontId, Frame, Galley, Margin, Pos2, Rect, Role, ScrollArea, Sense, Ui,
    WidgetInfo, vec2,
};
use jetty_protocol::TerminalId;

use super::PanelFrame;
use crate::activity::{OutputView, RowView};
use crate::app::galley_cache::{AtlasState, LayoutCache, LayoutKey};

/// Most height of an expanded entry's output, in points.
const OUTPUT_MAX_H: f32 = 300.0;
/// Most bytes in one chunk: a few views' worth of lines at the panel's
/// widths, so a frame lays out one to three.
const CHUNK_BYTES: usize = 1024;

/// An output: its terminal and entry.
type OutputId = (TerminalId, u64);

/// A run of whole lines of an output, or a piece of a line longer than
/// [`CHUNK_BYTES`].
struct Chunk {
    /// Its bytes in the whole text. The newline between two chunks is in
    /// neither.
    bytes: Range<usize>,
    /// Its lines' lengths, in [`OutputState::line_chars`].
    lines: Range<usize>,
}

/// Splits `text` into chunks and its lines' lengths in characters (the
/// newline not counted; a line cut between two chunks counts once in each).
fn split(text: &str) -> (Vec<Chunk>, Vec<u32>) {
    let count = |s: &str| u32::try_from(s.chars().count()).unwrap_or(u32::MAX);
    let mut chunks = Vec::new();
    let mut line_chars = Vec::new();
    // The open chunk's first byte and first line; the next line's first byte.
    let (mut start, mut first, mut at) = (0, 0, 0);
    loop {
        let eol = text[at..].find('\n').map_or(text.len(), |i| at + i);
        if at > start && eol - start > CHUNK_BYTES {
            // The line does not fit: the chunk ends before its newline.
            chunks.push(Chunk {
                bytes: start..at - 1,
                lines: first..line_chars.len(),
            });
            (start, first) = (at, line_chars.len());
        }
        if eol - start > CHUNK_BYTES {
            // One line longer than a chunk: cut at a character boundary.
            let mut cut = start + CHUNK_BYTES;
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            line_chars.push(count(&text[start..cut]));
            chunks.push(Chunk {
                bytes: start..cut,
                lines: first..line_chars.len(),
            });
            (start, first, at) = (cut, line_chars.len(), cut);
            continue;
        }
        line_chars.push(count(&text[at..eol]));
        if eol == text.len() {
            chunks.push(Chunk {
                bytes: start..eol,
                lines: first..line_chars.len(),
            });
            return (chunks, line_chars);
        }
        at = eol + 1;
    }
}

/// What the chunks' heights are for: a change in any of it estimates them
/// again.
#[derive(Clone, PartialEq)]
struct Fit {
    width: f32,
    ppp: f32,
    font: FontId,
}

/// A chunk laid out this frame: its index, its top in the content and its
/// galley.
type Shown = (usize, f32, Arc<Galley>);

/// One output's state, kept while a frame draws it.
struct OutputState {
    /// The answer it is for.
    fetch: u64,
    chunks: Vec<Chunk>,
    line_chars: Vec<u32>,
    /// Each chunk's height at `fit`: as laid out, or estimated.
    heights: Vec<f32>,
    /// What `heights` are for; `None` before the first frame.
    fit: Option<Fit>,
    /// The font's row height at `fit`.
    row_h: f32,
    selection: Option<Selection>,
    /// A press on the text is held: the selection's head follows the pointer.
    dragging: bool,
    /// The selection changed since it was last given as the primary
    /// selection.
    unsettled: bool,
    /// The chunks laid out this frame (kept for its capacity).
    shown: Vec<Shown>,
    /// The frame that last drew it.
    frame: u64,
}

impl OutputState {
    fn new(output: OutputView<'_>) -> Self {
        let (chunks, line_chars) = split(output.text);
        Self {
            fetch: output.fetch,
            heights: vec![0.0; chunks.len()],
            chunks,
            line_chars,
            fit: None,
            row_h: 0.0,
            selection: None,
            dragging: false,
            unsettled: false,
            shown: Vec::new(),
            frame: 0,
        }
    }

    /// Estimates every chunk's height for `fit` unless they are for it.
    // A line's characters as a float: far below f32's exact range.
    #[allow(clippy::cast_precision_loss)]
    fn refit(&mut self, ui: &Ui, fit: Fit) {
        if self.fit.as_ref() == Some(&fit) {
            return;
        }
        let (advance, row_h) = ui
            .ctx()
            .fonts_mut(|f| (f.glyph_width(&fit.font, '0'), f.row_height(&fit.font)));
        let row_h = (row_h * fit.ppp).round() / fit.ppp;
        let cols = (fit.width / advance.max(0.1)).floor().max(1.0);
        for (h, c) in self.heights.iter_mut().zip(&self.chunks) {
            let rows: f32 = self.line_chars[c.lines.clone()]
                .iter()
                .map(|&n| (n as f32 / cols).ceil().max(1.0))
                .sum();
            *h = rows * row_h;
        }
        self.row_h = row_h;
        self.fit = Some(fit);
    }

    /// The byte offset at `p` (in the content, from its top left) in the
    /// chunks laid out this frame, and the cursor's rect there (in the
    /// content); above them their start, below them their end.
    fn locate(&self, text: &str, p: Pos2) -> Option<(usize, Rect)> {
        let (first, last) = (self.shown.first()?, self.shown.last()?);
        let (i, top, galley) = if p.y < first.1 {
            first
        } else {
            self.shown
                .iter()
                .find(|(_, top, g)| p.y < top + g.size().y)
                .unwrap_or(last)
        };
        let bytes = &self.chunks[*i].bytes;
        let cursor = galley.cursor_from_pos(vec2(p.x, p.y - top));
        let at = bytes.start + byte_index_from_char_index(&text[bytes.clone()], cursor.index).0;
        let rect = galley.pos_from_cursor(cursor).translate(vec2(0.0, *top));
        Some((at, rect))
    }

    /// The selection's bytes, if any are selected.
    fn selected(&self) -> Option<Range<usize>> {
        self.selection
            .map(Selection::range)
            .filter(|r| !r.is_empty())
    }
}

/// The activity panels' expanded outputs: their chunks' layouts (kept while
/// drawn, laid out again when the answer, width, scale, font or text color
/// change or egui rebuilds its font atlas) and each output's chunks, heights
/// and selection (kept while drawn).
#[derive(Default)]
pub(in crate::app) struct OutputCache {
    galleys: LayoutCache<Arc<Galley>, (TerminalId, u64, usize)>,
    outputs: HashMap<OutputId, OutputState>,
    frame: u64,
}

impl OutputCache {
    /// Starts a frame; `atlas` is read as [`LayoutCache::begin_frame`] reads
    /// it.
    pub(in crate::app) fn begin_frame(&mut self, atlas: impl FnOnce() -> AtlasState) {
        self.frame += 1;
        self.galleys.begin_frame(atlas);
    }

    /// Ends a frame: drops what it did not draw.
    pub(in crate::app) fn end_frame(&mut self, atlas: impl FnOnce() -> AtlasState) {
        let frame = self.frame;
        self.outputs.retain(|_, s| s.frame == frame);
        self.galleys.end_frame(atlas);
    }

    /// Draws `output` (not empty) of output `id` in a scroll area's content
    /// `ui`, whose view (in the content) is `view`: the chunks in it, and the
    /// selection, which the pointer, Escape and copy act on here.
    fn text_ui(
        &mut self,
        ui: &mut Ui,
        view: Rect,
        id: OutputId,
        output: OutputView<'_>,
        mono: &FontId,
    ) {
        let Self {
            galleys,
            outputs,
            frame,
        } = self;
        let state = outputs
            .entry(id)
            .or_insert_with(|| OutputState::new(output));
        if state.fetch != output.fetch {
            *state = OutputState::new(output);
        }
        state.frame = *frame;
        let text = output.text;
        let width = ui.available_width();
        let color = ui.visuals().text_color();
        let key = LayoutKey {
            fetch: output.fetch,
            wrap_width: width,
            ppp: ui.pixels_per_point(),
            font: mono.clone(),
            color,
        };
        state.refit(
            ui,
            Fit {
                width,
                ppp: key.ppp,
                font: mono.clone(),
            },
        );

        // Lay out the chunks in the view and a row beyond it, placing every
        // chunk at its height: as laid out, or estimated.
        let (lo, hi) = (view.top() - state.row_h, view.bottom() + state.row_h);
        state.shown.clear();
        let mut y = 0.0;
        for (i, c) in state.chunks.iter().enumerate() {
            if y <= hi && y + state.heights[i] >= lo {
                let galley = galleys.get_or_layout((id.0, id.1, i), key.clone(), || {
                    let part = text[c.bytes.clone()].to_owned();
                    ui.painter().layout(part, mono.clone(), color, width)
                });
                state.heights[i] = galley.size().y;
                state.shown.push((i, y, Arc::clone(galley)));
            }
            y += state.heights[i];
        }

        // As a selectable label senses (a drag scrolls a touch screen).
        let touch = ui.input(egui::InputState::has_touch_screen);
        let sense = if touch {
            Sense::click()
        } else {
            Sense::click_and_drag()
        } - Sense::FOCUSABLE;
        // As wide as the widest text laid out, as a label is.
        let wide = state
            .shown
            .iter()
            .map(|(_, _, g)| g.size().x)
            .fold(0.0, f32::max);
        let (rect, resp) = ui.allocate_exact_size(vec2(wide, y), sense);
        let origin = rect.min;
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, ui.is_enabled(), text));
        select(ui, &resp, origin, view, text, state);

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
            ui.painter().add(TextShape::new(pos, galley, color));
        }
    }

    /// How many chunk layouts are cached: those drawn in the last frame.
    #[cfg(test)]
    fn galleys(&self) -> usize {
        self.galleys.len()
    }

    /// Output `id`'s content height as its scroll area takes it.
    #[cfg(test)]
    fn content_height(&self, id: OutputId) -> Option<f32> {
        self.outputs.get(&id).map(|s| s.heights.iter().sum())
    }
}

/// An expanded row's output: "Loading…" until it arrives, then its text
/// (or "No output.") in a scroll area at most [`OUTPUT_MAX_H`] high, and
/// "Output cut short." under it when the server cut it.
pub(super) fn output_ui(ui: &mut Ui, row: RowView<'_>, mono: &FontId, f: &mut PanelFrame<'_>) {
    let term = f.term;
    Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .inner_margin(Margin::same(4))
        .corner_radius(CornerRadius::same(2))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let Some(output) = row.output else {
                ui.weak("Loading…");
                return;
            };
            let area = ScrollArea::vertical()
                .id_salt(("jetty-activity-output", term.0, row.entry.id))
                .max_height(OUTPUT_MAX_H)
                .auto_shrink([false, true]);
            if output.text.is_empty() {
                area.show(ui, |ui| ui.weak("No output."));
            } else {
                let id = (term, row.entry.id);
                area.show_viewport(ui, |ui, view| {
                    f.outputs.text_ui(ui, view, id, output, mono);
                });
            }
            if output.truncated {
                ui.weak("Output cut short.");
            }
        });
    ui.add_space(2.0);
}

mod selection;
use selection::{Selection, select};

#[cfg(test)]
mod tests;
