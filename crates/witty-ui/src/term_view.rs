//! The client's copy of one terminal's screen, updated in place from
//! [`TermUpdate`]s, plus the pure helpers that map selections and pane sizes
//! onto it (tested). An input method's preedit is drawn into the grid as an
//! overlay (`overlay`). The position helpers are the child `positions`; whether an update keeps
//! given cells' text, the child `cells`; whether one of a new size keeps a range's, `resized`;
//! where a pane draws a terminal of another size, `drawn`.

mod cells;
mod drawn;
mod overlay;
mod positions;
mod resized;

use std::collections::HashMap;

use witty_protocol::{
    CursorView, DecodedCell, Modes, Pos, PosRange, Style, TermUpdate, TerminalId, decode_row,
};
use witty_render::GridView;

use crate::cell::Cell;
use crate::ime::PreeditCell;
use crate::selection::Selection;
use overlay::Overlay;

pub(crate) use drawn::drawn_rect;
use positions::{LiveLines, lines_changed};
pub use positions::{cell_of, cell_pos, pos_at, range_cells, sel_range};

/// One terminal as the client knows it.
#[derive(Debug, Default)]
pub struct TermView {
    /// The cells the renderer draws.
    pub grid: GridView,
    /// The visible graphics layer, allocated on the first nonempty snapshot.
    pub(crate) images: Option<Box<witty_render::ImageLayer>>,
    /// The program's cursor, as the latest update showed it. The grid's
    /// cursor is this one except while select mode draws its own there or a
    /// preedit is drawn (then it is the input method's caret).
    pub program_cursor: CursorView,
    /// The terminal's input modes.
    pub modes: Modes,
    /// Lines scrolled back from the bottom (0 = live).
    pub viewport_offset: u32,
    /// Lines of scrollback available.
    pub history: u32,
    /// The position of every viewport row's first cell, from the last update
    /// that carried them (empty until one does: positions are then unknown).
    pub row_starts: Vec<Pos>,
    /// The viewport rows that belong to a failed command, in ascending order, from the last update that carried
    /// them.
    pub failed_rows: Vec<u16>,
    /// The oldest position the terminal's screen still holds.
    pub oldest: Pos,
    /// Decode buffer, reused so a row update allocates nothing.
    scratch: Vec<DecodedCell>,
    /// Rows a full update carried (reused).
    covered: Vec<bool>,
    /// The input method's preedit, drawn over the cursor row.
    overlay: Overlay,
}

/// Copies `src` into `dst`, reusing `dst`'s text buffer.
fn copy_cell(dst: &mut DecodedCell, src: &DecodedCell) {
    dst.text.clone_from(&src.text);
    dst.style = src.style;
    dst.wide_spacer = src.wide_spacer;
}

/// Makes `cell` a default blank, keeping its text buffer.
fn blank_cell(cell: &mut DecodedCell) {
    cell.text.clear();
    cell.style = Style::default();
    cell.wide_spacer = false;
}

/// Whether viewport row `row` goes on with the line of the row above it: a soft wrap. For the top
/// row, whether its line began above the viewport.
pub(crate) fn continues(row_starts: &[Pos], row: u16) -> bool {
    let row = usize::from(row);
    let Some(start) = row_starts.get(row) else {
        return false;
    };
    let above = row.checked_sub(1).and_then(|r| row_starts.get(r));
    above.map_or(start.offset > 0, |a| {
        a.screen == start.screen && a.line == start.line && a.offset < start.offset
    })
}

