//! The window's keyboard mode ([`KeyMode`]): entering one, which ends the
//! one before; ending it, and when it ends by itself ([`end_stale_mode`]);
//! who owns the input ([`input_owner`]); entering and leaving Resize mode;
//! and the overlay the search bar and select mode draw at their pane's
//! top-right corner (it never resizes the panes). Which mode is on changes
//! only through `enter_mode` and `end_mode`, here.
//!
//! [`end_stale_mode`]: ClientApp::end_stale_mode
//! [`input_owner`]: ClientApp::input_owner

use egui::{Align2, Frame, Id, Ui, vec2};
use jetty_protocol::TerminalId;

use super::ClientApp;
use crate::key_mode::{InputOwner, KeyMode, Over};

/// The only ways to change which mode is on, private to this file: the
/// window calls [`ClientApp::enter_mode`] and [`ClientApp::end_mode`].
impl KeyMode {
    /// Turns `next` on, returning the mode it ends.
    fn enter(&mut self, next: Self) -> Self {
        std::mem::replace(self, next)
    }

    /// Ends the mode, returning it.
    fn end(&mut self) -> Self {
        std::mem::take(self)
    }
}

/// Space between an overlay and its pane's top-right corner, in points.
const OVERLAY_MARGIN: f32 = 8.0;

impl ClientApp {
    /// Who takes the window's input now, highest first: a dialog (the
    /// palette included), menu mode (over the [`Self::surface`] the window
    /// shows), the Overview, the other keyboard modes, the input method
    /// while a preedit shows, then the terminal the keyboard drives (the
    /// scratch terminal when it has the keyboard); nobody with none. The one
    /// place that orders them: the keys (the Overview's per key), the
    /// pointer, the input method's gate and [`Self::end_stale_mode`] read
    /// it. Allocates nothing.
    ///
    /// Menu mode ranks above the Overview because its menu bar is drawn
    /// above the overlay; the other modes end when the Overview opens.
    pub(super) fn input_owner(&self) -> InputOwner {
        if self.dialog.is_open() {
            return InputOwner::Dialog;
        }
        let surface = self.surface();
        if self.mode.menu().is_some() {
            return InputOwner::Menu(surface);
        }
        if surface == Over::Overview {
            return InputOwner::Overview;
        }
        if self.mode.is_on() {
            return InputOwner::Mode;
        }
        match self.key_target() {
            Some(t) if self.ime.showing() => InputOwner::Ime(t),
            Some(t) => InputOwner::Terminal(t),
            None => InputOwner::Nobody,
        }
    }

    /// What the window shows under its menu bar: the Overview while it is
    /// open, else the panes. The one place [`Self::input_owner`] and menu
    /// mode read whether the Overview is open.
    pub(super) fn surface(&self) -> Over {
        if self.overview.is_some() {
            Over::Overview
        } else {
            Over::Panes
        }
    }

    /// Turns `next` on, ending the mode before it: one mode at a time.
    pub(super) fn enter_mode(&mut self, next: KeyMode) {
        let old = self.mode.enter(next);
        self.mode_ended(old);
    }

    /// Ends the keyboard mode, if one is on.
    pub(super) fn end_mode(&mut self) {
        let old = self.mode.end();
        self.mode_ended(old);
    }

    /// What ending `old` leaves behind: the next search bar's request ids
    /// follow the closed one's; leaving select mode drops its selection, as
    /// every way out of it does (Windows Terminal's mark mode). Ending any
    /// other mode keeps the mouse's selection (the bar's Copy chord copies
    /// it).
    fn mode_ended(&mut self, old: KeyMode) {
        match old {
            KeyMode::Search(bar) => self.search.close(&bar),
            KeyMode::Select(_) => self.selection.clear(),
            KeyMode::Normal | KeyMode::Menu(_) | KeyMode::Resize(_) => {}
        }
    }

    /// Ends the keyboard mode once what it belongs to has gone. Every mode
    /// ends when a dialog owns the input or the window loses focus (which
    /// also forgets an Alt press, menu mode on or off). Menu mode belongs to
    /// the window: nothing else ends it (it stays under the Overview opened
    /// from outside it, as before). The others end when the Overview owns
    /// the input, and: resize mode when the scratch terminal takes the
    /// keyboard or another tab is shown; the search bar and select mode when
    /// their terminal loses the keyboard (it closed, or another pane or tab
    /// took over); select mode also when its cursor's text left the screen.
    /// Runs at the start of the key pass and after a workspace view is
    /// applied, so a view that takes a mode's terminal away ends the mode in
    /// its own frame.
    pub(super) fn end_stale_mode(&mut self) {
        let focused = self.ctx.input(|i| i.focused);
        let owner = self.input_owner();
        let dialog = owner == InputOwner::Dialog;
        if dialog || !focused {
            self.menu.reset_tap();
        }
        let gone = !focused || dialog;
        let ends = match &self.mode {
            KeyMode::Normal => false,
            KeyMode::Menu(_) => gone,
            KeyMode::Resize(tab) => {
                gone || owner == InputOwner::Overview
                    || self.scratch_has_keys()
                    || self.active_tab_id() != Some(*tab)
            }
            KeyMode::Search(bar) => {
                gone || owner == InputOwner::Overview || self.key_target() != Some(bar.term)
            }
            KeyMode::Select(mode) => {
                gone || owner == InputOwner::Overview
                    || self.key_target() != Some(mode.term)
                    || self.select_text_gone(mode)
            }
        };
        if ends {
            self.end_mode();
        }
    }

