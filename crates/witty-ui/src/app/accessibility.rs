//! AccessKit text for the terminal with the keyboard. The renderer draws
//! glyphs directly, so egui can't infer the text or the insertion point.
//!
//! `rows` reads the screen's rows and makes nodes of them, `document` decides what a reader is given of them
//! and when, and `announcements` coalesces changed output for readers that don't follow the text.
//! `reading_tests` plays a reader over many frames.
//!
//! A frame builds nodes only while a reader is connected (`has_accesskit_node`). The adapter gets a full tree each
//! frame, and one that starts in between may get any of them as its first, so every frame adds the nodes of what
//! the reader has. The screen is read only when `document` is due for it.

mod announcements;
mod document;
#[cfg(test)]
mod reading_tests;
mod rows;
#[cfg(test)]
mod tests;

use std::rc::Rc;
use std::time::Duration;

use egui::accesskit::{self, Role, TextSelection};
use egui::{Pos2, Rect, Ui, Vec2, vec2};
use witty_protocol::{Pos, ScreenView, TerminalId};

use super::{ClientApp, panes::terminal_widget_id, window_has_focus};
use crate::term_view::{TermView, continues};
use announcements::{Announcer, announce};
use document::{Change, Document, Due, Place, Screen};
use rows::{Around, Row, Source};

// Bound both the number of runs and the cells described, including for grids
// sized by another window.
const MAX_ROWS: u16 = 1024;
const MAX_CELLS: usize = 128 * 1024;

/// What the window tells a screen reader of the terminal with the keyboard.
pub(super) struct Reading {
    /// The reader says text that is inserted at a terminal's caret by itself.
    reads_terminals: bool,
    /// The frame of the last paste, until a key is pressed after it: Orca says nothing of what a paste brings.
    pasted: Option<u64>,
    document: Document,
    announcer: Announcer,
    /// The frame `document` last moved in. egui may run a frame's passes again, and only the last one's tree is
    /// sent.
    frame: Option<u64>,
    /// What that frame announces.
    message: Option<String>,
}

impl Default for Reading {
    fn default() -> Self {
        Self {
            reads_terminals: witty_platform::READERS_FOLLOW_TERMINALS,
            pasted: None,
            document: Document::default(),
            announcer: Announcer::default(),
            frame: None,
            message: None,
        }
    }
}

/// The part of a terminal's view that a reader can get.
struct Readable {
    place: Place,
    /// Rows of the view, from the first wholly uncovered one.
    first: u16,
    end: u16,
    cols: u16,
    /// The shown part, and where the view's first cell is.
    shown: Rect,
    origin: Pos2,
    cell: Vec2,
}

impl Readable {
    fn row_rect(&self, row: u16) -> Rect {
        let at = self.origin + vec2(0.0, f32::from(row) * self.cell.y);
        Rect::from_min_size(at, vec2(f32::from(self.cols) * self.cell.x, self.cell.y))
    }
}

impl ClientApp {
    pub(super) fn reset_announcements(&mut self) {
        self.reading = Reading {
            reads_terminals: self.reading.reads_terminals,
            ..Reading::default()
        };
    }

    /// Text is pasted into a terminal.
    pub(super) fn note_paste(&mut self) {
        self.reading.pasted = Some(self.ctx.cumulative_frame_nr());
    }

    /// Whether the reader follows terminals by itself, in place of what the platform says.
    #[cfg(test)]
    fn reader_reads_terminals(&mut self, reads: bool) {
        self.reading.reads_terminals = reads;
    }

    /// Names the window for a reader. Windows reads the title from the window itself; AT-SPI has only the tree.
    pub(super) fn name_window(&self, ctx: &egui::Context) {
        ctx.accesskit_node_builder(egui::accesskit_root_id(), |node| {
            node.set_label(self.title.shown());
        });
    }

    pub(super) fn accessible_terminal(&mut self, ui: &Ui) {
        let Some(at) = self.readable(ui) else {
            self.reset_announcements();
            return;
        };
        let ctx = ui.ctx();
        let frame = ctx.cumulative_frame_nr();
        if self.reading.frame != Some(frame) {
            self.reading.frame = Some(frame);
            self.reading.message = None;
            if self.reading.pasted.is_some_and(|at| at < frame) && presses_key(ctx) {
                self.reading.pasted = None;
            }
            let now = ctx.input(|i| i.time);
            match self.reading.document.due(at.place, now) {
                Due::Read => {
                    if let Some(screen) = self.screen_at(&at) {
                        self.take_screen(ctx, at.place, screen, now);
                    }
                }
                Due::Stepped => ctx.request_repaint(),
                Due::Wait(left) => ctx.request_repaint_after(Duration::from_secs_f64(left)),
            }
        }
        if let Some(message) = &self.reading.message {
            announce(ctx, message);
        }
        self.reading.document.shown().add(ui, &at);
    }

