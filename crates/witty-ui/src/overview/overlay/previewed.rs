//! The overlay's previewed terminal: the keys typed into it, its screen and
//! stream, and the dwell before it counts as seen. A child of `overlay`, so
//! it reaches the state's private fields without widening them.

use std::time::{Duration, Instant};

use witty_protocol::{ClientMsg, KeyEvent, TermUpdate, TerminalId};
use witty_render::GridView;

use super::{KeyboardAt, OverviewState};
use crate::key_tags::KeyTagger;
use crate::key_units::KeyUnit;
use crate::overview::preview_state::PreviewState;
use crate::term_view::TermView;

impl OverviewState {
    /// The drawn preview and its owed releases, taken on close or after an upgrade pause.
    pub(crate) fn take_preview_input(&mut self) -> Option<(TerminalId, Vec<KeyEvent>)> {
        self.preview.take_input()
    }

    /// The terminal the keyboard types into: the previewed one while the
    /// keys are in the preview, else none (the list and filter take them).
    #[must_use]
    pub(crate) fn typing_target(&self) -> Option<TerminalId> {
        self.preview
            .term()
            .filter(|_| self.keyboard == KeyboardAt::Preview)
    }

    /// Sends the release owed to the preview for `unit`, whatever the keyboard
    /// is at (see [`PreviewState::owed_release`]).
    pub(in crate::overview) fn owed_release(&mut self, unit: &KeyUnit<'_>, tagger: &mut KeyTagger) {
        self.preview
            .owed_release(unit, tagger, &mut self.paste_for, &mut self.effects);
    }

    /// Types `unit` into the previewed terminal (see
    /// [`PreviewState::route`]).
    pub(in crate::overview) fn type_into_preview(
        &mut self,
        unit: &KeyUnit<'_>,
        tagger: &mut KeyTagger,
    ) {
        self.preview.route(
            unit,
            tagger,
            &self.preview_exempt,
            &mut self.paste_for,
            &mut self.effects,
        );
    }

    /// Types an input method's commit into the previewed terminal (see
    /// [`PreviewState::type_text`]).
    pub(crate) fn type_text_into_preview(&mut self, text: String) {
        self.preview.type_text(text, &mut self.effects);
    }

    /// The streamed screen of `term`, to draw a preedit into (see
    /// [`PreviewState::streamed_screen_mut`]).
    pub(crate) fn streamed_screen_mut(&mut self, term: TerminalId) -> Option<&mut TermView> {
        self.preview.streamed_screen_mut(term)
    }

    /// A paste asked for in the preview arrived after the keyboard left it:
    /// dropped, and the pin with it.
    pub(in crate::overview) fn drop_paste(&mut self) {
        self.paste_for.clear();
    }

    /// A drawn frame's keys begin, egui's frame `frame`: a paste pin lasts only
    /// until the frame that can carry its answer (see
    /// [`PastePin::new_frame`](crate::overview::paste_pin::PastePin::new_frame)).
    /// The window calls it in every drawn pass, whoever has the keys.
    pub(crate) fn begin_keys(&mut self, frame: u64) {
        self.paste_for.new_frame(frame);
    }

    /// Ends the frame for the preview: the releases of its Keypad `*`
    /// presses.
    pub(crate) fn finish_keys(&mut self, tagger: &mut KeyTagger) {
        self.preview
            .finish_frame(tagger, &mut self.paste_for, &mut self.effects);
    }

    /// The preview: the previewed terminal, its stream and its heading.
    pub(crate) fn preview(&self) -> &PreviewState {
        &self.preview
    }

    /// The previewed terminal's screen (see [`PreviewState::source`]): `own`
    /// is the window's copy, passed only for a terminal in its workspace.
    pub(crate) fn screen<'a>(&'a self, own: Option<&'a TermView>) -> Option<&'a TermView> {
        self.preview.source(own)
    }