    /// Enters Resize mode on the active tab, or leaves it. It needs a focused
    /// pane, and not the scratch terminal holding the keyboard.
    pub(super) fn toggle_resize_mode(&mut self) {
        let on = self.mode.resize().is_some();
        let next = if !on && self.mirror.focused().is_some() && !self.scratch_has_keys() {
            self.active_tab_id()
        } else {
            None
        };
        match next {
            Some(tab) => self.enter_mode(KeyMode::Resize(tab)),
            None if on => self.end_mode(),
            None => {}
        }
    }

    /// Draws `add_contents` in a popup frame at the top-right corner of
    /// `term`'s pane; nothing when the pane is not shown. `id` names the
    /// overlay's area.
    pub(super) fn pane_overlay(
        &self,
        ui: &Ui,
        term: TerminalId,
        id: &'static str,
        add_contents: impl FnOnce(&mut Ui),
    ) {
        let Some(outer) = self.mirror.pane(term).map(|p| p.outer) else {
            return;
        };
        egui::Area::new(Id::unique(id))
            .pivot(Align2::RIGHT_TOP)
            .fixed_pos(outer.right_top() + vec2(-OVERLAY_MARGIN, OVERLAY_MARGIN))
            .interactable(false)
            .show(ui.ctx(), |ui| {
                Frame::popup(ui.style()).show(ui, add_contents);
            });
    }
}

#[cfg(test)]
mod tests {
    use jetty_protocol::{OverviewRequest, SplitDir};

    use super::super::Dialog;
    use super::super::test_support::{FrameIn, split, tabs, term, with_scratch};
    use super::*;
    use crate::key_mode::KeyMode;

    /// Something that may take a mode's owner away.
    type Change = fn(&mut ClientApp);

    #[test]
    fn a_mode_ends_when_its_owner_goes() {
        let modes: [(&str, Change); 4] = [
            ("menu mode", ClientApp::toggle_menu_mode),
            ("resize mode", ClientApp::toggle_resize_mode),
            ("search bar", |a| a.open_search(term(1))),
            ("select mode", |a| a.enter_select_mode(term(1))),
        ];
        // The change, whether the window is focused in the key frame after
        // it, and whether each mode (in `modes`' order) ends. Menu mode
        // belongs to the window; resize mode to its tab; the search bar and
        // select mode to their terminal.
        let changes: [(&str, Change, bool, [bool; 4]); 10] = [
            ("nothing", |_| {}, true, [false, false, false, false]),
            (
                "terminal 1 closed",
                |a| a.show(tabs(&[(0, 2)], 0)),
                true,
                [false, false, true, true],
            ),
            (
                "another pane has the keyboard",
                |a| a.focus(term(2)),
                true,
                [false, false, true, true],
            ),
            (
                "another tab shown",
                |a| a.show(tabs(&[(0, 1), (1, 3)], 1)),
                true,
                [false, true, true, true],
            ),
            (
                "terminal 1 moved to a tab not shown",
                |a| a.show(tabs(&[(0, 2), (1, 1)], 0)),
                true,
                [false, false, true, true],
            ),
            (
                "terminal 1 moved to a tab shown",
                |a| a.show(tabs(&[(0, 2), (1, 1)], 1)),
                true,
                [false, true, false, false],
            ),
            (
                "a dialog",
                |a| assert!(a.open_dialog(Dialog::About)),
                true,
                [true, true, true, true],
            ),
            // Today menu mode outlives the Overview opened from outside it
            // (the tray, a server request): pinned, not changed.
            (
                "the Overview",
                |a| a.open_overview(OverviewRequest::Show),
                true,
                [false, true, true, true],
            ),
            ("window focus lost", |_| {}, false, [true, true, true, true]),
            (
                "the scratch terminal takes the keyboard",
                |a| {
                    a.show(with_scratch(
                        split(SplitDir::Right, term(1), term(2)),
                        term(99),
                    ));
                },
                true,
                [false, true, true, true],
            ),
        ];
        for (change, make, focused, ends) in changes {
            for ((mode, enter), ends) in modes.iter().zip(ends) {
                let mut app = ClientApp::keyboard_on_1();
                enter(&mut app);
                assert!(!matches!(app.mode, KeyMode::Normal), "{mode} is on");
                make(&mut app);
                app.frame(FrameIn::new(Vec::new()).focused(focused));
                assert_eq!(
                    matches!(app.mode, KeyMode::Normal),
                    ends,
                    "{mode} after {change}"
                );
            }
        }
    }
}
