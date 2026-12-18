//! Focus: moving it to the neighbouring pane, focusing a terminal (and telling the server), and resize mode's nudge
//! of the focused pane's edge. The model is `crate::mirror`'s focus and layout.

use witty_core::FocusDir;
use witty_protocol::{ClientMsg, TerminalId};

use super::super::ClientApp;

impl ClientApp {
    /// Moves the focused pane's edge `cells` cells towards `dir` (the
    /// innermost split across that axis), sending the new ratio.
    pub(in crate::app) fn nudge_pane(&mut self, dir: FocusDir, cells: u16) {
        if self.scratch_has_keyboard() {
            return;
        }
        let (Some(from), Some(ws)) = (self.mirror.focused(), self.mirror.workspace()) else {
            return;
        };
        let Some(tab) = usize::try_from(ws.active_tab)
            .ok()
            .and_then(|i| ws.tabs.get(i))
        else {
            return;
        };
        let a = self.mirror.area();
        let area = witty_core::Rect {
            x: a.left(),
            y: a.top(),
            w: a.width().max(1.0),
            h: a.height().max(1.0),
        };
        let cell_px = match dir {
            FocusDir::Left | FocusDir::Right => self.cell_px.0,
            FocusDir::Up | FocusDir::Down => self.cell_px.1,
        };
        let step = f32::from(cells) * cell_px / self.ppp;
        if let Some(layout) = tab.layout()
            && let Some((sep, ratio)) = crate::panes::nudge(layout, area, from, dir, step)
        {
            self.commit_ratio(&sep, ratio);
        }
    }

    /// Moves pane focus; does nothing while the scratch terminal has the
    /// keyboard.
    pub(in crate::app) fn move_focus(&mut self, dir: FocusDir) {
        if self.scratch_has_keyboard() {
            return;
        }
        let (Some(layout), Some(from)) = (self.mirror.active_layout(), self.mirror.focused())
        else {
            return;
        };
        let a = self.mirror.area();
        let area = witty_core::Rect {
            x: a.left(),
            y: a.top(),
            w: a.width().max(1.0),
            h: a.height().max(1.0),
        };
        if let Some(to) = layout.neighbor(from.into(), dir, area) {
            self.focus(to.into());
        }
    }

    /// Focuses `term` now and tells the server.
    pub(in crate::app) fn focus(&mut self, term: TerminalId) {
        if self.mirror.focus(term) {
            self.send(ClientMsg::Focus { term });
        }
    }
}
