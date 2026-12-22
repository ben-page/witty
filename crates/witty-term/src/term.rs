//! [`TermState`]: one emulated terminal.

use std::time::Instant;

use witty_core::{ShellMark, StatusReport, TerminalNotification};
use witty_protocol::{CursorView, Modes, Pos};
use witty_vt::{CellKind, Size};

use crate::batch::EventBatch;
use crate::encode::RawRows;
use crate::events::Events;
use crate::modes::{modes_of, shape_of};
use crate::notify::Osc99;
use crate::policy::engine_config;
use crate::ports::EmulatorSettings;
use crate::wire::from_wire;

/// Something the terminal wants the server to act on, produced by [`TermState::feed`] into an
/// [`EventBatch`]. Query replies are not events: they are the batch's reply bytes.
///
/// Engine events not listed here, including the icon name, are deliberately ignored.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TermEvent {
    /// OSC 9;4 progress or removal.
    Progress(Option<witty_core::Progress>),
    /// The program set the window title (already sanitised).
    Title(String),
    /// The program reset the window title.
    ResetTitle,
    /// OSC 7 working-directory report: the URL's host (empty for none) and its decoded path.
    /// Whether the host is this machine is the consumer's call ([`is_local_host`](crate::is_local_host)).
    Cwd {
        /// The URL's host, as sent.
        host: String,
        /// The absolute path, percent-decoded.
        path: String,
    },
    /// Bell.
    Bell,
    /// OSC 133/633 shell mark (prompt, command start/end, command line).
    Shell(ShellMark),
    /// OSC 7501 program status report (validated).
    ProgramStatus(StatusReport),
    /// Validated OSC 52 request, subject to foreground user consent.
    /// Empty text requests a clear. Never a clipboard read.
    ClipboardWrite(String),
    /// A complete OSC 9, 99 or 777 notification; one event per notification.
    Notification(TerminalNotification),
}

/// How much of the viewport changed since the last [`TermState::take_damage`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DamageKind {
    /// Nothing changed.
    None,
    /// Only the returned rows changed.
    Partial,
    /// Everything changed; all rows are returned.
    Full,
}

/// An optional handoff prefix. Older receivers ignore this OSC 633 property. A suffix could interrupt
/// the unfinished escape sequence at the end of a snapshot.
const PENDING_ELSEWHERE: &[u8] = b"\x1b]633;P;WittyPendingElsewhere=1\x1b\\";

/// One emulated terminal: screen, scrollback, modes and the policies for the engine's events.
pub struct TermState {
    pub(crate) term: witty_vt::Terminal,
    /// OSC 99 notification chunks still being assembled.
    osc99: Osc99,
    /// The reader's verdict for bytes still in the PTY when it parked.
    pending_elsewhere: bool,
}

impl TermState {
    /// A palette for a new view or a change since the last successful push.
    /// Compare the borrowed indexed overrides before allocating a wire snapshot.
    #[must_use]
    pub fn screen_colors(
        &self,
        sent: Option<&witty_protocol::ScreenColors>,
    ) -> Option<Box<witty_protocol::ScreenColors>> {
        let (base, overrides) = self.term.colors();
        let reverse = self.term.modes().dec(witty_vt::DecMode::ReverseVideo);
        let [foreground, background, cursor] = overrides.dynamic;
        let foreground = foreground.or_else(|| base.map(|b| b.foreground));
        let background = background.or_else(|| base.map(|b| b.background));
        let cursor = cursor.or_else(|| base.map(|b| b.cursor));
        let selection = base.map(|b| b.selection);
        let ansi = base.map(|b| b.palette);
        let indexed = overrides.indexed.iter().map(|(&i, &c)| (i, c));
        if sent.is_some_and(|prev| {
            prev.reverse == reverse
                && prev.foreground == foreground
                && prev.background == background
                && prev.cursor == cursor
                && prev.selection == selection
                && prev.ansi == ansi
                && prev.indexed.iter().copied().eq(indexed.clone())
        }) {
            return None;
        }
        Some(Box::new(witty_protocol::ScreenColors {
            foreground,
            background,
            cursor,
            selection,
            ansi,
            reverse,
            indexed: witty_protocol::WireVec::cut(indexed.collect()),
        }))
    }

    /// Applies the resolved host palette. Write any returned theme report to the PTY once.
    pub fn set_colors(&mut self, colors: crate::TerminalColors) -> Option<Vec<u8>> {
        self.term.set_colors(colors)
    }

