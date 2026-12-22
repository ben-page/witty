//! The Overview's preview: the previewed terminal, which follows the
//! selection; the stream the server sends for it when it is not this
//! window's own, with its screen; the copy of the rows that fit
//! ([`PreviewGrid`], which `visible_rows` and `visible_cols` pick; all in the
//! child `grid`);
//! its heading; the keys typed into it (the child `typing`); and when it
//! counts as seen.
//!
//! [`PreviewState::source`] is the one rule for the preview's screen: what
//! the window paints and what it prepares both read it.
//!
//! Logic only. The overlay (`OverviewState`) owns one, points it at the
//! selected row ([`follow`](PreviewState::follow)) and hands it the keys
//! while the preview has them, with the chords it must not type and the
//! overlay's paste pin.
//!
//! The previewed terminal keeps the size its own window gave it until the
//! preview rests on it ([`PreviewState::rested`]) or a key, text or paste is
//! typed into it, the first of which is preceded by a `Resize` to the box's
//! fit ([`PreviewState::size_before_input`]); walking the list never resizes.
//! When the preview stops showing a terminal it resized, it gives the size
//! from before back ([`PreviewState::give_back`]).
//! Until then its grid is usually larger than the
//! preview. [`PreviewGrid`] holds
//! the part that fits, at the window's font size: the columns from the left
//! and the rows `visible_rows` picks. It is copied only when the
//! terminal's screen, the terminal or the fit changed, and only changed
//! rows are marked for the renderer. An input method's preedit drawn into
//! the source is copied with its cells, and the copy's cursor (the caret
//! while a preedit shows) is the source's less the crop's first row and
//! column: the window places the platform's caret from it.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use witty_protocol::{ClientMsg, StatusView, TermUpdate, TerminalId, TerminalView};
use witty_render::GridView;

use super::overlay::Effect;
use crate::input_router::KeyRouter;
use crate::status::seen_to_send;
use crate::term_view::TermView;

mod grid;
mod typing;

pub(super) use grid::PreviewGrid;
#[cfg(test)]
pub use grid::{visible_cols, visible_rows};

/// How long a preview is on screen in a focused window before it counts as
/// seen.
pub(crate) const SEEN_DWELL: Duration = Duration::from_secs(1);

/// How long the preview rests on a terminal at one box size, in a focused
/// window, before it resizes the terminal to the box.
pub(crate) const RESIZE_DWELL: Duration = Duration::from_millis(500);

/// The terminal the server streams as the preview, and its screen once an
/// update for it arrived.
#[derive(Debug)]
struct Stream {
    term: TerminalId,
    screen: Option<TermView>,
}

/// The Overview's preview of one window.
#[derive(Debug)]
pub(crate) struct PreviewState {
    /// The terminal the preview shows (the selected terminal row's).
    term: Option<TerminalId>,
    /// The window has room for the preview. While it has none the terminal,
    /// its stream and its last screen are kept, but nobody looks at it: the
    /// server is told of no preview, and sends no stream.
    drawn: bool,
    /// The stream the server sends as the preview: the previewed terminal
    /// unless it is this window's own (whose screen the window has).
    stream: Option<Stream>,
    /// An update of the previewed terminal arrived since the preview last
    /// began to show it: its screen, streamed or the window's own copy, is the
    /// terminal's now, not one from before the server sent its updates.
    current: bool,
    /// This window's own terminals: those of its workspace, as the window's
    /// layout has them (`Mirror::in_workspace`), whose updates go to the
    /// window's copy. The one rule for what the preview streams.
    own: Vec<TerminalId>,
    /// The part of the previewed grid the window draws.
    shown: PreviewGrid,
    /// The box's fit `(cols, rows)` as the last [`sync_shown`](Self::sync_shown)
    /// saw it; `None` while no box is drawn (never a zero side).
    fit: Option<(u16, u16)>,
    /// The previewed terminal's size `(cols, rows)` as the last sync saw it;
    /// `None` until a screen arrived.
    size: Option<(u16, u16)>,
    /// The fit already asked of the previewed terminal, since its size last
    /// changed.
    asked: Option<(TerminalId, (u16, u16))>,
    /// The preview's heading, set when the preview or rows change.
    title: String,
    /// The keys typed into the preview: it owes the releases of the presses
    /// it sent.
    keys: KeyRouter,
    /// The previewed terminal was typed or pasted into: it is seen at once.
    typed: Option<TerminalId>,
    /// The previewed terminal and since when it has been on screen in the
    /// focused window (see [`SEEN_DWELL`]).
    dwell: Option<(TerminalId, Instant)>,
    /// The statuses `MarkSeen` was sent for (see [`seen_to_send`]).
    seen_sent: HashMap<TerminalId, StatusView>,
    /// The previewed terminal, the box's fit, and since when the preview has
    /// rested on both in the focused window (see [`RESIZE_DWELL`]).
    rest: Option<(TerminalId, (u16, u16), Instant)>,
    /// The terminal this preview resized and its size before the first of
    /// those resizes: given back when the preview stops showing it
    /// ([`give_back`](Self::give_back)).
    lent: Option<(TerminalId, (u16, u16))>,
}

