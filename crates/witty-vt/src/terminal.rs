//! `Terminal`: the embedder's facade over the parser, the state and the queries.

use std::sync::Arc;
use std::time::Instant;

use crate::config::{Config, Size};
use crate::dispatch::{Dispatcher, Hooked};
use crate::event::Sink;
use crate::grid::{DamageReport, Grid, Point, Position, Row, ScreenKind, Styles};
use crate::input::{InputModes, KeyEvent, MouseEvent};
use crate::ops::{self, Ctx};
use crate::parser::Parser;
use crate::query::{
    self, Direction, LineText, LinkAt, MarkQuery, MarkStep, MarkWalk, QueryError, RangeStep,
    Search, SearchFrom, SearchStep, SpanKind, SpanStep, TextProgress, TextRange, TextShape,
    WordWalk,
};
use crate::state::{CursorShape, DecMode, KittyFlags, Modes, State};
use crate::state_vt;

/// Where the cursor is and how it is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct CursorState {
    /// The row, 0 at the top of the screen.
    pub row: u16,
    /// The column, 0 at the left.
    pub col: u16,
    /// The last column was written and the next character wraps first.
    pub pending_wrap: bool,
    /// Whether the cursor is shown (DECTCEM).
    pub visible: bool,
    /// The shape a program asked for.
    pub shape: CursorShape,
    /// Whether the program asked for a blinking cursor.
    pub blink: bool,
}

/// What the host last saw of the parts of the state that are not rows, to tell what changed.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    cursor: CursorState,
    modes: Modes,
    kitty: KittyFlags,
    /// Commands marked as failed: a mark can land on a history row, which has no damage.
    failed_commands: u64,
}

impl Seen {
    fn of(state: &State) -> Self {
        Self {
            cursor: cursor_state(state),
            modes: state.modes,
            kitty: state.kitty_flags(),
            failed_commands: state.command.marked,
        }
    }
}

/// A terminal: feed it the program's output bytes and read the screen back.
///
/// It owns the parser and all state, never blocks, and does no I/O; replies and events go to the [`Sink`] given to
/// [`Terminal::feed`].
#[derive(Debug)]
pub struct Terminal {
    parser: Parser,
    hooked: Hooked,
    state: State,
    seen: Seen,
}

impl Terminal {
    /// Host base colors, if installed, and terminal-local program overrides.
    #[must_use]
    pub fn colors(&self) -> (Option<crate::TerminalColors>, &crate::ColorOverrides) {
        (self.state.colors.base, &self.state.colors.overrides)
    }

    /// Installs the host palette, preserving program overrides. Returns a subscribed
    /// theme notification for a change of light/dark preference.
    pub fn set_colors(&mut self, colors: crate::TerminalColors) -> Option<Vec<u8>> {
        let old = self.state.colors.base.replace(colors);
        if old == Some(colors) {
            return None;
        }
        self.state.screens.active_mut().grid.mark_all();
        (old.is_some_and(|previous| previous.light != colors.light)
            && self.state.modes.dec(crate::DecMode::ThemeReports)
            && self.state.config.replies.contains(crate::ReplyKind::Status))
        .then(|| self.state.colors.report().to_vec())
    }

    /// A blank terminal configured by `config`.
    #[must_use]
    pub fn new(config: Config) -> Self {
        let state = State::new(config);
        Self {
            parser: Parser::new(),
            hooked: Hooked::None,
            seen: Seen::of(&state),
            state,
        }
    }

    /// Sets whether text fed from now on comes from another machine or a container.
    /// The host decides and the engine remembers which rows received that text.
    pub fn set_elsewhere(&mut self, on: bool) {
        self.state.elsewhere = on;
    }

    /// Consumes `bytes` of program output. Replies and events go to `sink` in the order of the bytes that caused
    /// them; `now` is the time of this call. A synchronized update whose deadline is at or before `now` ends first.
    pub fn feed<S: Sink>(&mut self, bytes: &[u8], now: Instant, sink: &mut S) {
        self.state.sync.settle(now);
        let mut dispatcher = Dispatcher {
            ctx: Ctx {
                state: &mut self.state,
                sink,
                now,
            },
            hooked: &mut self.hooked,
        };
        self.parser.advance(bytes, &mut dispatcher);
        let grid = &self.state.screens.active().grid;
        self.state.viewport.reanchor(grid);
    }

