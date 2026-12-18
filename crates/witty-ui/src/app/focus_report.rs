//! The focus reports' glue: what the window tells the server of focus, from `ClientApp`'s state. The
//! rules (what changed, what is remembered) are `crate::focus_report`; the window-focus report is
//! `raise`.

use witty_protocol::{ClientMsg, TerminalId};

use super::ClientApp;
use crate::focus_report::{ReportedFocus, focus_changes, remembered_focus};

impl ClientApp {
    /// Tells the server which terminal gained or lost focus
    /// this frame, once the connection is live. A release owed to a terminal is dropped on any change: it
    /// must not go to another terminal. Runs in `logic` (a hidden window
    /// too) and again at the end of `ui`, for a change the frame made; a
    /// change is reported once.
    /// Under the upgrade overlay nothing is sent, so nothing is taken as sent: the first frame after an abort
    /// reports the current focus.
    pub(super) fn send_focus_reports(&mut self) {
        // A close can send Detach during the pass. Do not focus the
        // preview again at the end of that pass.
        if self.life.detached() || self.upgrade.holds_input() {
            return;
        }
        // While the Overview is open its preview has the keys, or nothing.
        let target = self.overview.as_ref().map_or_else(
            || self.key_target(),
            crate::overview::overlay::OverviewState::typing_target,
        );
        let after = ReportedFocus {
            window: super::window_has_focus(&self.ctx),
            target,
        };
        let live = self.is_live();
        let mut changes = Vec::new();
        focus_changes(self.reported_focus, after, &mut changes);
        self.reported_focus = remembered_focus(self.reported_focus, after, live);
        if changes.is_empty() || !live {
            return;
        }
        self.keys.forget();
        for (term, focused) in changes {
            self.send(ClientMsg::FocusReport { term, focused });
        }
    }

    /// Send the old preview its focus-out before its access ends.
    pub(super) fn leave_preview_focus(&mut self, term: TerminalId) {
        // Closing onto the same pane keeps its focus. Otherwise the usual
        // frame-end check owes only the next terminal its focus-in.
        if self.reported_focus.window
            && self.reported_focus.target == Some(term)
            && (self.overview.is_some() || self.key_target() != Some(term))
            && self.try_send(ClientMsg::FocusReport {
                term,
                focused: false,
            })
        {
            self.reported_focus.target = None;
        }
    }

    /// A new connection has heard no focus report: the next report tells it
    /// the window's focus and its terminal's afresh (focus reports).
    pub(super) fn forget_reported_focus(&mut self) {
        self.reported_focus = ReportedFocus::default();
    }
}