impl PreviewState {
    /// A preview of `term` (the window's focused terminal as the Overview
    /// opens), streaming nothing yet.
    pub(super) fn new(term: Option<TerminalId>) -> Self {
        Self {
            term,
            drawn: true,
            stream: None,
            current: false,
            own: Vec::new(),
            shown: PreviewGrid::default(),
            fit: None,
            size: None,
            asked: None,
            title: String::new(),
            keys: KeyRouter::default(),
            typed: None,
            dwell: None,
            seen_sent: HashMap::new(),
            rest: None,
            lent: None,
        }
    }

    /// The previewed terminal.
    #[must_use]
    pub(crate) fn term(&self) -> Option<TerminalId> {
        self.term
    }

    /// Whether the window has room for the preview.
    pub(super) fn drawn(&self) -> bool {
        self.drawn
    }

    /// The terminal the server is told the preview shows: none while the
    /// preview is not drawn.
    pub(super) fn looked_at(&self) -> Option<TerminalId> {
        self.term.filter(|_| self.drawn)
    }

    /// Takes whether the window has room for the preview, and tells the server
    /// when that changes what is looked at.
    pub(super) fn set_drawn(&mut self, drawn: bool, effects: &mut Vec<Effect>) {
        if drawn != self.drawn {
            self.finish_input(effects);
            self.drawn = drawn;
            self.current = false;
            if !drawn {
                // The window skips `sync_shown` while there is no box: the old fit is stale.
                self.fit = None;
                self.give_back_into(effects);
            }
            if self.term.is_some() {
                self.tell(effects);
            }
        }
    }

    /// End this preview's input while the server still accepts it. A later
    /// physical release cannot fall through to the next preview.
    fn finish_input(&mut self, effects: &mut Vec<Effect>) {
        if let Some((term, releases)) = self.take_input() {
            effects.push(Effect::FinishPreview(term, releases));
        }
    }

    /// Tells the server which terminal the preview shows.
    fn tell(&self, effects: &mut Vec<Effect>) {
        let term = self.looked_at();
        effects.push(Effect::Send(ClientMsg::Preview { term }));
    }

    /// Sends `msg`, which is about `term` and which the server takes only for
    /// a terminal of this window's workspace or its preview. A preview that is
    /// not drawn is named for just that message.
    pub(super) fn send_about(&self, term: TerminalId, msg: ClientMsg, effects: &mut Vec<Effect>) {
        let unnamed = !self.drawn && self.streamed() == Some(term);
        if unnamed {
            effects.push(Effect::Send(ClientMsg::Preview { term: Some(term) }));
        }
        effects.push(Effect::Send(msg));
        if unnamed {
            self.tell(effects);
        }
    }

    /// The terminal the server streams as the preview (while it is drawn).
    #[must_use]
    pub(crate) fn streamed(&self) -> Option<TerminalId> {
        self.stream.as_ref().map(|s| s.term)
    }

    /// The preview's heading (empty with nothing previewed).
    pub(super) fn title(&self) -> &str {
        &self.title
    }

    /// The one rule for the preview's screen, for paint and prepare
    /// ([`sync_shown`](Self::sync_shown)): `own`, the window's copy when the
    /// terminal is in its workspace, else the streamed screen. A window copy
    /// of a terminal outside the workspace is never passed (it would be
    /// stale).
    pub(crate) fn source<'a>(&'a self, own: Option<&'a TermView>) -> Option<&'a TermView> {
        own.or_else(|| self.stream.as_ref()?.screen.as_ref())
    }

    /// Source column and row at the preview's top left after sync.
    pub(crate) fn origin(&self) -> (u16, u16) {
        self.shown.origin()
    }