impl TermView {
    /// Applies an update: a full update (or new dimensions) replaces the
    /// grid, changed rows are decoded into place and marked dirty. A preedit
    /// overlay is lifted off first and drawn again at the new cursor after;
    /// new dimensions drop it.
    pub fn apply(&mut self, u: &TermUpdate) {
        if let Some(snapshot) = &u.images {
            if snapshot.placements.is_empty() {
                self.images = None;
            } else {
                self.images
                    .get_or_insert_with(Box::default)
                    .replace(snapshot);
            }
        }
        let g = &mut self.grid;
        if (g.cols(), g.rows()) != (u.cols, u.rows) || !g.is_consistent() {
            // New size: fresh blank cells, every row dirty. The saved cells
            // belong to the old grid and the layout to the old width.
            self.overlay.discard();
            g.resize(u.cols, u.rows);
        } else {
            self.overlay.lift(g, self.program_cursor);
        }
        if let Some(colors) = u.colors.as_deref()
            && g.colors.as_ref() != Some(colors)
        {
            g.colors = Some(colors.clone());
        }
        // A same-size full update overwrites in place: the server reports
        // Full damage on every scroll, so this is the streaming-output path
        // and must not reallocate the cells.
        if u.full {
            self.covered.clear();
            self.covered.resize(usize::from(u.rows), false);
        }
        let cols = usize::from(u.cols);
        for row in &u.changed {
            if row.index >= u.rows {
                continue; // validate_server_msg rejects this; never index past the grid
            }
            decode_row(row, u.cols, &mut self.scratch);
            let dst = g.row_mut(row.index);
            if dst.len() == cols {
                for (d, s) in dst.iter_mut().zip(self.scratch.iter()) {
                    copy_cell(d, s);
                }
                if let Some(c) = self.covered.get_mut(usize::from(row.index)) {
                    *c = true;
                }
            }
        }
        if u.full {
            // The protocol sends every row in a full update; blank any that
            // are missing rather than keep stale text.
            for (r, _) in self.covered.iter().enumerate().filter(|(_, c)| !**c) {
                let dst = g.row_mut(u16::try_from(r).unwrap_or(u16::MAX));
                dst.iter_mut().for_each(blank_cell);
            }
            self.covered.clear();
        }
        g.cursor = u.cursor;
        self.program_cursor = u.cursor;
        self.modes = u.modes;
        self.viewport_offset = u.viewport_offset;
        self.history = u.history;
        // `None`: unchanged, the last set stands (the server sends them with
        // every full update, so a view's first update has them).
        if let Some(starts) = &u.row_starts {
            self.row_starts.clone_from(starts);
        }
        if let Some(failed) = &u.failed_rows {
            self.failed_rows.clone_from(failed);
        }
        self.oldest = u.oldest;
        // From the terminal's own cells, before a preedit covers some.
        let starts = &self.row_starts;
        self.grid.set_flag_leads(|r| continues(starts, r));
        self.overlay.draw(&mut self.grid, u.cursor);
    }

    /// Shows `cells` on the cursor row (saving what they cover), or removes
    /// the overlay (`None`). `caret` is the column `crate::ime::layout`
    /// returned with them.
    ///
    /// Lay the cells out at [`program_cursor`](Self::program_cursor)'s column:
    /// `grid.cursor` is the caret while a preedit shows. Only their columns
    /// relative to each other matter: the overlay starts at the real cursor,
    /// shifted left to end by the last column, and the grid's cursor moves to
    /// the caret. The overlay stays through updates (each one draws it again
    /// at the new cursor) until it is removed or the grid's size changes. It
    /// is display only: row starts and positions are untouched, and the
    /// selection and range checks read the cells it covers.
    pub fn set_preedit(&mut self, overlay: Option<(&[PreeditCell], u16)>) {
        self.overlay.lift(&mut self.grid, self.program_cursor);
        match overlay {
            Some((cells, caret)) if !cells.is_empty() => {
                self.overlay.set(cells, caret);
                self.overlay.draw(&mut self.grid, self.program_cursor);
            }
            _ => self.overlay.discard(),
        }
    }

    /// Whether a preedit overlay is set: drawn, or waiting for the cursor to
    /// be on screen. A new size (or an inconsistent grid) drops it.
    #[must_use]
    pub fn has_preedit(&self) -> bool {
        self.overlay.is_set()
    }

    /// Whether a preedit overlay is drawn, so `grid.cursor` is its caret.
    #[must_use]
    pub fn preedit_drawn(&self) -> bool {
        self.overlay.is_drawn()
    }

    /// The position of viewport cell `cell`: its row's start plus the
    /// column. `None` outside the grid.
    #[must_use]
    pub fn pos_at(&self, cell: Cell) -> Option<Pos> {
        pos_at(&self.row_starts, self.grid.cols(), cell)
    }

    /// `span`, a word around `click`, less one trailing `.`, `:` or `,`: the
    /// end of a sentence or a list, not part of the path or URL before it.
    /// Kept when the word is that one character, when `click` is on it, or
    /// when the viewport does not show it.
    #[must_use]
    pub fn trim_word_end(&self, span: PosRange, click: Pos) -> PosRange {
        let end = span.end;
        if end <= span.start || end == click || end.offset == 0 {
            return span;
        }
        let trailing = cell_of(end, &self.row_starts, self.grid.cols())
            .and_then(|c| self.grid.row(c.row).get(usize::from(c.col)))
            .is_some_and(|c| matches!(c.text.as_str(), "." | ":" | ","));
        if trailing {
            PosRange::new(span.start, Pos::new(end.screen, end.line, end.offset - 1))
        } else {
            span
        }
    }

