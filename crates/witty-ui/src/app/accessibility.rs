//! `announcements` coalesces changed output for screen readers.
//! AccessKit text for the terminal with the keyboard. The renderer draws
//! glyphs directly, so egui can't infer the text or the insertion point.

mod announcements;
#[cfg(test)]
mod tests;

use egui::accesskit::{self, Role, TextDirection, TextPosition, TextSelection};
use egui::{Id, Rect, Ui, UiBuilder, Vec2, vec2};
use witty_protocol::{DecodedCell, Pos, ScreenView, flags};

use super::{ClientApp, panes::terminal_widget_id, window_has_focus};
use crate::term_view::TermView;
pub(super) use announcements::Announcer;
use announcements::Screen;

// The adapter receives a full tree each frame. Bound both the number of
// runs and the cells described, including for grids sized by another window.
const MAX_ROWS: u16 = 1024;
const MAX_CELLS: usize = 128 * 1024;
// Word starts are u8 indices. Leave room for a hard newline.
const RUN_COLS: usize = 254;

impl ClientApp {
    pub(super) fn reset_announcements(&mut self) {
        self.announcer = Announcer::default();
    }

    pub(super) fn accessible_terminal(&mut self, ui: &Ui) {
        let Some(screen) = self.terminal_text(ui) else {
            self.reset_announcements();
            return;
        };
        self.announcer.update(ui.ctx(), screen);
    }

    fn terminal_text(&self, ui: &Ui) -> Option<Screen> {
        let id = terminal_widget_id();
        if !ui.ctx().has_accesskit_node(id)
            || !window_has_focus(ui.ctx())
            || !ui.memory(|m| m.has_focus(id))
            || self.dialog.is_open()
            || self.overview.is_some()
            || self.upgrade.holds_input()
        {
            return None;
        }
        let term = self.key_target()?;
        if !self.shown_terminal(term) {
            return None;
        }
        let view = self.mirror.term(term)?;
        let mut shown = self.shown_of(term)?;
        if !self.scratch_has_keyboard()
            && let Some(cover) = self.mirror.scratch_rect()
        {
            shown.min.y = shown.min.y.max(cover.bottom());
        }
        if !shown.is_positive() || !view.grid.is_consistent() {
            return None;
        }
        let (cols, rows) = self.cells_in(shown);
        let cols = cols.min(view.grid.cols());
        let cell = vec2(self.cell_px.0, self.cell_px.1) / self.ppp;
        let origin = self.drawn_of(term)?.min;
        let mut first = self.cell(term, shown.left_top())?.row;
        // A row cut by the scratch edge can still contain an entire
        // line of text. Begin with the first wholly uncovered row.
        if origin.y + f32::from(first) * cell.y < shown.top() {
            first = first.saturating_add(1);
        }
        let rows = rows.min(view.grid.rows().saturating_sub(first));
        if cols == 0 || rows == 0 {
            return None;
        }
        let budget = u16::try_from(MAX_CELLS / usize::from(cols)).unwrap_or(u16::MAX);
        let end = first + rows;
        let first = end - rows.min(budget).min(MAX_ROWS);
        let covers = self.pane_covers(term);
        let mut screen = Screen {
            term,
            cols,
            rows: Vec::with_capacity(usize::from(end - first)),
        };
        let mut caret = None;
        for row in first..end {
            let at = origin + vec2(0.0, f32::from(row) * cell.y);
            let line = Line {
                id: id.with(row),
                rect: Rect::from_min_size(at, vec2(f32::from(cols) * cell.x, cell.y)),
                cell,
                newline: row + 1 < end && !wraps(view, row),
            };
            let cursor = view.grid.cursor;
            let col = (cursor.visible && cursor.row == row && cursor.col < cols)
                .then_some(usize::from(cursor.col));
            let overlaps = covers.clone().any(|r| r.intersect(line.rect).is_positive());
            let (text, point) = line.add(ui, &view.grid.row(row)[..usize::from(cols)], col, |r| {
                shown.contains_rect(r)
                    && (!overlaps || !covers.clone().any(|cover| cover.intersect(r).is_positive()))
            });
            caret = caret.or(point);
            let pos = view
                .row_starts
                .get(usize::from(row))
                .copied()
                .unwrap_or_else(|| Pos::new(ScreenView::Primary, u64::from(row), 0));
            screen.rows.push((pos, text));
        }
        ui.ctx().accesskit_node_builder(id, |node| {
            node.set_role(Role::Terminal);
            node.set_label("Terminal");
            node.set_bounds(bounds(shown));
            if let Some(focus) = caret {
                node.set_text_selection(TextSelection {
                    anchor: focus,
                    focus,
                });
            }
        });
        // A history view is readable, but isn't new output.
        (view.viewport_offset == 0).then_some(screen)
    }
}

fn wraps(view: &TermView, row: u16) -> bool {
    let index = usize::from(row);
    matches!(view.row_starts.get(index..=index+1),Some([a,b]) if a.screen == b.screen && a.line == b.line && a.offset < b.offset)
}