    /// The bytes that recreate this terminal's state: plain VT, which a fresh [`Terminal`] parses like any program
    /// output.
    ///
    /// The bytes do not encode the configuration. Feed them to a terminal built from the [`Config`] this one has now
    /// (after a [`resize`](Self::resize), with the new size), and to nothing else first.
    #[must_use]
    pub fn state_as_vt(&self) -> Vec<u8> {
        let mut out = Vec::new();
        state_vt::write(&self.state, &self.parser, self.hooked.pending(), &mut out);
        out
    }

    /// Gives the terminal a new size. The primary screen reflows its text; the alternate screen truncates.
    pub fn resize(&mut self, size: Size) {
        ops::resize::resize(&mut self.state, size);
        let grid = &self.state.screens.active().grid;
        self.state.viewport.reanchor(grid);
    }

    /// The size of the screen.
    #[must_use]
    pub fn size(&self) -> Size {
        self.grid().size()
    }

    /// Records the physical size of a cell. A zero dimension means the host has no measurements.
    pub fn set_cell_pixels(&mut self, width: u16, height: u16) {
        let cell = (width != 0 && height != 0).then_some((width, height));
        if self.state.cell_pixels != cell {
            self.state.cell_pixels = cell;
            self.state.size_report_due = true;
        }
    }

    /// The in-band size report (mode 2048) the program is owed, once: the current size, when the cells or their
    /// pixels changed since the last report. Send it after the PTY has the new size, behind the replies of what was
    /// fed before.
    #[must_use]
    pub fn take_size_report(&mut self) -> Option<Vec<u8>> {
        let due = std::mem::take(&mut self.state.size_report_due);
        (due && self.state.modes.dec(DecMode::SizeReports)
            && self
                .state
                .config
                .replies
                .contains(crate::ReplyKind::TextAreaSize))
        .then(|| ops::reply::size_report(&self.state))
    }

    /// Owes the program a size report if mode 2048 is on, even for the size it knows: for a host that cannot tell
    /// whether the last report arrived.
    pub fn request_size_report(&mut self) {
        self.state.size_report_due = true;
    }

    /// Physical dimensions of the text area, absent until a window provides cell metrics.
    #[must_use]
    pub fn text_pixels(&self) -> Option<(u32, u32)> {
        self.state.text_pixels()
    }

    /// Current visible images, with shared source buffers in creation order.
    #[must_use]
    pub fn visible_images(&self) -> crate::ImageSnapshot {
        self.state
            .graphics
            .visible(&self.state, self.viewport_offset())
    }

    /// The active screen's grid.
    #[must_use]
    pub fn grid(&self) -> &Grid {
        &self.state.screens.active().grid
    }

    /// Which screen is active.
    #[must_use]
    pub fn screen_kind(&self) -> ScreenKind {
        self.state.screens.kind()
    }

    /// The styles the grid's cells refer to.
    #[must_use]
    pub fn styles(&self) -> &Styles {
        &self.state.styles
    }

    /// The mode flags.
    #[must_use]
    pub fn modes(&self) -> &Modes {
        &self.state.modes
    }

    /// The kitty keyboard flags of the active screen; empty when the feature is off.
    #[must_use]
    pub fn kitty_flags(&self) -> KittyFlags {
        self.state.kitty_flags()
    }

    /// The cursor of the active screen.
    #[must_use]
    pub fn cursor(&self) -> CursorState {
        cursor_state(&self.state)
    }

    /// Replaces `rows` with the screen rows that changed since the last call, ascending, and says whether that is
    /// every row and whether the cursor or a mode changed. `now` is the time of this call.
    ///
    /// Nothing is reported while a synchronized update holds the display. A hold whose deadline is at or before
    /// `now` ends here, and a hold that ended that way owes one report, made even if a new update has begun since.
    #[must_use]
    pub fn take_damage(&mut self, now: Instant, rows: &mut Vec<u16>) -> DamageReport {
        rows.clear();
        self.state.sync.settle(now);
        if self.state.sync.holds() {
            return DamageReport::default();
        }
        self.state.sync.presented();
        let seen = Seen::of(&self.state);
        let cursor_or_modes = seen != self.seen;
        self.seen = seen;
        let grid = &mut self.state.screens.active_mut().grid;
        let full = self.state.viewport.take_damage(grid, rows);
        DamageReport {
            full,
            cursor_or_modes,
        }
    }

