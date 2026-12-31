//! Mouse reporting to programs: whether a pane's program asked for reports,
//! the reports themselves (presses, motion, the wheel) sent to the server, and
//! the release of a held press (`ReportedPress`) whose release will not
//! reach the window. The reported-press state is `PointerState`'s alone.

use egui::{Event, Modifiers, PointerButton, Pos2};
use witty_protocol::{ClientMsg, MouseEvent, MouseKind, MouseMode, TerminalId};

use crate::app::ClientApp;
use crate::cell::Cell;
use crate::input::egui_mod_bits;

/// The buttons whose presses are reported, at their report button numbers
/// (see [`button_number`]).
pub(super) const REPORTED_BUTTONS: [PointerButton; 3] = [
    PointerButton::Primary,
    PointerButton::Middle,
    PointerButton::Secondary,
];

impl ClientApp {
    pub(in crate::app) fn reports_mouse(&self, term: TerminalId) -> bool {
        self.mirror
            .term(term)
            .is_some_and(|v| v.modes.mouse != MouseMode::Off)
    }

    pub(super) fn reporting(&self, term: TerminalId, mods: Modifiers) -> bool {
        !mods.shift && self.reports_mouse(term)
    }

    pub(in crate::app) fn report(
        &self,
        term: TerminalId,
        kind: MouseKind,
        button: u8,
        cell: Cell,
        mods: Modifiers,
    ) {
        let event = MouseEvent {
            kind,
            button,
            col: cell.col,
            row: cell.row,
            mods: egui_mod_bits(mods),
        };
        self.send(ClientMsg::Mouse { term, event });
    }

    /// Releases each held press whose release will not reach
    /// [`Self::release`], at its last reported cell: every one when `all` (a
    /// dialog or the Overview covers the panes, or the window lost focus, at
    /// its event); one whose pane left the view (another tab shown, the
    /// scratch terminal hidden, the terminal closed); one whose button egui
    /// counts as up (`down`, by report button number) with no release in
    /// this pass: a lost release, delivered in a pass that did not run
    /// `pointer` (the window hidden, the panes not drawn).
    pub(super) fn release_lost_presses(&mut self, down: [bool; 3], all: bool, mods: Modifiers) {
        for (i, button) in REPORTED_BUTTONS.into_iter().enumerate() {
            let Some(press) = self.pointer.reported(i) else {
                continue;
            };
            let lost = all
                || self.mirror.pane(press.term).is_none()
                || (!down[i] && !released_in(&self.events, button));
            if lost {
                self.release_reported(i, None, mods);
            }
        }
    }

    /// Reports the release of the press held for report button `i`, to the
    /// terminal that got the press: at the cell of that terminal under `pos`
    /// (clamped to its grid, whichever pane `pos` is over), else at the last
    /// cell reported for the press. A press whose terminal is gone from this
    /// window (closed, or moved to another window or workspace) is
    /// forgotten: the server releases a press whose terminal left the
    /// window's reach.
    pub(super) fn release_reported(&mut self, i: usize, pos: Option<Pos2>, mods: Modifiers) {
        let Some(press) = self.pointer.let_go(i) else {
            return;
        };
        if self.mirror.term(press.term).is_none() {
            return;
        }
        let cell = pos
            .and_then(|p| self.cell(press.term, p))
            .unwrap_or(press.cell);
        self.report(press.term, MouseKind::Release, press.button, cell, mods);
    }

    /// Sends `count` wheel steps at the pointer's cell; the engine decides
    /// what the program receives.
    pub(super) fn report_wheel(
        &self,
        term: TerminalId,
        pos: Pos2,
        up: bool,
        count: u32,
        mods: Modifiers,
    ) {
        let Some(cell) = self.cell(term, pos) else {
            return;
        };
        let kind = if up {
            MouseKind::WheelUp
        } else {
            MouseKind::WheelDown
        };
        for _ in 0..count {
            self.report(term, kind, 0, cell, mods);
        }
    }
}

/// Whether `events` hold a release of `button`.
pub(super) fn released_in(events: &[Event], button: PointerButton) -> bool {
    events.iter().any(|e| {
        matches!(
            e,
            Event::PointerButton { button: b, pressed: false, .. } if *b == button
        )
    })
}

/// Mouse report button numbers: 0 left, 1 middle, 2 right.
pub(super) fn button_number(b: PointerButton) -> Option<u8> {
    match b {
        PointerButton::Primary => Some(0),
        PointerButton::Middle => Some(1),
        PointerButton::Secondary => Some(2),
        _ => None,
    }
}
