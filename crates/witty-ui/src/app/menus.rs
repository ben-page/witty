//! Menu mode in the window: every input event passes through
//! [`menu_event`] before the shortcuts and the terminal see it (except while
//! the search bar or select mode is on: they take every event). Its on-state
//! is the window's keyboard mode; what it keeps while off (the Alt tap) is
//! `ClientApp::menu`. It records the surface it began over (the panes or the
//! Overview, `ClientApp::surface`), and ends when the window loses focus, a
//! dialog opens, or that surface changes: the Overview opened under it, by
//! any route, or closed under it (`ClientApp::end_stale_mode`).
//!
//! A window losing focus closes every menu open in it before anything is
//! drawn: egui's popups (the bar's menus and their submenus, the context
//! menus, the tab bar's lists, a dialog's drop-downs) and the Overview's row
//! menu; the Overview stays (`ClientApp::close_menus_on_focus_loss`). The
//! signal is the pass's `WindowFocused(false)` event, not the window's
//! unfocused state: a menu opened by the click that focuses the window stays
//! open if the focus arrives a pass late. A menu opened by a click in the
//! same pass as the focus loss stays open: the close runs in `logic`, before
//! `ui` handles that pass's click. On a hidden window's logic-only pass the
//! events are the last drawn pass's, so a stale `WindowFocused(false)` runs
//! the close again (nothing opens without a `ui` pass); a focus loss that
//! arrives while hidden applies on the next drawn pass, before drawing.
//! `focus_tests` holds its tests.

use super::ClientApp;
use crate::command::Command;
use crate::key_mode::{KeyMode, Over};
use crate::key_units::KeyUnit;
use crate::menus::mode::{ChordKeys, MenuBarMode, MenuInput, MenuKey, MenuNav, MenuOn, menu_event};
use crate::menus::tree::TOP_MENUS;
use crate::menus::{menu_popup_id, path_entries};
use crate::overview::OVERVIEW_KEPT;
use crate::overview::overlay::KeyboardAt;

impl ClientApp {
    /// Gives `unit` to menu mode first: `true` when it belongs to menu mode
    /// (while the mode is on, every key but a Ctrl or Alt one, with its
    /// text, and `Text`; a Ctrl or Alt key leaves the mode and goes on), and
    /// the caller skips it. Runs the command an entry's letter picked.
    pub(super) fn menu_mode_event(&mut self, unit: &KeyUnit<'_>) -> bool {
        let on = self.mode.menu_mut().map(std::mem::take);
        let was_on = on.is_some();
        let mut nav = MenuNav::join(on, std::mem::take(&mut self.menu));
        let (commands, consumed) = {
            let cx = self.window_facts();
            let open = |path: &[usize]| path_entries(path, &cx);
            let drawn = match &nav.mode {
                MenuBarMode::Open(path) => path.clone(),
                _ => Vec::new(),
            };
            let inside = |pos| {
                self.layer_at(pos)
                    .is_some_and(|l| (0..drawn.len()).any(|d| l.id == menu_popup_id(&drawn[..=d])))
            };
            // A menu already open owns the keyboard until it ends as usual,
            // the `menu_mode` chord included: it is matched against the full
            // bindings.
            let chords = self.live_chords();
            let input = MenuInput {
                tops: TOP_MENUS,
                open_entries: &open,
                bindings: &self.bindings,
                alt_tap: self.settings.get().menus.alt_tap && self.chords_on(),
                chords,
                kept: self.kept_chords(),
                inside_menu: &inside,
            };
            route_in_menu_mode(&mut nav, &input, std::slice::from_ref(unit))
        };
        let (on, keys) = nav.split();
        self.menu = keys;
        match (on, self.mode.menu_mut()) {
            (Some(on), Some(still)) => *still = on,
            (Some(on), None) => {
                // A menu opened with the mouse would sit under the keyboard's.
                egui::Popup::close_all(&self.ctx);
                // One mode at a time: this ends resize mode (the search bar
                // and select mode take every event before menu mode).
                self.enter_mode(KeyMode::Menu(on, self.surface()));
            }
            (None, _) if was_on => self.end_mode(),
            (None, _) => {}
        }
        for c in commands {
            self.run(c);
        }
        consumed > 0
    }

    /// Closes every menu open in the window when this pass's events hold
    /// `WindowFocused(false)`: egui's popups and the Overview's row menu (the
    /// Overview stays). From `frame_free_logic`, before anything is drawn.
    pub(super) fn close_menus_on_focus_loss(&mut self, ctx: &egui::Context) {
        let lost = ctx.input(|i| {
            i.events
                .iter()
                .any(|e| matches!(e, egui::Event::WindowFocused(false)))
        });
        if !lost {
            return;
        }
        egui::Popup::close_all(ctx);
        if let Some(ov) = &mut self.overview {
            ov.close_menu();
        }
    }

    /// Whether the menu chords and the Alt tap work now: while an input
    /// method shows a preedit, Ctrl and Alt keys are its own, while Witty
    /// mode is off they are the program's, and while a dialog, the search
    /// bar or select mode is open it owns the keyboard.
    fn chords_on(&self) -> bool {
        self.witty_mode
            && !self.ime.showing()
            && !self.dialog.is_open()
            && !matches!(
                self.mode,
                KeyMode::Search(_) | KeyMode::Select(_) | KeyMode::Quick(_)
            )
    }

    /// The menu chords the surface under the keyboard keeps for itself: the
    /// Overview's list and search box keep Ctrl+F (`OVERVIEW_KEPT`); its
    /// preview, like a pane, keeps none.
    fn kept_chords(&self) -> &'static [(egui::Key, egui::Modifiers)] {
        match self.surface() {
            Over::Overview
                if self
                    .overview
                    .as_ref()
                    .is_none_or(|ov| ov.keyboard() != KeyboardAt::Preview) =>
            {
                OVERVIEW_KEPT
            }
            Over::Overview | Over::Panes => &[],
        }
    }

    /// The chord modifiers that open menus now (none while
    /// [`Self::chords_on`] says no); they also light the bar's letters.
    pub(super) fn live_chords(&self) -> ChordKeys {
        if self.chords_on() {
            ChordKeys::of(&self.settings.get().menus)
        } else {
            ChordKeys::NONE
        }
    }

    /// Runs the `menu_mode` action: enters menu mode when it is off, leaves
    /// it when it is on. In practice it only enters: while the mode is on,
    /// [`menu_event`] takes the chord first, and an open dialog (the
    /// palette) has already ended it. Entering ends the other modes.
    pub(super) fn toggle_menu_mode(&mut self) {
        if self.mode.menu().is_some() {
            self.end_mode();
        } else {
            egui::Popup::close_all(&self.ctx);
            self.enter_mode(KeyMode::Menu(MenuOn::bar(), self.surface()));
        }
    }
}

/// Routes `units` through menu mode: the commands picked, and how many
/// events menu mode consumed (a press and its text are two; none of those
/// reach a terminal).
pub(super) fn route_in_menu_mode(
    nav: &mut MenuNav,
    input: &MenuInput<'_>,
    units: &[KeyUnit<'_>],
) -> (Vec<Command>, usize) {
    let mut commands = Vec::new();
    let mut consumed = 0;
    for unit in units {
        match menu_event(nav, input, unit) {
            None => {}
            Some(MenuKey::Run(c)) => {
                commands.push(c);
                consumed += unit.events();
            }
            Some(MenuKey::Consumed | MenuKey::Left) => consumed += unit.events(),
        }
    }
    (commands, consumed)
}

#[cfg(test)]
mod focus_tests;
#[cfg(test)]
mod tests;