fn bounds(rect: Rect) -> accesskit::Rect {
    accesskit::Rect {
        x0: rect.min.x.into(),
        x1: rect.max.x.into(),
        y0: rect.min.y.into(),
        y1: rect.max.y.into(),
    }
}

fn content(cell: &DecodedCell) -> &str {
    if cell.style.flags & flags::HIDDEN != 0 || cell.text.is_empty() {
        " "
    } else if cell.text.len() > usize::from(u8::MAX) {
        // An AccessKit character has a one-byte UTF-8 length field.
        "�"
    } else {
        &cell.text
    }
}

struct Line {
    id: Id,
    rect: Rect,
    cell: Vec2,
    newline: bool,
}

impl Line {
    fn add(
        &self,
        ui: &Ui,
        cells: &[DecodedCell],
        cursor: Option<usize>,
        visible: impl Fn(Rect) -> bool,
    ) -> (String, Option<TextPosition>) {
        // Treat both halves of a wide glyph as one. The same mask applies
        // to text runs, their lengths, the cursor and polite announcements.
        let glyph = |col: usize| {
            let cell = &cells[col];
            let wide = cells.get(col + 1).is_some_and(|c| c.wide_spacer);
            let width = 1 + usize::from(wide);
            let mut rect = self.rect;
            rect.min.x += self.x(col);
            rect.max.x = self.rect.min.x + self.x(col + width);
            let shown = (wide || cell.style.flags & flags::WIDE == 0) && visible(rect);
            (width, shown)
        };
        let cursor = cursor.filter(|&col| {
            let left = col.saturating_sub(usize::from(cells[col].wide_spacer));
            glyph(left).1
        });
        let end = cells
            .iter()
            .enumerate()
            .rposition(|(i, cell)| !cell.wide_spacer && content(cell) != " " && glyph(i).1)
            .map_or(0, |i| i + 1)
            .max(cursor.unwrap_or(0));
        let mut text = String::new();
        let mut col = 0;
        let mut index = 0usize;
        let mut caret = None;
        let mut in_word = false;
        loop {
            let id = self.id.with(index);
            let first = col;
            let mut run = Run::default();
            while col < end && run.lengths.len() < RUN_COLS {
                let cell = &cells[col];
                let (width, shown) = glyph(col);
                if cursor.is_some_and(|c| (col..col + width).contains(&c)) {
                    caret = Some(run.point(id));
                }
                let value = if shown { content(cell) } else { " " };
                let word = !value.trim().is_empty();
                run.push(value, self.x(col - first), self.x(width), word && !in_word);
                in_word = word;
                col += width;
            }
            if col >= end {
                if cursor == Some(col) {
                    caret = Some(run.point(id));
                }
                if self.newline {
                    run.push("\n", self.x(col - first), 0.0, false);
                }
            }
            let mut rect = self.rect;
            rect.min.x += self.x(first);
            rect.max.x = rect.min.x + self.x((col - first).max(1));
            text.push_str(&run.text);
            // Attach each run directly to the terminal. An intermediate egui
            // container would hide the text interface from the platform adapter.
            Ui::new(
                ui.ctx().clone(),
                id,
                UiBuilder::new()
                    .layer_id(ui.layer_id())
                    .max_rect(rect)
                    .accessibility_parent(terminal_widget_id()),
            )
            .set_min_size(rect.size());
            ui.ctx().accesskit_node_builder(id, |node| {
                run.write(node, rect);
                if index > 0 {
                    node.set_previous_on_line(self.id.with(index - 1).accesskit_id());
                }
                if col < end {
                    node.set_next_on_line(self.id.with(index + 1).accesskit_id());
                }
            });
            if col >= end {
                break;
            }
            index += 1;
        }
        (text, caret)
    }

    fn x(&self, cols: usize) -> f32 {
        f32::from(u16::try_from(cols).unwrap_or(u16::MAX)) * self.cell.x
    }
}

#[derive(Default)]
struct Run {
    text: String,
    lengths: Vec<u8>,
    positions: Vec<f32>,
    widths: Vec<f32>,
    words: Vec<u8>,
}

impl Run {
    fn point(&self, id: Id) -> TextPosition {
        TextPosition {
            node: id.accesskit_id(),
            character_index: self.lengths.len(),
        }
    }

    fn push(&mut self, text: &str, x: f32, width: f32, starts_word: bool) {
        if starts_word {
            self.words
                .push(u8::try_from(self.lengths.len()).unwrap_or(u8::MAX));
        }
        self.text.push_str(text);
        self.lengths
            .push(u8::try_from(text.len()).unwrap_or(u8::MAX));
        self.positions.push(x);
        self.widths.push(width);
    }

    fn write(self, node: &mut accesskit::Node, rect: Rect) {
        node.set_role(Role::TextRun);
        node.set_bounds(bounds(rect));
        node.set_text_direction(TextDirection::LeftToRight);
        node.set_value(self.text);
        node.set_character_lengths(self.lengths);
        node.set_character_positions(self.positions);
        node.set_character_widths(self.widths);
        node.set_word_starts(self.words);
    }
}