    /// A blank terminal of `cols` x `rows` (each at least 1) keeping `scrollback` history lines.
    ///
    /// The kitty keyboard protocol is off, as in [`with_kitty_keyboard`](Self::with_kitty_keyboard)
    /// with `false`. Production terminals use [`with_settings`](Self::with_settings).
    #[must_use]
    pub fn new(cols: u16, rows: u16, scrollback: usize) -> Self {
        Self::with_kitty_keyboard(cols, rows, scrollback, false)
    }

    /// Like [`new`](Self::new), with the kitty keyboard protocol on or off. Off, the engine neither
    /// tracks the flags a program sets (`CSI > flags u`) nor answers `CSI ? u`, so programs detect
    /// no support and keys stay legacy.
    #[must_use]
    pub fn with_kitty_keyboard(
        cols: u16,
        rows: u16,
        scrollback: usize,
        kitty_keyboard: bool,
    ) -> Self {
        Self::with_settings(
            cols,
            rows,
            EmulatorSettings {
                scrollback,
                kitty_keyboard,
                ..EmulatorSettings::default()
            },
        )
    }

    /// A blank terminal with the settings chosen for this launch.
    #[must_use]
    pub fn with_settings(cols: u16, rows: u16, settings: EmulatorSettings) -> Self {
        let mut term = witty_vt::Terminal::new(engine_config(cols, rows, settings));
        if let Some(colors) = settings.colors {
            let _ = term.set_colors(colors);
        }
        Self {
            term,
            osc99: Osc99::default(),
            pending_elsewhere: false,
        }
    }

    /// A terminal whose state is `bytes`, another terminal's [`state_as_vt`](Self::state_as_vt), parsed at `now`
    /// into a fresh one built by [`with_settings`](Self::with_settings). The size,
    /// scrollback and kitty keyboard setting are the ones the bytes were written for, which they do not carry.
    ///
    /// The events the parse makes (the title, the working directory, replayed shell marks) are dropped: whoever
    /// takes a terminal over knows them from elsewhere. A synchronized update the bytes begin holds the frame from
    /// `now`, as a fresh one would.
    ///
    /// A program with mode 2048 on is owed a size report, since the old host may have resized the terminal and let
    /// go of it before it sent one.
    #[must_use]
    pub fn from_vt(
        cols: u16,
        rows: u16,
        settings: EmulatorSettings,
        bytes: &[u8],
        now: Instant,
    ) -> Self {
        let mut state = Self::with_settings(cols, rows, settings);
        // Only a snapshot can carry the verdict. Never interpret this property in live output.
        state.pending_elsewhere = bytes.starts_with(PENDING_ELSEWHERE);
        // Older snapshots assume legacy widths at the start of replay, even when the
        // receiving server now defaults to clustering. The snapshot restores the live mode.
        let mut discarded = EventBatch::new();
        if settings.grapheme_clustering {
            state.feed(b"\x1b[?2027l", now, &mut discarded);
        }
        state.feed(bytes, now, &mut discarded);
        state.request_size_report();
        state
    }

    /// Saves the reader's verdict about unread output for the next handoff snapshot.
    pub fn set_pending_elsewhere(&mut self, pending: bool) {
        self.pending_elsewhere = pending;
    }

    /// Hands the verdict from a restored snapshot to the reader. Older snapshots have none.
    pub fn take_pending_elsewhere(&mut self) -> bool {
        std::mem::take(&mut self.pending_elsewhere)
    }

    /// Sets whether text fed from now on comes from another machine or a container.
    /// The host decides and the engine remembers which rows received that text.
    pub fn set_elsewhere(&mut self, on: bool) {
        self.term.set_elsewhere(on);
    }

    /// Parses `bytes` from the PTY, read at `now`, and writes the resulting [`TermEvent`]s and
    /// query replies into `out`, within its bounds: the events in the byte order of what caused
    /// them, the replies in the order of their queries. Several reads of one batch go into the
    /// same `out`, so the bounds hold across them. A synchronized update whose deadline is at
    /// or before `now` ends first.
    pub fn feed(&mut self, bytes: &[u8], now: Instant, out: &mut EventBatch) {
        let mut sink = Events::new(out, &mut self.osc99);
        self.term.feed(bytes, now, &mut sink);
    }