    /// Copies the part of [`screen`](Self::screen)`(own)` that fits `fit`
    /// `(cols, rows)` into the preview's grid, and returns it to prepare
    /// (see [`PreviewState::sync_shown`]).
    pub(crate) fn sync_shown(
        &mut self,
        own: Option<&TermView>,
        fit: (u16, u16),
    ) -> Option<&mut GridView> {
        let has_keyboard = self.keyboard == KeyboardAt::Preview;
        self.preview.sync_shown(own, fit, has_keyboard)
    }

    /// Whether the streamed `term` has bracketed paste on (see
    /// [`PreviewState::streamed_bracketed`]).
    pub(crate) fn streamed_bracketed(&self, term: TerminalId) -> bool {
        self.preview.streamed_bracketed(term)
    }

    /// Whether `term` is previewed and its screen is up to date (see
    /// [`PreviewState::is_current`]).
    pub(crate) fn is_current(&self, term: TerminalId) -> bool {
        self.preview.is_current(term)
    }

    /// The terminal the server streams as the preview.
    pub(crate) fn streamed(&self) -> Option<TerminalId> {
        self.preview.streamed()
    }

    /// Applies a streamed update to the preview's screen (see
    /// [`PreviewState::apply_update`]).
    pub(crate) fn apply_preview(&mut self, u: &TermUpdate) {
        self.preview.apply_update(u);
    }

    /// Whether the window has room for the preview, set before each draw (see
    /// [`PreviewState::set_drawn`]). Keys in a preview that is no longer drawn
    /// go to the list: they would be typed into a terminal that does not show.
    pub(crate) fn set_preview_drawn(&mut self, drawn: bool) {
        self.preview.set_drawn(drawn, &mut self.effects);
        if !drawn && self.keyboard == KeyboardAt::Preview {
            self.move_keyboard(KeyboardAt::List);
        }
    }

    /// Sends `msg` about `term`, drawn in the preview or not (see
    /// [`PreviewState::send_about`]).
    pub(crate) fn send_about(&mut self, term: TerminalId, msg: ClientMsg) {
        self.preview.send_about(term, msg, &mut self.effects);
    }

    /// Takes this window's own terminals (see [`PreviewState::set_own`]).
    pub(crate) fn set_own(&mut self, terms: impl IntoIterator<Item = TerminalId>) {
        self.preview.set_own(terms, &mut self.effects);
    }

    /// Takes the streamed terminal's screen: it joined the window's
    /// workspace, whose copy it becomes.
    pub(crate) fn take_streamed_screen(&mut self) -> Option<TermView> {
        self.preview.take_screen()
    }

    /// An update of `term` was applied to the window's own copy (see
    /// [`PreviewState::own_updated`]).
    pub(crate) fn own_updated(&mut self, term: TerminalId) {
        self.preview.own_updated(term);
    }

    /// `term`'s screen changed in the window: copy it again if previewed.
    pub(crate) fn screen_changed(&mut self, term: TerminalId) {
        self.preview.screen_changed(term);
    }

    /// `MarkSeen` for the previewed terminal once it has been looked at
    /// (see [`PreviewState::seen`]). `now` is injected.
    pub(crate) fn seen(&mut self, window_focused: bool, now: Instant) -> Vec<ClientMsg> {
        self.preview
            .seen(window_focused, now, self.list.terminals())
    }

    /// The `Resize` giving back the size of the terminal the preview resized
    /// (see [`PreviewState::give_back`]), as the Overview closes.
    pub(crate) fn give_back(&mut self) -> Option<ClientMsg> {
        self.preview.give_back()
    }

    /// The previewed terminal's `Resize` to the box once the preview has
    /// rested on it (see [`PreviewState::rested`]). `now` is injected.
    pub(crate) fn rested(
        &mut self,
        window_focused: bool,
        in_panes: bool,
        now: Instant,
    ) -> Option<ClientMsg> {
        self.preview.rested(window_focused, in_panes, now)
    }

    /// How long until the next of the preview's dwells is over, while one
    /// runs (the window repaints then, so [`seen`](Self::seen) and
    /// [`rested`](Self::rested) run without input).
    pub(crate) fn dwell_left(&self, now: Instant) -> Option<Duration> {
        self.preview.dwell_left(now)
    }
}
