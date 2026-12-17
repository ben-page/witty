//! What one terminal's renderer remembers between frames, and from it which rows a frame
//! rebuilds: CPU only, so it is tested without a GPU device.

use super::limit::GridLimit;
use crate::color::Palette;
use crate::grid::{
    CURSOR_SLOTS, CellColours, GridView, LinkLook, PaneFocus, SLOTS_PER_CELL, SelRange,
    colours_under_cursor,
};
use witty_protocol::{CursorView, flags};

/// What the cursor instances are drawn from: the cursor, whether its cell is wide, the colours
/// that cell is drawn in, and whether the pane has the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CursorCell {
    /// Where the cursor is, and how it is drawn.
    pub(crate) cursor: CursorView,
    /// The cell under the cursor is a wide character's first half.
    pub(crate) wide: bool,
    /// The colours drawn under the cursor, selection and search tints included.
    pub(crate) under: CellColours,
    /// Whether the pane has the keyboard: an unfocused pane's cursor is a hollow box.
    pub(crate) focus: PaneFocus,
}

/// What a [`GridRenderer`](super::GridRenderer) remembers between frames. Every buffer here is
/// reused frame to frame.
pub(crate) struct FrameMemory {
    dims: (u16, u16),
    /// The paint rect's size the clear instance was last planned for.
    viewport_px: [f32; 2],
    /// The epoch the last frame settled at; `None` forces a full rebuild.
    seen_epoch: Option<u64>,
    /// A drawable frame was planned since the last [`take_behind`](Self::take_behind).
    planned: bool,
    /// A frame was planned, drawable or not, since the last
    /// [`take_prepared`](Self::take_prepared).
    prepared: bool,
    last_selection: Option<SelRange>,
    last_search_current: Option<SelRange>,
    last_search_matches: Vec<SelRange>,
    /// The link last built, tracked like `last_selection`.
    last_link: Option<(Vec<SelRange>, LinkLook)>,
    /// The cursor as last written; `None` rewrites it.
    last_cursor: Option<CursorCell>,
    /// Instance slots the GPU buffer holds.
    capacity: u64,
    /// Most instance slots one buffer may hold, and so the rows it draws.
    limit: GridLimit,
    /// The last grid planned needed more than the limit, and that was logged.
    over_limit: bool,
    /// The rows of the frame being planned (reused).
    rows: Vec<u16>,
}

/// One frame's work, as [`FrameMemory::plan`] decides it.
#[derive(Debug)]
pub(crate) struct FramePlan<'a> {
    /// Every row rebuilds (a new epoch, grid size or buffer, or a frame never settled); `rows`
    /// says so to the renderer, so only the tests read it.
    #[cfg(test)]
    pub(crate) full: bool,
    /// The clear instance is rewritten: on a full rebuild, and when the paint rect's size
    /// changed. Row instances are placed in pixels from the rect's corner, so a new size alone
    /// rebuilds no row; the uniforms follow it on their own.
    pub(crate) clear: bool,
    /// The rows to rebuild: sorted, unique, under `rows_drawn`; every one of them on a full
    /// rebuild.
    pub(crate) rows: &'a [u16],
    /// The cursor instance is rewritten, from this; `None` keeps the one written.
    pub(crate) cursor: Option<CursorCell>,
    /// Instance slots the frame draws: the clear, every drawn cell's slots, the cursor's
    /// [`CURSOR_SLOTS`].
    pub(crate) slots: u64,
    /// The rows drawn: the grid's rows, or fewer when they need more slots than one buffer
    /// may hold. The buffer's layout is that of a grid this many rows tall.
    pub(crate) rows_drawn: u16,
    /// A new buffer's capacity, in slots: `slots` plus an eighth, at most the limit, when
    /// `slots` outgrew the old buffer or needs under half of it.
    pub(crate) new_buffer: Option<u64>,
}

impl FrameMemory {
    /// The memory of a renderer that has drawn nothing, with a one-slot buffer, on a device
    /// whose buffers hold at most `max_slots` instance slots.
    #[cfg(test)]
    pub(crate) fn new(max_slots: u64) -> Self {
        Self::with_limit(GridLimit::from_slots(max_slots))
    }

