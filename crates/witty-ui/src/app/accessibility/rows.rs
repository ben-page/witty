//! One screen row as a reader gets it: its text cut into AccessKit text runs, and the nodes made of them.

use egui::accesskit::{self, NodeId, Role, TextDirection, TextPosition};
use egui::{Id, Rect, Ui, UiBuilder, Vec2};
use witty_protocol::{DecodedCell, Pos, flags};

use super::bounds;
use crate::app::panes::terminal_widget_id;

/// Word starts are u8 indices. Leave room for a hard newline.
const RUN_COLS: usize = 254;

/// A row's text. It says nothing of where the row is on screen, so a row that only moved stays the same row.
pub(super) struct Row {
    pub pos: Pos,
    /// The row above, when this one goes on with its line: a soft wrap.
    pub follows: Option<Pos>,
    /// Without the newline that ends the line.
    pub text: String,
    /// In order, never empty: a blank row is a run without text.
    runs: Vec<Run>,
}

/// The caret's place in a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Caret {
    pub row: Pos,
    run: usize,
    character: usize,
    /// Bytes of the row's text before it.
    pub bytes: usize,
}

/// A row's cells and what the rows around it say of them.
pub(super) struct Source<'a> {
    pub pos: Pos,
    pub follows: Option<Pos>,
    pub cells: &'a [DecodedCell],
    /// The row below goes on with this one's line, and starts with this cell.
    pub wraps_to: Option<&'a DecodedCell>,
    /// The program's cursor, when it is in this row.
    pub cursor: Option<usize>,
    pub rect: Rect,
    pub cell_width: f32,
}

/// What comes before and after a row in the document.
pub(super) struct Around<'a> {
    pub before: Option<&'a Row>,
    pub after: Option<&'a Row>,
}

impl Row {
    /// Reads `row`, blanking the glyphs that are not `visible`. `in_word` says whether the line's text so far
    /// ends inside a word, and is left saying so for the row below.
    pub(super) fn read(
        row: &Source<'_>,
        in_word: &mut bool,
        visible: impl Fn(Rect) -> bool,
    ) -> (Self, Option<Caret>) {
        let cells = row.cells;
        let x = |cols: usize| f32::from(u16::try_from(cols).unwrap_or(u16::MAX)) * row.cell_width;
        // Treat both halves of a wide glyph as one. The same mask applies
        // to text runs, their lengths, the cursor and polite announcements.
        let glyph = |col: usize| {
            let cell = &cells[col];
            let wide = cells.get(col + 1).is_some_and(|c| c.wide_spacer);
            let width = 1 + usize::from(wide);
            let mut rect = row.rect;
            rect.min.x += x(col);
            rect.max.x = row.rect.min.x + x(col + width);
            let shown = (wide || cell.style.flags & flags::WIDE == 0) && visible(rect);
            (width, shown)
        };
        let cursor = row.cursor.filter(|&col| {
            let left = col.saturating_sub(usize::from(cells[col].wide_spacer));
            glyph(left).1
        });
        let end = if let Some(next) = row.wraps_to {
            // The line goes on, so its blanks are text, except the one left
            // where a wide glyph had no room.
            let spare = next.style.flags & flags::WIDE != 0
                && cells
                    .last()
                    .is_some_and(|c| !c.wide_spacer && content(c) == " ");
            cells.len() - usize::from(spare)
        } else {
            cells
                .iter()
                .enumerate()
                .rposition(|(i, cell)| !cell.wide_spacer && content(cell) != " " && glyph(i).1)
                .map_or(0, |i| i + 1)
        }
        .max(cursor.unwrap_or(0));
        let mut out = Self {
            pos: row.pos,
            follows: row.follows,
            text: String::new(),
            runs: Vec::new(),
        };
        let mut caret = None;
        let mut col = 0;
        loop {
            let mut run = Run {
                first: col,
                ..Run::default()
            };
            let here = |run: &Run, before: usize| Caret {
                row: row.pos,
                run: before,
                character: run.lengths.len(),
                bytes: out.text.len() + run.text.len(),
            };
            while col < end && run.lengths.len() < RUN_COLS {
                let (width, shown) = glyph(col);
                if cursor.is_some_and(|c| (col..col + width).contains(&c)) {
                    caret = Some(here(&run, out.runs.len()));
                }
                let value = if shown { content(&cells[col]) } else { " " };
                let word = !value.trim().is_empty();
                run.push(value, x(col - run.first), x(width), word && !*in_word);
                *in_word = word;
                col += width;
            }
            if col >= end && cursor == Some(col) {
                caret = Some(here(&run, out.runs.len()));
            }
            run.cols = col - run.first;
            out.text.push_str(&run.text);
            out.runs.push(run);
            if col >= end {
                break;
            }
        }
        (out, caret)
    }