    /// When the current synchronized update ends by itself, if one is held: its latest begin's deadline, never
    /// later than the cap on the total hold. A deadline at or before the caller's time is no longer a hold; the
    /// next [`feed`](Self::feed) or [`take_damage`](Self::take_damage) ends it.
    #[must_use]
    pub fn sync_deadline(&self) -> Option<Instant> {
        self.state.sync.deadline()
    }

    /// How many times a synchronized update was released before its end; a reader that saw another value has a
    /// frame to show.
    #[must_use]
    pub fn sync_releases(&self) -> u64 {
        self.state.sync.releases()
    }

    /// Ends a synchronized update now; mode `?2026` stays set, as it does when the deadline ends one.
    pub fn flush_sync(&mut self) {
        self.state.sync.flush();
    }

    /// Scrolls the viewport by `delta` rows; positive goes into history.
    pub fn scroll_viewport(&mut self, delta: i64) {
        let grid = &self.state.screens.active().grid;
        self.state.viewport.scroll(grid, delta);
    }

    /// Returns the viewport to the live screen.
    pub fn scroll_viewport_to_bottom(&mut self) {
        self.state.viewport.scroll_to_bottom();
    }

    /// How many rows into history the viewport is.
    #[must_use]
    pub fn viewport_offset(&self) -> usize {
        self.state.viewport.offset(self.grid())
    }

    /// The row shown at screen row `row` of the viewport.
    #[must_use]
    pub fn viewport_row(&self, row: u16) -> Option<&Row> {
        self.state.viewport.row(self.grid(), row)
    }

    /// The position naming `point`, which stays valid while the text scrolls.
    #[must_use]
    pub fn position_at(&self, point: Point) -> Option<Position> {
        self.state.screens.position_at(point)
    }

    /// Where `position` is now; `None` when its text is gone.
    #[must_use]
    pub fn locate(&self, position: Position) -> Option<Point> {
        self.state.screens.locate(position)
    }

    /// A copy of the state the input encoders read. It encodes as this terminal does now, whatever the terminal is
    /// fed later.
    #[must_use]
    pub fn input_modes(&self) -> InputModes {
        InputModes::new(self.state.modes, self.kitty_flags(), self.screen_kind())
    }

    /// Appends the bytes `event` sends to the program.
    pub fn encode_key(&self, event: &KeyEvent, out: &mut Vec<u8>) {
        self.input_modes().encode_key(event, out);
    }

    /// Appends the bytes pasting `text` sends, bracketed when the program asked.
    pub fn encode_paste(&self, text: &str, out: &mut Vec<u8>) {
        self.input_modes().encode_paste(text, out);
    }

    /// Appends the bytes Paste Raw sends: every byte of `text` kept, controls included, bracketed when the program
    /// asked, with any paste marker removed.
    pub fn encode_paste_raw(&self, text: &str, out: &mut Vec<u8>) {
        self.input_modes().encode_paste_raw(text, out);
    }

    /// Appends the bytes a focus change sends, when the program asked to hear of it.
    pub fn encode_focus(&self, focused: bool, out: &mut Vec<u8>) {
        self.input_modes().encode_focus(focused, out);
    }

    /// Appends the bytes a mouse event sends, when the program asked to hear of it.
    pub fn encode_mouse(&self, event: &MouseEvent, out: &mut Vec<u8>) {
        self.input_modes().encode_mouse(event, out);
    }

    /// Appends the bytes committing `text` with no key sends (an IME commit).
    pub fn encode_text(&self, text: &str, out: &mut Vec<u8>) {
        self.input_modes().encode_text(text, out);
    }

    /// Appends the text from `from` to `to` to `out`, visiting at most `budget` rows.
    ///
    /// # Errors
    ///
    /// [`QueryError`] when a position is stale or on the other screen.
    pub fn text(
        &self,
        from: Position,
        to: Position,
        shape: TextShape,
        budget: usize,
        out: &mut String,
    ) -> Result<TextProgress, QueryError> {
        query::text(&self.state.screens, from, to, shape, budget, out)
    }