    /// Whether `sel` still names the text it was made on once update `u` is
    /// applied (`self` still holds the state before `u`): an empty selection
    /// (a click) survives anything on its screen; any other follows
    /// [`range_survives`](Self::range_survives), and a block is also lost when
    /// a new width moves its rows' columns (`resized`).
    #[must_use]
    pub fn selection_survives(&mut self, sel: &Selection, u: &TermUpdate) -> bool {
        if sel.is_empty() {
            return u
                .row_starts
                .as_deref()
                .unwrap_or(&self.row_starts)
                .first()
                .is_none_or(|s| s.screen == sel.anchor.screen);
        }
        // Clamped to what was held before `u`; `u.oldest` then decides.
        let range = sel.range_within(self.oldest);
        (!sel.is_block() || self.block_survives(range, u)) && self.range_survives(range, u)
    }

    /// Whether `range` (a selection's span or a search match) still names the
    /// text it was found on once update `u` is applied (`self` still holds
    /// the state before `u`). Positions survive output that scrolls the
    /// screen and a resize that reflows it, so a range is lost only when:
    /// 1. the update is for another screen;
    /// 2. the text at its start has been evicted (`u.oldest`);
    /// 3. a changed live row that was on screen before, at the same start
    ///    position, overlaps it with different text (a program edited the
    ///    row in place). History rows are immutable, so they are never
    ///    compared. Under a preedit overlay the real (saved) cells are
    ///    compared, never the preedit;
    /// 4. one of its lines left the screen without reaching history, or a
    ///    line opened inside it (`lines_changed`);
    /// 5. the size changed and its text did too, compared by position
    ///    (`resized`): a program redrew in the same update, or the alternate
    ///    screen cut the text off or moved its position.
    ///
    /// A method because it reuses the decode buffer.
    #[must_use]
    pub fn range_survives(&mut self, range: PosRange, u: &TermUpdate) -> bool {
        // `None`: the rows start where they did.
        let starts = u.row_starts.as_deref().unwrap_or(&self.row_starts);
        if starts
            .first()
            .is_some_and(|s| s.screen != range.start.screen)
        {
            return false;
        }
        if range.start < u.oldest {
            return false;
        }
        if (u.cols, u.rows) != (self.grid.cols(), self.grid.rows()) || !self.grid.is_consistent() {
            return self.text_survives_resize(range, u);
        }
        let live = LiveLines {
            at_bottom: self.viewport_offset == 0 && u.viewport_offset == 0,
            history_same: (self.history, self.oldest) == (u.history, u.oldest),
        };
        if lines_changed(range, &self.row_starts, starts, live) {
            return false;
        }
        let cols = usize::from(u.cols);
        for r in &u.changed {
            if r.index >= u.rows || u32::from(r.index) < u.viewport_offset {
                continue;
            }
            let Some(&start) = starts.get(usize::from(r.index)) else {
                continue;
            };
            let last = cell_pos(start, u.cols.saturating_sub(1));
            if last < range.start || start > range.end {
                continue;
            }
            let Some(old_row) = self.row_starts.iter().position(|s| *s == start) else {
                continue;
            };
            decode_row(r, u.cols, &mut self.scratch);
            let from = old_row * cols;
            let Some(old) = self.grid.cells().get(from..from + cols) else {
                continue;
            };
            // Under the preedit overlay, the real cells are the saved ones.
            let same =
                self.scratch.len() == old.len()
                    && self.scratch.iter().zip(old).enumerate().all(|(c, (n, o))| {
                        n.text == self.overlay.under(old_row, c).unwrap_or(o).text
                    });
            if !same {
                return false;
            }
        }
        true
    }
}