    /// Whether `self` is the next row of `above`'s line.
    pub(super) fn goes_on_from(&self, above: &Self) -> bool {
        self.follows == Some(above.pos) && above.pos < self.pos
    }

    /// Whether a reader gets the same from both, wherever they are.
    pub(super) fn reads_as(&self, other: &Self) -> bool {
        self.text == other.text && self.follows.is_some() == other.follows.is_some()
    }

    /// Named by the line and the offset the row starts at, which it keeps wherever it scrolls.
    fn run_id(&self, run: usize) -> Id {
        terminal_widget_id().with((self.pos, run))
    }

    fn last_run(&self) -> NodeId {
        self.run_id(self.runs.len().saturating_sub(1))
            .accesskit_id()
    }

    /// Adds the row's runs to this frame's tree, at `rect`.
    pub(super) fn add(&self, ui: &Ui, rect: Rect, cell: Vec2, around: &Around<'_>) {
        let before = around.before.filter(|b| self.goes_on_from(b));
        let after = around.after.filter(|a| a.goes_on_from(self));
        let last = self.runs.len().saturating_sub(1);
        for (i, run) in self.runs.iter().enumerate() {
            let x = |cols: usize| f32::from(u16::try_from(cols).unwrap_or(u16::MAX)) * cell.x;
            let mut at = rect;
            at.min.x += x(run.first);
            at.max.x = at.min.x + x(run.cols.max(1));
            let id = self.run_id(i);
            // Attach each run directly to the terminal. An intermediate egui
            // container would hide the text interface from the platform adapter.
            Ui::new(
                ui.ctx().clone(),
                id,
                UiBuilder::new()
                    .layer_id(ui.layer_id())
                    .max_rect(at)
                    .accessibility_parent(terminal_widget_id()),
            )
            .set_min_size(at.size());
            ui.ctx().accesskit_node_builder(id, |node| {
                let mut run = run.clone();
                if i == last && around.after.is_some() && after.is_none() {
                    run.push("\n", x(run.cols), 0.0, false);
                }
                run.write(node, at);
                // The adapters follow these without checking that the node is there.
                let back = if i > 0 {
                    Some(self.run_id(i - 1).accesskit_id())
                } else {
                    before.map(Self::last_run)
                };
                if let Some(back) = back {
                    node.set_previous_on_line(back);
                }
                let on = if i < last {
                    Some(self.run_id(i + 1).accesskit_id())
                } else {
                    after.map(|a| a.run_id(0).accesskit_id())
                };
                if let Some(on) = on {
                    node.set_next_on_line(on);
                }
            });
        }
    }

    /// Where AccessKit has `caret`, which is in this row.
    pub(super) fn position(&self, caret: Caret) -> TextPosition {
        TextPosition {
            node: self.run_id(caret.run).accesskit_id(),
            character_index: caret.character,
        }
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

#[derive(Clone, Default)]
struct Run {
    /// The first column, and how many.
    first: usize,
    cols: usize,
    text: String,
    lengths: Vec<u8>,
    positions: Vec<f32>,
    widths: Vec<f32>,
    words: Vec<u8>,
}

impl Run {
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