    /// Looks for `search` from `from` in `direction`, one whole logical line after another until `budget` rows were
    /// visited, not counting a line it starts inside. A line is never split, so a long one takes the visit past
    /// `budget`.
    ///
    /// # Errors
    ///
    /// [`QueryError::Stale`] when an [`At`](SearchFrom::At) position's text is gone, and
    /// [`QueryError::OtherScreen`] when `from` is on the screen that is not active.
    pub fn search(
        &self,
        search: &Search,
        from: SearchFrom,
        direction: Direction,
        budget: usize,
    ) -> Result<SearchStep, QueryError> {
        query::search(&self.state.screens, search, from, direction, budget)
    }

    /// Appends to `out` every match of `search` that starts from `from` to `to`, both included, in text order,
    /// and stops once `out` holds `cap` matches or `budget` rows were visited. Each logical line is tiled once and
    /// whole: a line with many matches costs one pass, not one per match, and a long one takes the visit past
    /// `budget`.
    ///
    /// # Errors
    ///
    /// [`QueryError`] when a position is stale or on the other screen.
    pub fn search_range(
        &self,
        search: &Search,
        from: Position,
        to: Position,
        cap: usize,
        budget: usize,
        out: &mut Vec<TextRange>,
    ) -> Result<RangeStep, QueryError> {
        query::search_range(&self.state.screens, search, from, to, cap, budget, out)
    }

    /// The word or line around `at`; `word_chars` are the punctuation characters that belong to words.
    ///
    /// A word is read within the `budget` rows centred on the row of `at`'s character (0 behaves as 1), and
    /// [`SpanStep::More`] says whether it goes on past them. A line is read whole.
    ///
    /// # Errors
    ///
    /// [`QueryError`] when `at` is stale or on the other screen.
    pub fn span(
        &self,
        at: Position,
        kind: SpanKind,
        word_chars: &str,
        budget: usize,
    ) -> Result<SpanStep, QueryError> {
        query::span(&self.state.screens, at, kind, word_chars, budget)
    }

    /// Continues a word with the same `word_chars`, reading up to `budget` more rows
    /// (zero counts as one). Each step also rechecks the glyph at each unfinished end
    /// and looks one row beyond each side. The last row it can reach holds the clicked
    /// offset plus the number of cells held at the first step.
    ///
    /// # Errors
    ///
    /// [`QueryError`] when the word's end is stale or on the other screen.
    pub fn walk_word(
        &self,
        walk: &WordWalk,
        word_chars: &str,
        budget: usize,
    ) -> Result<SpanStep, QueryError> {
        query::walk_word(&self.state.screens, walk, word_chars, budget)
    }

    /// Look up a shell prompt or an unambiguous output range in chunks of
    /// `budget` rows (zero counts as one). Output sharing a prompt row or with
    /// multiple output marks on separate rows cannot be isolated safely.
    ///
    /// # Errors
    ///
    /// [`QueryError`] if `at` is stale or on the other screen.
    pub fn mark_span(
        &self,
        at: Position,
        query: MarkQuery,
        budget: usize,
    ) -> Result<MarkStep, QueryError> {
        query::mark_span(&self.state.screens, at, query, budget)
    }

    /// Resume a shell query for up to `budget` more rows (zero counts as one).
    ///
    /// # Errors
    ///
    /// [`QueryError`] if a required position is stale or on the other screen.
    pub fn walk_marks(&self, walk: &MarkWalk, budget: usize) -> Result<MarkStep, QueryError> {
        query::walk_marks(&self.state.screens, *walk, budget)
    }

    /// The nearest prompt from `from` in `direction`.
    ///
    /// Use [`Self::mark_span`] to release the terminal lock between chunks.
    ///
    /// # Errors
    ///
    /// [`QueryError`] when `from` is stale or on the other screen.
    pub fn prompt(
        &self,
        from: Position,
        direction: Direction,
    ) -> Result<Option<Position>, QueryError> {
        query::prompt(&self.state.screens, from, direction)
    }