/// How much to grow (or shrink, if negative) a pane's grid area, in
/// physical pixels, so it holds exactly `target` cells (`cols`, `rows`) of
/// `cell_px`; `None` if it already does. Aims at the middle of the last cell
/// so pixel snapping cannot tip the count either way.
#[must_use]
pub fn grid_fit_delta(
    target: (u16, u16),
    grid_px: (f32, f32),
    cell_px: (f32, f32),
) -> Option<(f32, f32)> {
    let area = witty_core::Rect {
        x: 0.0,
        y: 0.0,
        w: grid_px.0,
        h: grid_px.1,
    };
    if witty_core::grid_dims(area, cell_px.0, cell_px.1) == target {
        return None;
    }
    let want = |n: u16, cell: f32| (f32::from(n) + 0.5) * cell;
    Some((
        want(target.0, cell_px.0) - grid_px.0,
        want(target.1, cell_px.1) - grid_px.1,
    ))
}

/// A terminal's size in cells: (columns, rows).
type Size = (u16, u16);

/// How many of a window's sends still in flight [`Stale`] remembers: enough
/// that a drag-resize outrunning the server rarely forgets its own sizes.
const IN_FLIGHT: usize = 8;

/// What a window asked of one terminal's size.
#[derive(Clone, Copy, Debug)]
struct Asked {
    /// The size last sent.
    sent: Size,
    /// Physical cell size sent with the grid. DPI can change while the grid still fits.
    cell_px: Option<Size>,
    /// Until the terminal is seen at `sent`: the sizes an update may still
    /// show without anything else having resized it. `None` once seen.
    in_flight: Option<Stale>,
    /// Whether something else sized the terminal: on when an update shows a
    /// size no send of this window explains, off once it is seen at `sent`
    /// (so it stays on through the take-back until that lands) or taken to
    /// the pane's own size.
    elsewhere: bool,
}

/// The sizes that are stale while a window's sends are in flight: the
/// terminal's size when the first of them went out (or, if it had none yet,
/// the first one an update showed after) and the sizes sent since the last
/// one seen applied, the newest [`IN_FLIGHT`] of them (a size sent again is
/// the newest). Any other size means
/// something else resized the terminal: the server coalesces a screen's
/// updates and may drop a resize, so ours need never be seen. A size that
/// is both stale and a preview's (the preview types again and re-sends the
/// size from before a take-back the window never saw land) passes for stale:
/// [`ResizeTracker::in_use_again`] drops the sends of a terminal sized
/// elsewhere when its window is next in use, so it is taken back then.
#[derive(Clone, Copy, Debug)]
struct Stale {
    /// The terminal's size when the first send went out.
    before: Option<Size>,
    /// The terminal's size when the last send went out: a takeover is taken
    /// back once for each size it shows.
    answered: Option<Size>,
    /// The sizes sent, the newest last.
    sends: [Option<Size>; IN_FLIGHT],
}

impl Stale {
    /// In flight after sending `sent` while the terminal was at `now`.
    fn new(now: Option<Size>, sent: Size) -> Self {
        let mut sends = [None; IN_FLIGHT];
        sends[IN_FLIGHT - 1] = Some(sent);
        Self {
            before: now,
            answered: now,
            sends,
        }
    }

    /// Whether an update at `size` may predate a send still in flight.
    fn holds(&self, size: Size) -> bool {
        self.before == Some(size) || self.sends.contains(&Some(size))
    }

    /// Another send of `sent` while the terminal was at `now`: it becomes
    /// the newest, and the oldest remembered drops unless `sent` was already
    /// among them (then it only moves to the newest place).
    fn push(&mut self, now: Option<Size>, sent: Size) {
        self.answered = now;
        if let Some(at) = self.sends.iter().position(|s| *s == Some(sent)) {
            self.sends[at..].rotate_left(1);
        } else {
            self.sends.rotate_left(1);
            self.sends[IN_FLIGHT - 1] = Some(sent);
        }
    }
}

/// Remembers, for each terminal while it stays in the workspace, the size
/// last sent and the sends still in flight, and decides when a pane sends
/// its size ([`Self::to_send`]). A returning pane sends its size again, even
/// if its grid dimensions are unchanged.
#[derive(Debug, Default)]
pub struct ResizeTracker(HashMap<TerminalId, Asked>);

