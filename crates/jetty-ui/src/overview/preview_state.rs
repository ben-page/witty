//! The Overview's preview: the previewed terminal, which follows the
//! selection; the stream the server sends for it when it is not this
//! window's own, with its screen; the copy of the rows that fit
//! ([`PreviewGrid`], which [`visible_rows`] picks); its heading; the keys
//! typed into it; and when it counts as seen.
//!
//! [`PreviewState::source`] is the one rule for the preview's screen: what
//! the window paints and what it prepares both read it.
//!
//! Logic only. The overlay (`OverviewState`) owns one, points it at the
//! selected row ([`follow`](PreviewState::follow)) and hands it the keys
//! while the preview has them, with the chords it must not type and the
//! overlay's paste pin.
//!
//! The previewed terminal keeps the size its own window gave it: a preview
//! never resizes it, with the keyboard or not. Its grid is usually larger than the
//! preview. [`PreviewGrid`] holds
//! the part that fits, at the window's font size: the columns from the left
//! and the rows [`visible_rows`] picks. It is copied only when the
//! terminal's screen, the terminal or the fit changed, and only changed
//! rows are marked for the renderer. An input method's preedit drawn into
//! the source is copied with its cells, and the copy's cursor (the caret
//! while a preedit shows) is the source's less the crop's first row and
//! column: the window places the platform's caret from it.

use std::collections::HashMap;
use std::ops::Range;
use std::time::{Duration, Instant};

use egui::Event;
use jetty_config::{Action, Chord};
use jetty_protocol::{
    ClientMsg, KeyKind, StatusView, TermUpdate, TerminalId, TerminalView, WireText,
};
use jetty_render::GridView;

use super::overlay::Effect;
use super::paste_pin::{PasteFor, PastePin};
use crate::input::is_modifier;
use crate::input_router::{KeyRouter, Routed};
use crate::key_tags::KeyTagger;
use crate::key_units::KeyUnit;
use crate::status::seen_to_send;
use crate::term_view::TermView;

/// How long a preview is on screen in a focused window before it counts as
/// seen.
pub(crate) const SEEN_DWELL: Duration = Duration::from_secs(1);

/// The rows drawn when a grid of `rows` rows is shown in `fit` rows: all of
/// them when they fit; else the bottom `fit` rows when the cursor is among
/// them, or the `fit` rows ending at the cursor row when it is higher up (a
/// shell with a short history shows its prompt and what is above it). A
/// cursor past the grid counts as on its last row.
#[must_use]
pub fn visible_rows(rows: u16, fit: u16, cursor_row: u16) -> Range<u16> {
    if rows <= fit {
        return 0..rows;
    }
    if fit == 0 {
        return 0..0;
    }
    let bottom = rows - fit;
    let cursor = cursor_row.min(rows - 1);
    let start = if cursor >= bottom {
        bottom
    } else {
        (cursor + 1).saturating_sub(fit)
    };
    start..start + fit
}

/// The first column drawn when a grid of `cols` columns is shown in `fit`
/// columns, given the first column drawn last time (`from`): `from` while the
/// cursor is inside `from..from + fit` or hidden (`None`), else the least
/// shift that brings it inside; `0` when every column fits. A `from` that
/// leaves the grid short (the fit grew) is pulled back first; a cursor past
/// the grid counts as on its last column.
#[must_use]
pub fn visible_cols(cols: u16, fit: u16, cursor_col: Option<u16>, from: u16) -> u16 {
    if cols <= fit {
        return 0;
    }
    let last = cols - fit;
    let from = from.min(last);
    let Some(cursor) = cursor_col.map(|c| c.min(cols - 1)) else {
        return from;
    };
    if cursor < from {
        cursor
    } else if cursor >= from + fit {
        cursor + 1 - fit
    } else {
        from
    }
}

/// What a copy was made from: the terminal, the fit, the source's size
/// (`(cols, rows)` each) and whether the preview had the keys.
type Copied = (TerminalId, (u16, u16), (u16, u16), bool);

/// The part of the previewed terminal's grid that fits the preview.
#[derive(Debug, Default)]
pub(crate) struct PreviewGrid {
    /// What the renderer draws (under `preview::preview_key`).
    grid: GridView,
    /// The terminal and fit last copied, with the source's size.
    copied: Option<Copied>,
    /// The source changed since the last copy.
    stale: bool,
    /// The first source column copied (see [`visible_cols`]).
    from: u16,
}

impl PreviewGrid {
    /// The previewed terminal's screen changed: copy it again at the next
    /// [`sync`](Self::sync).
    pub(crate) fn mark_stale(&mut self) {
        self.stale = true;
    }