    /// The OSC 8 link at `at`, if any: its URI, optional identifier and the ranges it covers.
    ///
    /// The ranges are the contiguous run of cells carrying the link through soft wraps and, when the program gave
    /// the link an `id`, every other run of the same id and URI in the viewport.
    ///
    /// # Errors
    ///
    /// [`QueryError`] when `at` is stale or on the other screen.
    pub fn link_at(&self, at: Position) -> Result<Option<LinkAt<'_>>, QueryError> {
        query::link_at(&self.state, at)
    }

    /// Whether the row holding `at` has text from another machine or a container.
    ///
    /// # Errors
    ///
    /// [`QueryError`] when `at` is stale or on the other screen.
    pub fn elsewhere_at(&self, at: Position) -> Result<bool, QueryError> {
        self.elsewhere_in(TextRange { start: at, end: at })
    }

    /// Whether any row in the inclusive range has text from elsewhere. Visits
    /// each physical row at most once. Callers should bound the range.
    ///
    /// # Errors
    ///
    /// [`QueryError`] when either endpoint is stale or on the other screen.
    pub fn elsewhere_in(&self, range: TextRange) -> Result<bool, QueryError> {
        query::elsewhere_in(&self.state.screens, range)
    }

    /// Visits the physical rows of link ranges in text order, with their range index,
    /// whether remote or clipped, and nearest marked folder. Returns the folder at `at`.
    /// Like [`Self::cwd_at`] but needs only one look back across all runs.
    ///
    /// # Errors
    ///
    /// [`QueryError`] for stale or unordered positions, ranges that miss `at`,
    /// or a span larger than the screen plus the run's two extensions.
    pub fn link_rows(
        &self,
        at: Position,
        ranges: impl Iterator<Item = TextRange>,
        visit: impl FnMut(usize, bool, Option<&Arc<[u8]>>),
    ) -> Result<Option<Arc<[u8]>>, QueryError> {
        query::link_rows(&self.state, at, ranges, visit)
    }

    /// The working folder, as the raw OSC 7 payload (for example `file://host/path`), that was current at the
    /// nearest shell mark at or above `at`; `None` when no mark is held within 10 000 rows up or that mark knew no
    /// folder (an older mark's folder is never used in its place).
    ///
    /// # Errors
    ///
    /// [`QueryError`] when `at` is stale or on the other screen.
    pub fn cwd_at(&self, at: Position) -> Result<Option<Arc<[u8]>>, QueryError> {
        query::cwd_at(&self.state.screens, at)
    }

    /// Replaces `out` with the text of the logical line holding `at`, cut to the window of at most `max_rows` rows
    /// and `max_bytes` bytes centred on `at`, and returns the byte offset of `at` in `out.text`.
    ///
    /// `out`'s buffers are reused, so a reused `out` allocates nothing once it has grown.
    ///
    /// # Errors
    ///
    /// [`QueryError`] when `at` is stale or on the other screen.
    pub fn line_text(
        &self,
        at: Position,
        max_rows: usize,
        max_bytes: usize,
        out: &mut LineText,
    ) -> Result<usize, QueryError> {
        query::line_text(&self.state.screens, at, max_rows, max_bytes, out)
    }

    /// The output of the command that holds `at`.
    ///
    /// Use [`Self::mark_span`] for bounded steps and to omit ambiguous output.
    ///
    /// # Errors
    ///
    /// [`QueryError`] when `at` is stale or on the other screen.
    pub fn command_output(&self, at: Position) -> Result<Option<TextRange>, QueryError> {
        query::command_output(&self.state.screens, at)
    }
}

#[cfg(test)]
impl Terminal {
    /// The parser, the DCS in progress and the state, for a state round trip's projection.
    pub(crate) fn observe_parts(&self) -> (&Parser, Hooked, &State) {
        // `seen` is what the host last saw: host state a new server starts fresh, not carried
        // (`docs/engineering/witty-vt/state-writer.md`).
        let Self {
            parser,
            hooked,
            state,
            seen: _,
        } = self;
        (parser, hooked.clone(), state)
    }
}

fn cursor_state(state: &State) -> CursorState {
    let cursor = state.screens.active().cursor;
    CursorState {
        row: cursor.row(),
        col: cursor.col(),
        pending_wrap: cursor.pending_wrap(),
        visible: state.modes.dec(DecMode::ShowCursor),
        shape: state.cursor_style.shape,
        blink: state.cursor_style.blink,
    }
}

#[cfg(test)]
mod random;

#[cfg(test)]
mod tests;