impl ResizeTracker {
    /// The size `term`'s pane sends now, if any; records it as sent. `pane`
    /// is the pane's grid size, `now` the terminal's size as the last update
    /// gave it (`None` before one), and `in_use` whether the pane's window is
    /// in use (focused, its Overview closed, and the pane its active tab's or
    /// its shown scratch terminal's).
    ///
    /// - A terminal with no record (newly shown, returning, or forgotten) is
    ///   sent `pane`, whatever `now` is.
    /// - While the terminal is at the size last sent, or at a size an update
    ///   from before a send in flight may show (see `Stale`), `pane` is sent
    ///   when it differs from the size last sent.
    /// - At any other size, something else resized the terminal (a preview
    ///   typed into it). The pane leaves it alone while its window is not in
    ///   use. In use, it sends `pane` if `now` differs, and again only when
    ///   `now` changes before the terminal is seen at the size sent. Taken to
    ///   `pane` itself, the pane adopts it: as if it had sent it and seen it
    ///   applied.
    pub fn to_send(
        &mut self,
        term: TerminalId,
        pane: Size,
        now: Option<Size>,
        in_use: bool,
    ) -> Option<Size> {
        self.measured(term, pane, now, in_use, None)
    }

    /// As `to_send`, with the window's measured physical cell dimensions.
    pub(crate) fn measured(
        &mut self,
        term: TerminalId,
        pane: Size,
        now: Option<Size>,
        in_use: bool,
        cell_px: Option<Size>,
    ) -> Option<Size> {
        let Some(last) = self.0.get_mut(&term) else {
            let in_flight = Some(Stale::new(now, pane));
            self.0.insert(
                term,
                Asked {
                    sent: pane,
                    cell_px,
                    in_flight,
                    elsewhere: false,
                },
            );
            return Some(pane);
        };
        let taken = match (now, &mut last.in_flight) {
            (None, _) => false,
            (Some(n), in_flight) if n == last.sent => {
                *in_flight = None;
                last.elsewhere = false;
                false
            }
            (Some(_), None) => true,
            (Some(n), Some(stale)) => {
                // Sent before any update: the first one shows the size from before.
                stale.before.get_or_insert(n);
                !stale.holds(n)
            }
        };
        if taken && now == Some(pane) {
            // Taken to the pane's own size: the pane has that size now.
            *last = Asked {
                sent: pane,
                cell_px: last.cell_px,
                in_flight: None,
                elsewhere: false,
            };
            return None;
        }
        last.elsewhere |= taken;
        let send = if taken {
            in_use && now != Some(pane) && last.in_flight.is_none_or(|s| s.answered != now)
        } else {
            pane != last.sent || cell_px != last.cell_px
        };
        if !send {
            return None;
        }
        last.sent = pane;
        last.cell_px = cell_px;
        match &mut last.in_flight {
            Some(stale) => stale.push(now, pane),
            None => last.in_flight = Some(Stale::new(now, pane)),
        }
        Some(pane)
    }

    /// Whether something else sized `term` (a preview typed into it) and it
    /// has not been seen at the size its pane last sent since: its pane draws
    /// it at its own size, bottom-left. Off for a pane's own sends in
    /// flight and for a terminal with no record.
    #[must_use]
    pub fn sized_elsewhere(&self, term: TerminalId) -> bool {
        self.0.get(&term).is_some_and(|a| a.elsewhere)
    }

    /// The pane's window started being in use (it gained focus, or its
    /// Overview closed): every terminal sized elsewhere forgets its sends in
    /// flight, so an update at any size but the pane's is a takeover again
    /// and is taken back once. A take-back the window never saw land, while a
    /// preview typed the terminal back to the size from before it, would
    /// otherwise pass for stale for good. Terminals not sized elsewhere keep
    /// theirs, so a normal pane never sends twice.
    pub fn in_use_again(&mut self) {
        for a in self.0.values_mut().filter(|a| a.elsewhere) {
            a.in_flight = None;
        }
    }

    /// The size last sent for `term`, if any.
    #[cfg(test)]
    #[must_use]
    pub fn last(&self, term: TerminalId) -> Option<Size> {
        self.0.get(&term).map(|a| a.sent)
    }

    /// Forgets terminals not in `keep`.
    pub fn retain(&mut self, keep: impl Fn(TerminalId) -> bool) {
        self.0.retain(|t, _| keep(*t));
    }

    /// Forgets the size of a terminal missing from a view the server replaced before sending it.
    pub(crate) fn forget(&mut self, term: TerminalId) {
        self.0.remove(&term);
    }

    /// Forgets everything (after reconnecting).
    pub fn clear(&mut self) {
        self.0.clear();
    }
}

#[cfg(test)]
mod tests;