    /// Copies the part of `src` (terminal `term`'s grid) that fits `fit`
    /// `(cols, rows)`, unless nothing changed since the last copy. Rows whose
    /// cells differ are marked dirty; a new size marks every row. A
    /// preview that `has_keyboard` follows the cursor's column
    /// ([`visible_cols`]); one without shows the columns from the left. With a `preedit`
    /// drawn in `src` the cursor is the input method's caret, followed
    /// whether or not the program shows its cursor (many full-screen
    /// programs hide it). A new terminal, source size or keyboard starts from
    /// column 0. A preedit appearing or going changes `src`, which the
    /// caller marks stale ([`mark_stale`](Self::mark_stale)).
    pub(crate) fn sync(
        &mut self,
        term: TerminalId,
        src: &GridView,
        fit: (u16, u16),
        has_keyboard: bool,
        preedit: bool,
    ) {
        let key = (term, fit, (src.cols(), src.rows()), has_keyboard);
        if !self.stale && self.copied == Some(key) {
            return;
        }
        if self
            .copied
            .is_none_or(|(t, _, size, f)| (t, size, f) != (term, key.2, has_keyboard))
        {
            self.from = 0;
        }
        self.stale = false;
        self.copied = Some(key);
        let cols = if src.is_consistent() {
            src.cols().min(fit.0)
        } else {
            0
        };
        let cursor_col = (src.cursor.visible || preedit).then_some(src.cursor.col);
        self.from = if has_keyboard {
            visible_cols(src.cols(), fit.0, cursor_col, self.from)
        } else {
            0
        };
        let from_col = usize::from(self.from);
        let range = visible_rows(src.rows(), fit.1, src.cursor.row);
        let rows = if cols == 0 {
            0
        } else {
            range.end - range.start
        };
        let g = &mut self.grid;
        if (g.cols(), g.rows()) != (cols, rows) || !g.is_consistent() {
            g.resize(cols, rows);
        }
        for (to, from) in (0..rows).zip(range.clone()) {
            // Compare through the reading accessor: only a row that differs is taken for
            // writing, so an unchanged row stays clean and is not rebuilt on every frame.
            let src_row = &src.row(from)[from_col..];
            if g.row(to).iter().zip(src_row).all(|(d, s)| d == s) {
                continue;
            }
            for (d, s) in g.row_mut(to).iter_mut().zip(src_row) {
                if d != s {
                    d.text.clone_from(&s.text);
                    d.style = s.style;
                    d.wide_spacer = s.wide_spacer;
                }
            }
        }
        let mut cursor = src.cursor;
        cursor.visible = cursor.visible
            && range.contains(&cursor.row)
            && (self.from..self.from + cols).contains(&cursor.col);
        cursor.col = cursor.col.saturating_sub(self.from);
        cursor.row = cursor.row.saturating_sub(range.start);
        g.cursor = cursor;
        g.selection = None;
    }
}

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
    /// The stream the server sends as the preview: the previewed terminal
    /// unless it is this window's own (whose screen the window has).
    stream: Option<Stream>,
    /// This window's own terminals: those of its workspace, as the window's
    /// layout has them (`Mirror::in_workspace`), whose updates go to the
    /// window's copy. The one rule for what the preview streams.
    own: Vec<TerminalId>,
    /// The part of the previewed grid the window draws.
    shown: PreviewGrid,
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
}

impl PreviewState {
    /// A preview of `term` (the window's focused terminal as the Overview
    /// opens), streaming nothing yet.
    pub(super) fn new(term: Option<TerminalId>) -> Self {
        Self {
            term,
            stream: None,
            own: Vec::new(),
            shown: PreviewGrid::default(),
            title: String::new(),
            keys: KeyRouter::default(),
            typed: None,
            dwell: None,
            seen_sent: HashMap::new(),
        }
    }

    /// The previewed terminal.
    #[must_use]
    pub(crate) fn term(&self) -> Option<TerminalId> {
        self.term
    }

