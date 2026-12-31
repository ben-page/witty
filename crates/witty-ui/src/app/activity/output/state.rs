//! One expanded output's state, kept while a frame draws it: its chunks, their
//! heights (as laid out, or estimated for a width, scale and font), the laid
//! out chunks in view, and the selection with what the pointer is doing.

use std::ops::Range;
use std::sync::Arc;

use egui::text_selection::text_cursor_state::byte_index_from_char_index;
use egui::{FontId, Galley, Pos2, Rect, Ui, vec2};

use super::chunks::{Chunk, split};
use super::selection::Selection;
use super::{ChunkId, OutputId, OutputView};
use crate::galley_cache::{LayoutCache, LayoutKey};
use crate::pointer::EdgeScroll;

/// What the chunks' heights are for: a change in any of it estimates them
/// again.
#[derive(Clone, PartialEq)]
pub(super) struct Fit {
    pub(super) width: f32,
    pub(super) ppp: f32,
    pub(super) font: FontId,
}

impl Fit {
    /// What `key` lays chunks out for.
    pub(super) fn of(key: &LayoutKey) -> Self {
        Self {
            width: key.wrap_width,
            ppp: key.ppp,
            font: key.font.clone(),
        }
    }
}

/// A chunk laid out this frame: its index, its top in the content and its
/// galley.
pub(super) type Shown = (usize, f32, Arc<Galley>);

/// One output's state, kept while a frame draws it.
pub(super) struct OutputState {
    /// The answer it is for.
    pub(super) fetch: u64,
    pub(super) chunks: Vec<Chunk>,
    pub(super) line_chars: Vec<u32>,
    /// Each chunk's height at `fit`: as laid out, or estimated.
    pub(super) heights: Vec<f32>,
    /// Each chunk's height is as laid out at `fit`, not estimated.
    pub(super) laid_out: Vec<bool>,
    /// What `heights` are for; `None` before the first frame.
    pub(super) fit: Option<Fit>,
    /// The font's row height at `fit`.
    pub(super) row_h: f32,
    pub(super) selection: Option<Selection>,
    /// A press on the text is held: the selection's head follows the pointer.
    pub(super) dragging: bool,
    /// The drag's auto-scroll while held past the view's top or bottom edge.
    pub(super) auto: EdgeScroll,
    /// The pointer's last known position on screen in the drag: egui forgets
    /// it the pass after the pointer leaves the window, and the drag goes on.
    pub(super) last: Option<Pos2>,
    /// The selection changed since it was last given as the primary
    /// selection.
    pub(super) unsettled: bool,
    /// The chunks laid out this frame (kept for its capacity).
    pub(super) shown: Vec<Shown>,
    /// How far the next frame's scroll offset moves to keep the text in view
    /// still: this frame corrected the heights above it by that much.
    pub(super) pending: f32,
    /// Its scroll area, once drawn.
    pub(super) area: Option<egui::Id>,
    /// The frame that last drew it.
    pub(super) frame: u64,
}

impl OutputState {
    pub(super) fn new(output: OutputView<'_>) -> Self {
        let (chunks, line_chars) = split(output.text);
        Self {
            fetch: output.fetch,
            heights: vec![0.0; chunks.len()],
            laid_out: vec![false; chunks.len()],
            chunks,
            line_chars,
            fit: None,
            row_h: 0.0,
            selection: None,
            dragging: false,
            auto: EdgeScroll::default(),
            last: None,
            unsettled: false,
            shown: Vec::new(),
            pending: 0.0,
            area: None,
            frame: 0,
        }
    }

    /// The chunk in the view `top..bottom` (in the content) whose place
    /// on screen is kept, and its top: the first one in view that was laid
    /// out, the text last drawn there (a chunk only now scrolled into view
    /// has an estimated height, and correcting it must not move the text
    /// below it), else the first one in view. `None` while no chunk has a
    /// height.
    pub(super) fn anchor(&self, top: f32, bottom: f32) -> Option<(usize, f32)> {
        let mut first = None;
        let mut y = 0.0;
        for (i, h) in self.heights.iter().enumerate() {
            if y >= bottom && first.is_some() {
                break;
            }
            if y + h > top {
                if self.laid_out[i] {
                    return Some((i, y));
                }
                first = first.or(Some((i, y)));
            }
            y += h;
        }
        first
    }

    /// Lays out (or takes from `galleys`) the chunks of output `id`'s
    /// `text` in `view` moved down by `shift`, and a row beyond it, at `key`,
    /// into `shown` (their tops less `shift`). Returns the content's height.
    pub(super) fn place(
        &mut self,
        ui: &Ui,
        galleys: &mut LayoutCache<Arc<Galley>, ChunkId>,
        (id, text): (OutputId, &str),
        key: &LayoutKey,
        view: Rect,
        shift: f32,
    ) -> f32 {
        let lo = view.top() + shift - self.row_h;
        let hi = view.bottom() + shift + self.row_h;
        self.shown.clear();
        let mut y = 0.0;
        for (i, c) in self.chunks.iter().enumerate() {
            if y <= hi && y + self.heights[i] >= lo {
                let galley = galleys.get_or_layout((id, i), key.clone(), || {
                    let part = text[c.bytes.clone()].to_owned();
                    let (font, color) = (key.font.clone(), key.color);
                    ui.painter().layout(part, font, color, key.wrap_width)
                });
                self.heights[i] = galley.size().y;
                self.laid_out[i] = true;
                self.shown.push((i, y - shift, Arc::clone(galley)));
            }
            y += self.heights[i];
        }
        y
    }

    /// Chunk `i`'s top in the content.
    pub(super) fn top(&self, i: usize) -> f32 {
        self.heights[..i].iter().sum()
    }

    /// Estimates every chunk's height for `fit` unless they are for it.
    // A line's characters as a float: far below f32's exact range.
    #[allow(clippy::cast_precision_loss)]
    pub(super) fn refit(&mut self, ui: &Ui, fit: Fit) {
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
        self.laid_out.fill(false);
        self.row_h = row_h;
        self.fit = Some(fit);
    }

    /// The byte offset at `p` (in the content, from its top left) in the
    /// chunks laid out this frame; above them their start, below them their
    /// end.
    pub(super) fn locate(&self, text: &str, p: Pos2) -> Option<usize> {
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
        Some(bytes.start + byte_index_from_char_index(&text[bytes.clone()], cursor.index).0)
    }

    /// The selection's bytes, if any are selected.
    pub(super) fn selected(&self) -> Option<Range<usize>> {
        self.selection
            .map(Selection::range)
            .filter(|r| !r.is_empty())
    }
}