    /// The memory of a renderer that has drawn nothing, with a one-slot buffer, on a device
    /// with `limit`.
    pub(super) fn with_limit(limit: GridLimit) -> Self {
        Self {
            dims: (0, 0),
            viewport_px: [0.0; 2],
            seen_epoch: None,
            planned: false,
            prepared: false,
            last_selection: None,
            last_search_current: None,
            last_search_matches: Vec::new(),
            last_link: None,
            last_cursor: None,
            capacity: 1,
            limit,
            over_limit: false,
            rows: Vec::new(),
        }
    }

    /// Plans the frame that draws `grid` at `epoch` into a `viewport_px` paint rect, drains
    /// `grid.dirty_rows`, and remembers what the plan draws. `None`: the grid is empty, its
    /// cells do not match its size, or not one row fits under the slot limit, so nothing is
    /// drawn and the next drawable frame rebuilds in full. `palette` resolves the colours under
    /// the cursor. Call [`settle`](Self::settle) once the rows are built: until then the memory
    /// counts the frame unbuilt, so a plan dropped without a settle makes the next frame
    /// rebuild in full.
    pub(crate) fn plan(
        &mut self,
        grid: &mut GridView,
        epoch: u64,
        viewport_px: [f32; 2],
        palette: &Palette,
    ) -> Option<FramePlan<'_>> {
        self.prepared = true;
        let (cols, rows) = (grid.cols(), grid.rows());
        let drawn = if cols == 0 || rows == 0 {
            0
        } else {
            self.rows_that_fit(cols, rows)
        };
        if drawn == 0 || !grid.is_consistent() {
            if drawn != 0 {
                tracing::debug!(
                    cells = grid.cells().len(),
                    cols,
                    rows,
                    "grid cells do not match cols * rows; drawing nothing"
                );
            }
            self.seen_epoch = None;
            self.planned = false;
            grid.mark_clean();
            return None;
        }
        let slots =
            1 + u64::from(cols) * u64::from(drawn) * SLOTS_PER_CELL as u64 + CURSOR_SLOTS as u64;
        let resized = self.viewport_px.map(f32::to_bits) != viewport_px.map(f32::to_bits);
        let mut full = self.seen_epoch != Some(epoch) || self.dims != (cols, rows);
        // The slots plus an eighth (at most the limit, which `slots` is under): a grid that
        // grows a little keeps its buffer, and one that needs under half of it gives it back.
        let new_buffer = (slots > self.capacity || slots * 2 < self.capacity)
            .then(|| (slots + slots / 8).min(self.limit.max_slots()));
        if let Some(capacity) = new_buffer {
            self.capacity = capacity;
            full = true;
        }
        self.rows.clear();
        self.viewport_px = viewport_px;
        if full {
            self.dims = (cols, rows);
            self.last_cursor = None;
            grid.mark_clean();
            self.rows.extend(0..drawn);
        } else {
            self.rows.extend(grid.drain_dirty().filter(|&r| r < drawn));
        }
        self.mark_selection(grid.selection, drawn);
        self.mark_search(grid, drawn);
        self.mark_link(grid, drawn);
        self.rows.sort_unstable();
        self.rows.dedup();
        let cursor = self.cursor_changed(grid, palette);
        self.seen_epoch = None;
        self.planned = true;
        Some(FramePlan {
            #[cfg(test)]
            full,
            clear: full || resized,
            rows: &self.rows,
            cursor,
            slots,
            rows_drawn: drawn,
            new_buffer,
        })
    }

    /// How many of a `cols` by `rows` grid's rows (both over 0) fit in one buffer of at most
    /// the limit: all of them, or as many as fit, logged at `error` once for as long as the
    /// grid stays over the limit. 0 when not one row fits.
    fn rows_that_fit(&mut self, cols: u16, rows: u16) -> u16 {
        let drawn = self.limit.rows(cols, rows);
        if drawn == rows {
            self.over_limit = false;
            return rows;
        }
        if !std::mem::replace(&mut self.over_limit, true) {
            tracing::error!(
                cols,
                rows,
                drawn,
                max_slots = self.limit.max_slots(),
                "the grid needs more instance slots than one GPU buffer may hold; drawing the rows that fit"
            );
        }
        drawn
    }

    /// The bytes of the instance buffer this memory plans for.
    pub(crate) fn held_bytes(&self) -> u64 {
        self.capacity * super::INSTANCE_SIZE
    }

    /// The planned frame's rows were built at `epoch`; `None` when the atlas kept evicting, so
    /// the next frame rebuilds in full.
    pub(crate) fn settle(&mut self, epoch: Option<u64>) {
        self.seen_epoch = epoch;
    }

    /// Whether a drawable frame was planned since the last call and its rows were not all
    /// built at `epoch` (never settled, or settled before an atlas eviction or a settings change
    /// moved the epoch on): the instances it paints point at rects that may be dead. Clears the
    /// planned mark. A grid that draws nothing is never behind.
    pub(crate) fn take_behind(&mut self, epoch: u64) -> bool {
        std::mem::take(&mut self.planned) && self.seen_epoch != Some(epoch)
    }

    /// Whether a frame was planned since the last call, drawable or not; clears the mark.
    pub(crate) fn take_prepared(&mut self) -> bool {
        std::mem::take(&mut self.prepared)
    }

    /// Marks the rows of the old and the new selection when it changed.
    fn mark_selection(&mut self, selection: Option<SelRange>, rows: u16) {
        if selection != self.last_selection {
            for s in [self.last_selection, selection].into_iter().flatten() {
                self.rows.extend(rows_of(s, rows));
            }
            self.last_selection = selection;
        }
    }

    /// Marks the rows of the old and the new search highlights when they changed.
    fn mark_search(&mut self, grid: &GridView, rows: u16) {
        if grid.search_current != self.last_search_current
            || grid.search_matches != self.last_search_matches
        {
            let old = self
                .last_search_current
                .iter()
                .chain(&self.last_search_matches);
            let new = grid.search_current.iter().chain(&grid.search_matches);
            for s in old.chain(new) {
                self.rows.extend(rows_of(*s, rows));
            }
            self.last_search_current = grid.search_current;
            self.last_search_matches.clone_from(&grid.search_matches);
        }
    }

    /// Marks the rows of the old and the new link under the pointer when it or its look changed.
    fn mark_link(&mut self, grid: &GridView, rows: u16) {
        mark_link_rows(
            &mut self.last_link,
            grid.link.as_ref(),
            rows,
            &mut self.rows,
        );
    }

    /// The cursor to write when it moved, changed, its cell's width or colours did, or the pane
    /// gained or lost the keyboard; remembered as written.
    fn cursor_changed(&mut self, grid: &GridView, palette: &Palette) -> Option<CursorCell> {
        let c = grid.cursor;
        let wide = c.col < grid.cols()
            && c.row < grid.rows()
            && grid
                .row(c.row)
                .get(usize::from(c.col))
                .is_some_and(|cell| cell.style.flags & flags::WIDE != 0);
        let under = colours_under_cursor(grid, palette);
        let now = CursorCell {
            cursor: c,
            wide,
            under,
            focus: grid.focus,
        };
        if self.last_cursor == Some(now) {
            return None;
        }
        self.last_cursor = Some(now);
        Some(now)
    }
}

/// When the link `grid_link` differs from `last` (the one last built), pushes the rows of both (within
/// a grid `rows` tall) into `dirty` and remembers `grid_link` in `last`, as the plan does for the
/// selection. Allocates only when the link changed.
fn mark_link_rows(
    last: &mut Option<(Vec<SelRange>, LinkLook)>,
    grid_link: Option<&(Vec<SelRange>, LinkLook)>,
    rows: u16,
    dirty: &mut Vec<u16>,
) {
    if last.as_ref() == grid_link || rows == 0 {
        return;
    }
    let old = last.iter().flat_map(|(r, _)| r);
    let new = grid_link.into_iter().flat_map(|(r, _)| r);
    for s in old.chain(new) {
        dirty.extend(rows_of(*s, rows));
    }
    match (last.as_mut(), grid_link) {
        (Some(last), Some(link)) => last.clone_from(link),
        (_, link) => *last = link.cloned(),
    }
}

/// The rows `s` covers in a grid of `rows` rows (`rows` > 0), clamped to the grid.
fn rows_of(s: SelRange, rows: u16) -> std::ops::RangeInclusive<u16> {
    s.start.0..=s.end.0.min(rows - 1)
}

#[cfg(test)]
mod tests;