    /// The terminal the server streams as the preview.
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
        // `source` borrows the whole preview: the grid steps out while it is
        // copied into (a move, no allocation).
        let mut shown = std::mem::take(&mut self.shown);
        let src = self.source(own);
        if let Some(src) = src {
            shown.sync(term, &src.grid, fit, has_keyboard, src.preedit_drawn());
        }
        let copied = src.is_some();
        self.shown = shown;
        copied.then_some(&mut self.shown.grid)
    }

    /// Applies an update of the streamed terminal to its screen; an update
    /// of any other terminal is not the preview's.
    pub(crate) fn apply_update(&mut self, u: &TermUpdate) {
        let Some(stream) = self.stream.as_mut().filter(|s| s.term == u.term) else {
            return;
        };
        stream.screen.get_or_insert_with(TermView::default).apply(u);
        self.shown.mark_stale();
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

    /// Types `text` into the previewed terminal as `ClientMsg::Text`, the
    /// path a key's text takes (an input method's commit).
    pub(super) fn type_text(&mut self, text: String, effects: &mut Vec<Effect>) {
        let Some(term) = self.term else { return };
        self.typed = Some(term);
        effects.push(match WireText::try_new(text) {
            Ok(text) => Effect::Send(ClientMsg::Text { term, text }),
            Err(e) => Effect::Notice(format!("Not typed: {e}")),
        });
    }

    /// Takes the streamed screen (a streamed terminal that joined the
    /// window's workspace: its updates go to the window's copy now).
    pub(super) fn take_screen(&mut self) -> Option<TermView> {
        self.stream.as_mut()?.screen.take()
    }

    /// `term`'s screen changed in the window: copy it again if previewed.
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
    /// tab shows live); the stream is only other terminals.
    pub(super) fn follow(
        &mut self,
        term: Option<TerminalId>,
        heading: &str,
        effects: &mut Vec<Effect>,
    ) {
        let changed = term != self.term;
        if changed {
            self.term = term;
            self.typed = None;
            // A release owed to the old preview must not reach the new one.
            self.keys.forget();
            self.shown.mark_stale();
        }
        self.title.clear();
        if term.is_some() {
            self.title.push_str(heading);
        }
        let restream = self.restream(effects);
        if changed || restream {
            effects.push(Effect::Send(ClientMsg::Preview { term }));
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
        if self.restream(effects) {
            effects.push(Effect::Send(ClientMsg::Preview { term: self.term }));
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
        true
    }

    /// `MarkSeen` for the previewed terminal (see [`seen_to_send`], with
    /// each terminal's status in `terminals`) once it has been on screen for
    /// [`SEEN_DWELL`] while the window has focus, or at once after a key or
    /// paste was typed into it. Selecting a row alone never clears its
    /// status, so walking the list (or a filter that the clearing would
    /// drain) marks nothing. `now` is injected.
    pub(super) fn seen(
        &mut self,
        window_focused: bool,
        now: Instant,
        terminals: &HashMap<TerminalId, TerminalView>,
    ) -> Vec<ClientMsg> {
        let looked_at = self.term.filter(|_| window_focused);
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

    /// How long until the preview's dwell is over, while one runs.
    pub(super) fn dwell_left(&self, now: Instant) -> Option<Duration> {
        let (_, since) = self.dwell?;
        SEEN_DWELL
            .checked_sub(now.saturating_duration_since(since))
            .filter(|d| !d.is_zero())
    }

    /// A release owed to the preview for `ev`, whatever the keyboard is at now.
    pub(super) fn owed_release(
        &mut self,
        ev: &Event,
        tagger: &KeyTagger,
        pin: &mut PastePin,
        effects: &mut Vec<Effect>,
    ) {
        let mut routed = Vec::new();
        self.keys.owed_release(ev, tagger, &mut routed);
        self.take_routed(routed, pin, effects);
    }

    /// One unit typed into the preview: every key is the terminal's but the
    /// `exempt` chords (the Overview's and Paste's).
    pub(super) fn route(
        &mut self,
        unit: &KeyUnit<'_>,
        tagger: &mut KeyTagger,
        exempt: &[(Chord, Action)],
        pin: &mut PastePin,
        effects: &mut Vec<Effect>,
    ) {
        let mut routed = Vec::new();
        self.keys.route(unit, tagger, exempt, &[], &mut routed);
        self.take_routed(routed, pin, effects);
    }

    /// Ends the frame: the releases of the preview's Keypad `*` presses.
    pub(super) fn finish_frame(
        &mut self,
        tagger: &mut KeyTagger,
        pin: &mut PastePin,
        effects: &mut Vec<Effect>,
    ) {
        let mut routed = Vec::new();
        self.keys.finish_frame(tagger, &mut routed);
        self.take_routed(routed, pin, effects);
    }

    /// In the preview every key is the terminal's, but the Overview's and
    /// Paste's configured chords and Ctrl+Tab. The server's engine encodes
    /// the keys, text and paste for the terminal's modes. A Paste pins the
    /// previewed terminal in `pin`; the clipboard's text goes only to it.
    fn take_routed(&mut self, routed: Vec<Routed>, pin: &mut PastePin, effects: &mut Vec<Effect>) {
        let term = self.term;
        for item in routed {
            match item {
                Routed::Action(Action::OpenOverview) => {
                    effects.push(Effect::RunAction(Action::OpenOverview));
                }
                Routed::Action(Action::Paste) if term.is_some() => {
                    // Pinned now: the text may arrive after the selection moved.
                    if let Some(t) = term {
                        pin.ask(PasteFor::Preview(t));
                    }
                    effects.push(Effect::RequestPaste);
                }
                Routed::Key(event) => {
                    if let Some(term) = term {
                        if event.kind != KeyKind::Release && !is_modifier(&event) {
                            self.typed = Some(term);
                        }
                        effects.push(Effect::Send(ClientMsg::Key { term, event }));
                    }
                }
                Routed::Text(text) => self.type_text(text, effects),
                Routed::Paste(text) => {
                    // Only into the terminal it was asked for, still
                    // previewed; otherwise dropped.
                    // A pin for the search box is not ours: the overlay sends
                    // such a paste to the box before it reaches here, and
                    // this leaves the pin alone.
                    if let Some(PasteFor::Preview(t)) = pin.to() {
                        pin.clear();
                        if term == Some(t) {
                            self.typed = Some(t);
                            effects.push(Effect::Paste { term: t, text });
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

/// Test-only access to what the renderer draws.
#[cfg(test)]
impl PreviewGrid {
    /// What the renderer draws.
    pub(super) fn grid(&self) -> &GridView {
        &self.grid
    }

    /// What the renderer draws, to mark it drawn as the renderer does.
    pub(super) fn grid_mut(&mut self) -> &mut GridView {
        &mut self.grid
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
