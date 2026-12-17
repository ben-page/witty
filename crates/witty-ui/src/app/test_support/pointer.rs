//! The pointer helpers: each runs one frame ([`ClientApp::frame`]) of the window, so the press meets what the
//! frame draws (the tab bar, panels, widgets). [`ClientApp::press_at`], [`ClientApp::move_to`] and
//! [`ClientApp::release_at`] are the plain ones.
//!
//! Every pointer helper runs its frame a second after the last pass (as
//! [`FrameIn::new`] does), so repeated presses on one spot are separate
//! clicks, not a double click; a test that wants a multi-click runs its
//! frames with [`FrameIn::after`]. [`ClientApp::pass`] and
//! [`ClientApp::hover`] take their own time, which must stay ahead of it.
//! [`ClientApp::lose_release`] alone is an egui pass, not a frame: the
//! release the window lost.
//!
//! [`ClientApp::hover_with`] runs a frame with modifiers held (Ctrl arms a
//! link) and returns the cursor it set; [`ClientApp::press_with`] and
//! [`ClientApp::release_with`] press and release with modifiers held.

use egui::{Event, Modifiers, PointerButton, Pos2};

use super::{AREA, FrameIn, button};
use crate::app::dialog_frame::modal_id;
use crate::app::{ClientApp, Dialog};
use crate::test_events as events;

impl ClientApp {
    /// A press of `button` at `pos`, in one frame.
    pub(in crate::app) fn press_button(&mut self, pos: Pos2, button: PointerButton) {
        self.frame(FrameIn::new(vec![events::button(
            pos,
            button,
            true,
            Modifiers::NONE,
        )]));
    }

    /// A primary press at `pos` with `modifiers` held, in one frame.
    pub(in crate::app) fn press_with(&mut self, pos: Pos2, modifiers: Modifiers) {
        self.frame(FrameIn::new(vec![events::button(
            pos,
            PointerButton::Primary,
            true,
            modifiers,
        )]));
    }

    /// A press of `button` at `pos` with `mods` held (from this frame on, as in egui), in one
    /// frame.
    pub(in crate::app) fn press_button_with(
        &mut self,
        pos: Pos2,
        button: PointerButton,
        mods: Modifiers,
    ) {
        self.frame(FrameIn::new(vec![
            Event::ModifiersChanged(mods),
            events::button(pos, button, true, mods),
        ]));
    }

    /// A release of `button` at `pos` with `mods` held, in one frame.
    pub(in crate::app) fn release_with(
        &mut self,
        pos: Pos2,
        button: PointerButton,
        mods: Modifiers,
    ) {
        self.frame(FrameIn::new(vec![
            Event::ModifiersChanged(mods),
            events::button(pos, button, false, mods),
        ]));
    }

    /// A primary press at `pos`.
    pub(in crate::app) fn press_at(&mut self, pos: Pos2) {
        self.press_button(pos, PointerButton::Primary);
    }

    /// A primary release at `pos`.
    pub(in crate::app) fn release_at(&mut self, pos: Pos2) {
        self.release_button(pos, PointerButton::Primary);
    }

    /// A release of `button` at `pos`, in one frame.
    pub(in crate::app) fn release_button(&mut self, pos: Pos2, button: PointerButton) {
        self.frame(FrameIn::new(vec![events::button(
            pos,
            button,
            false,
            Modifiers::NONE,
        )]));
    }

    /// egui sees the primary release at `pos`, the app does not: a release
    /// the window lost. It is an egui pass, not a frame: the next helper
    /// call is the next frame.
    pub(in crate::app) fn lose_release(&mut self, pos: Pos2) {
        let time = self.ctx.input(|i| i.time);
        let release = events::primary(pos, false);
        self.pass_with(time, vec![release], |_, _| {});
    }

    /// The pointer moves to `pos`, in one frame.
    pub(in crate::app) fn move_to(&mut self, pos: Pos2) {
        self.frame(FrameIn::new(vec![Event::PointerMoved(pos)]));
    }

    /// One frame at `time` where the modifiers become `mods` (held from then on, as in egui) and
    /// the pointer moves to `pos`. Returns the cursor the frame set (its [`FullOutput`]'s).
    pub(in crate::app) fn hover_with(
        &mut self,
        time: f64,
        pos: Pos2,
        mods: Modifiers,
    ) -> egui::CursorIcon {
        let events = vec![Event::ModifiersChanged(mods), Event::PointerMoved(pos)];
        self.frame(FrameIn::new(events).at(time))
            .platform_output
            .cursor_icon
    }

    /// A primary click at `pos` on the open dialog in a window of [`AREA`]
    /// (see [`Self::click_dialog_in`]).
    pub(in crate::app) fn click_dialog(&mut self, pos: egui::Pos2) {
        self.click_dialog_in(AREA, pos);
    }

    /// A primary click at `pos` on the open dialog in a window of `screen`:
    /// the pointer moves there (after the dialog is laid out), then a press
    /// and a release a tenth of a second apart (`show_dialog`'s second
    /// between frames is too long for a click).
    pub(in crate::app) fn click_dialog_in(&mut self, screen: egui::Rect, pos: egui::Pos2) {
        self.show_dialog(screen, 1, vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            let press = crate::test_events::primary(pos, pressed);
            self.frame(FrameIn::new(vec![press]).after(0.1).screen(screen));
        }
    }

    /// [`Self::close_a_dialog_over_in`] in a window of [`AREA`].
    pub(in crate::app) fn close_a_dialog_over(&mut self, over: Pos2, by_button: bool) {
        self.close_a_dialog_over_in(AREA, over, by_button);
    }

    /// Opens About, shows it until it is laid out in a window of `screen`,
    /// and closes it: between frames, or (`by_button`) by a click on its
    /// Close button. The next frame is the first after the close, where egui
    /// still finds the dialog's layer at `over`: it reads the last pass's
    /// layers (#503).
    pub(in crate::app) fn close_a_dialog_over_in(
        &mut self,
        screen: egui::Rect,
        over: Pos2,
        by_button: bool,
    ) {
        assert!(self.open_dialog(Dialog::About));
        let out = self.show_dialog(screen, 3, Vec::new());
        if by_button {
            self.click_dialog_in(screen, button(&out, "Close").center());
        } else {
            self.close_dialog();
        }
        assert!(!self.dialog.is_open(), "the dialog closed");
        assert_eq!(
            self.ctx.layer_id_at(over).map(|l| l.id),
            Some(modal_id()),
            "egui finds the closed dialog at {over:?}"
        );
        self.take_sent();
    }
}