    /// The bytes that recreate this terminal's state (screens, history, modes, cursor, titles,
    /// working directory and an unfinished sequence) when fed to a fresh `TermState` built with
    /// the same size, scrollback and kitty keyboard setting, which the bytes do not carry. See
    /// `docs/engineering/witty-vt/state-writer.md` for what is not carried.
    ///
    /// When the reader parked with remote output pending, a leading OSC 633 property tells
    /// [`Self::from_vt`] to protect the next batch. It does not mark the rows being replayed.
    ///
    /// OSC 99 notification chunks still being assembled are not carried: a notification in
    /// progress is transient, and the receiver starts with none.
    ///
    /// Parsing the bytes makes the receiver's engine emit events, and no reply but the size report
    /// that enabling mode 2048 gives. The shell marks
    /// (a command end with its exit status, a prompt as `OSC 133;P`) replay history. The title,
    /// the icon name and the working directory describe the restored state, and `TermState` has
    /// no getters for them, so a receiver reads them from these events.
    #[must_use]
    pub fn state_as_vt(&self) -> Vec<u8> {
        let mut bytes = self.term.state_as_vt();
        if self.pending_elsewhere {
            bytes.splice(..0, PENDING_ELSEWHERE.iter().copied());
        }
        bytes
    }

    /// When a synchronized update (mode 2026) started by the program is given up, if one is
    /// pending: 1 s after its latest begin, and at most 2 s after the first begin since a frame
    /// was last presentable. While it is pending, [`feed`](Self::feed) still applies output to
    /// the screen, but [`take_damage`](Self::take_damage) reports nothing, so clients keep the
    /// previous frame. A deadline at or before the caller's time is no longer pending: the next
    /// `feed` or `take_damage` ends it.
    ///
    /// The PTY reader waits for readability only until this deadline, then calls
    /// [`flush_sync`](Self::flush_sync) and signals damage, so a program that begins an update
    /// and goes quiet mid-frame is still shown.
    #[must_use]
    pub fn sync_deadline(&self) -> Option<Instant> {
        self.term.sync_deadline()
    }

    /// How many times a synchronized update was released before its end; a reader that saw
    /// another value has a frame to show.
    #[must_use]
    pub fn sync_releases(&self) -> u64 {
        self.term.sync_releases()
    }

    /// Ends a pending synchronized update; the next [`take_damage`](Self::take_damage) reports
    /// the damage the update held (full only if that damage was). Call it when
    /// [`sync_deadline`](Self::sync_deadline) has passed. Does nothing if none is pending.
    pub fn flush_sync(&mut self) {
        self.term.flush_sync();
    }