    fn take_screen(&mut self, ctx: &egui::Context, place: Place, screen: Screen, now: f64) {
        let reading = &mut self.reading;
        let rows = screen.rows.clone();
        let told = match reading.document.take(place, screen, now) {
            Change::Moved => {
                // A history view is readable, but isn't new output.
                reading.announcer = Announcer::default();
                false
            }
            Change::None => false,
            Change::Output { at_caret } => {
                at_caret && reading.reads_terminals && reading.pasted.is_none()
            }
        };
        if !place.history {
            reading.message = reading.announcer.update(ctx, &rows, told);
        }
        if reading.document.has_next() {
            ctx.request_repaint();
        }
    }

    /// The terminal with the keyboard, while a reader is connected and its text may be read.
    fn readable(&self, ui: &Ui) -> Option<Readable> {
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
        Some(Readable {
            place: Place {
                term,
                alternate: row_start(view, first).screen == ScreenView::Alternate,
                size: (cols, end - first),
                history: view.viewport_offset != 0,
            },
            first,
            end,
            cols,
            shown,
            origin,
            cell,
        })
    }

    /// Reads the rows of `at`, down to the last with text or the caret.
    fn screen_at(&self, at: &Readable) -> Option<Screen> {
        let term: TerminalId = at.place.term;
        let view = self.mirror.term(term)?;
        let covers = self.pane_covers(term);
        let cursor = view.grid.cursor;
        let mut screen = Screen {
            first: at.first,
            rows: Vec::with_capacity(usize::from(at.end - at.first)),
            caret: None,
        };
        let mut in_word = false;
        let mut used = 1;
        for row in at.first..at.end {
            let rect = at.row_rect(row);
            let goes_on = row > at.first && continues(&view.row_starts, row);
            in_word &= goes_on;
            let overlaps = covers.clone().any(|r| r.intersect(rect).is_positive());
            let below = row + 1;
            let source = Source {
                pos: row_start(view, row),
                follows: goes_on.then(|| row_start(view, row - 1)),
                cells: &view.grid.row(row)[..usize::from(at.cols)],
                wraps_to: (below < at.end && continues(&view.row_starts, below))
                    .then(|| view.grid.row(below).first())
                    .flatten(),
                cursor: (cursor.visible && cursor.row == row && cursor.col < at.cols)
                    .then_some(usize::from(cursor.col)),
                rect,
                cell_width: at.cell.x,
            };
            let (text, caret) = Row::read(&source, &mut in_word, |r| {
                at.shown.contains_rect(r)
                    && (!overlaps || !covers.clone().any(|cover| cover.intersect(r).is_positive()))
            });
            if caret.is_some() || !text.text.is_empty() {
                used = screen.rows.len() + 1;
            }
            screen.caret = screen.caret.or(caret);
            screen.rows.push(Rc::new(text));
        }
        // A terminal has no lines below its last: blank ones would be read, and would stand between new output
        // and the caret.
        screen.rows.truncate(used);
        Some(screen)
    }
}

impl Screen {
    /// Adds the terminal's node and its text to this frame's tree.
    fn add(&self, ui: &Ui, at: &Readable) {
        for (i, row) in self.rows.iter().enumerate() {
            let place = self
                .first
                .saturating_add(u16::try_from(i).unwrap_or(u16::MAX));
            let around = Around {
                before: i.checked_sub(1).map(|i| &*self.rows[i]),
                after: self.rows.get(i + 1).map(|row| &**row),
            };
            row.add(ui, at.row_rect(place), at.cell, &around);
        }
        let caret = self.caret.and_then(|caret| {
            let row = self.rows.iter().find(|row| row.pos == caret.row)?;
            Some(row.position(caret))
        });
        ui.ctx()
            .accesskit_node_builder(terminal_widget_id(), |node| {
                node.set_role(Role::Terminal);
                node.set_label("Terminal");
                node.set_bounds(bounds(at.shown));
                if let Some(focus) = caret {
                    node.set_text_selection(TextSelection {
                        anchor: focus,
                        focus,
                    });
                }
            });
    }
}

fn presses_key(ctx: &egui::Context) -> bool {
    let press = |e: &egui::Event| matches!(e, egui::Event::Key { pressed: true, .. });
    ctx.input(|i| i.events.iter().any(press))
}

/// Where `row`'s first cell is in the text. By the row alone until the server has said.
fn row_start(view: &TermView, row: u16) -> Pos {
    view.row_starts
        .get(usize::from(row))
        .copied()
        .unwrap_or_else(|| Pos::new(ScreenView::Primary, u64::from(row), 0))
}

fn bounds(rect: Rect) -> accesskit::Rect {
    accesskit::Rect {
        x0: rect.min.x.into(),
        x1: rect.max.x.into(),
        y0: rect.min.y.into(),
        y1: rect.max.y.into(),
    }
}