    /// Copies the part of [`source`](Self::source)`(own)` that fits `fit`
    /// `(cols, rows)` into the preview's grid, and returns it to prepare
    /// (`has_keyboard`: the preview has the keys, so it follows the cursor's
    /// column); `None` with nothing previewed or no screen for it.
    pub(crate) fn sync_shown(
        &mut self,
        own: Option<&TermView>,
        fit: (u16, u16),
        has_keyboard: bool,
    ) -> Option<&mut GridView> {
        let term = self.term?;
        self.fit = Some(fit).filter(|&(c, r)| self.drawn && c > 0 && r > 0);
        // `source` borrows the whole preview: the grid steps out while it is
        // copied into (a move, no allocation).
        let mut shown = std::mem::take(&mut self.shown);
        let src = self.source(own);
        if let Some(src) = src {
            shown.sync(term, &src.grid, fit, has_keyboard, src.preedit_drawn());
        }
        let size = src.map(|s| (s.grid.cols(), s.grid.rows()));
        let copied = src.is_some();
        self.shown = shown;
        if size != self.size {
            // An update showed a new size: a fit asked before may need asking again.
            self.size = size;
            self.asked = None;
        }
        copied.then_some(self.shown.grid_mut())
    }

    /// Applies an update of the streamed terminal to its screen; an update
    /// of any other terminal is not the preview's.
    pub(crate) fn apply_update(&mut self, u: &TermUpdate) {
        let Some(stream) = self.stream.as_mut().filter(|s| s.term == u.term) else {
            return;
        };
        stream.screen.get_or_insert_with(TermView::default).apply(u);
        self.current = self.drawn;
        self.shown.mark_stale();
    }

    /// Whether the screen of `term` is the previewed terminal's as it is now.
    /// Not while the preview is not drawn, when the server may send no update
    /// of it, nor until the first update once it shows `term`.
    pub(super) fn is_current(&self, term: TerminalId) -> bool {
        self.current && self.term == Some(term)
    }

    /// Whether the streamed `term` has bracketed paste on; off while its
    /// screen is not [current](Self::is_current).
    pub(super) fn streamed_bracketed(&self, term: TerminalId) -> bool {
        self.stream
            .as_ref()
            .filter(|s| s.term == term && self.is_current(term))
            .and_then(|s| s.screen.as_ref())
            .is_some_and(|v| v.modes.bracketed_paste)
    }

    /// The streamed screen of `term`, to draw the input method's preedit
    /// into (the screen [`source`](Self::source) reads when the window has
    /// no copy of `term`); `None` when `term` is not streamed or no update
    /// arrived yet. The copy follows at the next sync.
    pub(crate) fn streamed_screen_mut(&mut self, term: TerminalId) -> Option<&mut TermView> {
        let stream = self.stream.as_mut().filter(|s| s.term == term)?;
        self.shown.mark_stale();
        stream.screen.as_mut()
    }

    /// Takes the streamed screen (a streamed terminal that joined the
    /// window's workspace: its updates go to the window's copy now).
    pub(super) fn take_screen(&mut self) -> Option<TermView> {
        self.stream.as_mut()?.screen.take()
    }

    /// An update of `term` was applied to the window's own copy: the preview
    /// of an own terminal reads that one.
    pub(super) fn own_updated(&mut self, term: TerminalId) {
        if self.term == Some(term) {
            self.current = self.drawn;
        }
        self.screen_changed(term);
    }

    /// `term`'s screen changed in the window (an update, or a preedit drawn
    /// into it): copy it again if previewed.
    pub(super) fn screen_changed(&mut self, term: TerminalId) {
        if self.term == Some(term) {
            self.shown.mark_stale();
        }
    }

    /// Points the preview at `term`, the selected terminal row's, with
    /// heading `heading`, and tells the server which terminal it is, own or
    /// not: the server counts only the preview as looked at while the
    /// Overview covers the panes, and streams it unless one of this window's
    /// visible panes shows it. Updates of an own terminal (see
    /// [`set_own`](Self::set_own)) go to the window's copy, which is the
    /// screen the preview reads for it (so an own terminal in a background
    /// tab shows live); the stream is only other terminals. While the preview is
    /// not drawn the server is told nothing: [`set_drawn`](Self::set_drawn)
    /// tells it once there is room.
    pub(super) fn follow(
        &mut self,
        term: Option<TerminalId>,
        heading: &str,
        effects: &mut Vec<Effect>,
    ) {
        let changed = term != self.term;
        if changed {
            self.finish_input(effects);
            // While the server still takes a resize of the terminal left.
            self.give_back_into(effects);
            self.term = term;
            self.current = false;
            self.typed = None;
            self.asked = None;
            self.size = None;
            self.shown.mark_stale();
        }
        self.title.clear();
        if term.is_some() {
            self.title.push_str(heading);
        }
        let restream = self.restream(effects);
        if self.drawn && (changed || restream) {
            self.tell(effects);
        }
    }

    /// Takes this window's own terminals, `terms`, as its layout changed: a
    /// previewed terminal that joined them stops streaming (the window
    /// adopts its screen first), and one that left them streams.
    pub(super) fn set_own(
        &mut self,
        terms: impl IntoIterator<Item = TerminalId>,
        effects: &mut Vec<Effect>,
    ) {
        self.own.clear();
        self.own.extend(terms);
        if self.restream(effects) && self.drawn {
            self.tell(effects);
        }
    }