    /// Resizes the terminal (each dimension clamped to at least 1). A pending synchronized update
    /// stays pending, with its deadline.
    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.term.resize(Size::new(cols, rows));
    }

    /// Records the last resizing window's measured physical size per cell. Zero clears the measurement.
    pub fn set_cell_pixels(&mut self, width: u16, height: u16) {
        self.term.set_cell_pixels(width, height);
    }

    /// The in-band size report (mode 2048) the program is owed, if any. The terminal's reader takes it, once the PTY
    /// has the new size, and queues it behind the replies it queued before.
    #[must_use]
    pub fn take_size_report(&mut self) -> Option<Vec<u8>> {
        self.term.take_size_report()
    }

    /// Owes the program a size report if mode 2048 is on: the last one may not have reached it.
    pub fn request_size_report(&mut self) {
        self.term.request_size_report();
    }

    /// Visible image placements and their shared sources. Empty when the viewport has no images.
    #[must_use]
    pub fn visible_images(&self) -> Option<Box<witty_protocol::ImageSnapshot>> {
        crate::images::to_wire(self.term.visible_images())
    }

    /// Drawable text area in physical pixels when cell metrics are available.
    #[must_use]
    pub fn text_pixels(&self) -> Option<(u32, u32)> {
        self.term.text_pixels()
    }

    /// The viewport size as `(cols, rows)`.
    #[must_use]
    pub fn size(&self) -> (u16, u16) {
        let size = self.term.size();
        (size.cols(), size.rows())
    }

    /// Scrolls the viewport; positive moves back into history. The engine clamps it to the
    /// history held.
    pub fn scroll(&mut self, delta: i32) {
        self.term.scroll_viewport(i64::from(delta));
    }

    /// Scrolls the viewport so `at`'s row is visible: unchanged if it already is; otherwise `at`'s row goes to
    /// the viewport's middle row, clamped to the scrollback. `false` when `at` is gone or on the other screen.
    pub fn scroll_to(&mut self, at: Pos) -> bool {
        let Some(point) = self.term.locate(from_wire(at)) else {
            return false;
        };
        let offset = i64::try_from(self.term.viewport_offset()).unwrap_or(i64::MAX);
        let rows = i64::from(self.term.size().rows());
        let shown = point.row.saturating_add(offset);
        if !(0..rows).contains(&shown) {
            let want = (rows / 2).saturating_sub(point.row).max(0);
            self.term.scroll_viewport(want.saturating_sub(offset));
        }
        true
    }

    /// Aligns `at` with the top row, clamped to the live screen. Returns
    /// `false` without scrolling if the position is stale or on the other screen.
    pub fn scroll_to_top(&mut self, at: Pos) -> bool {
        let Some(point) = self.term.locate(from_wire(at)) else {
            return false;
        };
        let current = i64::try_from(self.term.viewport_offset()).unwrap_or(i64::MAX);
        self.term
            .scroll_viewport(point.row.saturating_neg().max(0).saturating_sub(current));
        true
    }

    /// Scrolls the viewport to `offset` rows back from the live screen, clamped to the history held; 0 is the
    /// live screen, exactly as [`Self::scroll_to_bottom`] leaves it.
    pub fn scroll_to_offset(&mut self, offset: u32) {
        if offset == 0 {
            self.term.scroll_viewport_to_bottom();
            return;
        }
        let current = i64::try_from(self.term.viewport_offset()).unwrap_or(i64::MAX);
        self.term
            .scroll_viewport(i64::from(offset).saturating_sub(current));
    }

    /// Returns the viewport to the live screen.
    pub fn scroll_to_bottom(&mut self) {
        self.term.scroll_viewport_to_bottom();
    }

    /// Fills `rows` (cleared first) with the viewport rows that changed and resets damage.
    /// All rows are returned for [`DamageKind::Full`].
    ///
    /// While a synchronized update is pending it reports [`DamageKind::None`] and keeps the
    /// damage, viewport scrolls and resizes included, for the report after the update ends. An
    /// update whose deadline is at or before `now` ends here; one that ended that way owes one
    /// report, made even if a new update has begun since. A change to no cell (cursor shape or
    /// visibility, a mode) is a [`DamageKind::Partial`] with no rows.
    pub fn take_damage(&mut self, now: Instant, rows: &mut Vec<u16>) -> DamageKind {
        let report = self.term.take_damage(now, rows);
        if report.full {
            DamageKind::Full
        } else if report.cursor_or_modes || !rows.is_empty() {
            DamageKind::Partial
        } else {
            DamageKind::None
        }
    }

    /// Copies viewport `rows` into `out`, replacing its previous contents and reusing its pooled
    /// buffers; rows past the screen are skipped.
    pub fn snapshot_rows(&self, rows: &[u16], out: &mut RawRows) {
        out.clear();
        let styles = self.term.styles();
        for &r in rows {
            if let Some(row) = self.term.viewport_row(r) {
                out.next_row().fill(r, row, styles);
            }
        }
    }

    /// Cursor position (viewport-relative) and look. Hidden when the program hides it or the
    /// viewport is scrolled so that it is off screen; a scrolled viewport that still shows it
    /// keeps it visible. On the second cell of a wide char, it names the first.
    #[must_use]
    pub fn cursor(&self) -> CursorView {
        let cursor = self.term.cursor();
        let on_spacer = self
            .term
            .grid()
            .rows()
            .get(usize::from(cursor.row))
            .and_then(|row| row.cells().get(usize::from(cursor.col)))
            .is_some_and(|cell| cell.kind() == CellKind::Spacer);
        let col = if on_spacer {
            cursor.col.saturating_sub(1)
        } else {
            cursor.col
        };
        let row = u32::from(cursor.row).saturating_add(self.viewport_offset());
        let row = u16::try_from(row)
            .ok()
            .filter(|&r| r < self.term.size().rows());
        CursorView {
            row: row.unwrap_or(0),
            col,
            visible: row.is_some() && cursor.visible,
            shape: shape_of(cursor.shape),
        }
    }

    /// Terminal modes the client needs for input encoding.
    #[must_use]
    pub fn modes(&self) -> Modes {
        modes_of(&self.term)
    }

    /// Lines the viewport is scrolled back from the bottom (0 = live).
    #[must_use]
    pub fn viewport_offset(&self) -> u32 {
        u32::try_from(self.term.viewport_offset()).unwrap_or(u32::MAX)
    }

    /// Scrollback lines currently stored.
    #[must_use]
    pub fn history(&self) -> u32 {
        u32::try_from(self.term.grid().history().len()).unwrap_or(u32::MAX)
    }
}