    /// Streams the previewed terminal unless it is own. A stream that ends
    /// is stopped once, and its screen goes. Returns whether the stream
    /// changed.
    fn restream(&mut self, effects: &mut Vec<Effect>) -> bool {
        let stream = self.term.filter(|t| !self.own.contains(t));
        if stream == self.streamed() {
            return false;
        }
        if let Some(old) = self.streamed() {
            effects.push(Effect::StreamStopped(old));
        }
        self.stream = stream.map(|term| Stream { term, screen: None });
        self.current = false;
        true
    }

    /// `MarkSeen` for the previewed terminal (see [`seen_to_send`], with
    /// each terminal's status in `terminals`) once it has been on screen for
    /// [`SEEN_DWELL`] while the window has focus, or at once after a key or
    /// paste was typed into it. Selecting a row alone never clears its
    /// status, so walking the list (or a filter that the clearing would
    /// drain) marks nothing, nor does a preview that is not drawn. `now` is
    /// injected.
    pub(super) fn seen(
        &mut self,
        window_focused: bool,
        now: Instant,
        terminals: &HashMap<TerminalId, TerminalView>,
    ) -> Vec<ClientMsg> {
        let looked_at = self.looked_at().filter(|_| window_focused);
        match looked_at {
            None => self.dwell = None,
            Some(t) if self.dwell.is_none_or(|(d, _)| d != t) => self.dwell = Some((t, now)),
            Some(_) => {}
        }
        let ready = looked_at.filter(|t| {
            self.typed == Some(*t)
                || self
                    .dwell
                    .is_some_and(|(_, since)| now.saturating_duration_since(since) >= SEEN_DWELL)
        });
        seen_to_send(
            window_focused,
            ready.as_slice(),
            terminals,
            &mut self.seen_sent,
        )
    }

    /// The `Resize` to the box's fit once the preview has rested on the
    /// terminal for [`RESIZE_DWELL`] at one fit while the window has focus
    /// (see [`size_before_input`](Self::size_before_input) for when the
    /// terminal is asked), so walking the list, or a window drag that changes
    /// the box, resizes nothing until it stops. Not for a terminal `in_panes`,
    /// one of the window's own panes under the overlay, which takes its size
    /// back when the Overview closes: only typing resizes it. `now` is
    /// injected.
    pub(super) fn rested(
        &mut self,
        window_focused: bool,
        in_panes: bool,
        now: Instant,
    ) -> Option<ClientMsg> {
        let resting = self
            .looked_at()
            .filter(|_| window_focused && !in_panes)
            .zip(self.fit);
        let Some((term, fit)) = resting else {
            self.rest = None;
            return None;
        };
        let since = match self.rest {
            Some((t, f, since)) if (t, f) == (term, fit) => since,
            _ => {
                self.rest = Some((term, fit, now));
                now
            }
        };
        if now.saturating_duration_since(since) < RESIZE_DWELL {
            return None;
        }
        self.resize_to_fit()
    }

    /// The `Resize` that gives the terminal this preview resized its size from
    /// before back, once: the preview stops showing it (another row, no room,
    /// or the Overview closing). Sent before the server hears the preview
    /// moved, as it takes a resize only of a terminal the window shows or
    /// previews. The last resize the server receives wins, so one in flight
    /// to the box is overtaken.
    pub(super) fn give_back(&mut self) -> Option<ClientMsg> {
        let (term, (cols, rows)) = self.lent.take()?;
        Some(ClientMsg::Resize {
            term,
            cols,
            rows,
            cell_px: None,
        })
    }

    /// [`give_back`](Self::give_back) as an effect.
    fn give_back_into(&mut self, effects: &mut Vec<Effect>) {
        if let Some(msg) = self.give_back() {
            effects.push(Effect::Send(msg));
        }
    }

    /// How long until the next of the preview's dwells is over (the seen
    /// dwell and the rest), while one runs.
    pub(super) fn dwell_left(&self, now: Instant) -> Option<Duration> {
        let left = |dwell: Duration, since: Instant| {
            dwell
                .checked_sub(now.saturating_duration_since(since))
                .filter(|d| !d.is_zero())
        };
        let seen = self.dwell.and_then(|(_, since)| left(SEEN_DWELL, since));
        let rest = self
            .rest
            .and_then(|(_, _, since)| left(RESIZE_DWELL, since));
        seen.into_iter().chain(rest).min()
    }
}

/// Test-only readers.
#[cfg(test)]
impl PreviewState {
    /// The previewed terminal was typed or pasted into.
    pub(crate) fn typed(&self) -> Option<TerminalId> {
        self.typed
    }
}
