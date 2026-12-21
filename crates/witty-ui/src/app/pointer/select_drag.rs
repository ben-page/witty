//! The terminal selection drag: its head follows the pointer's cell, and held
//! past its pane's top or bottom edge it keeps scrolling its terminal (#584)
//! through the wheel's path ([`ClientApp::scroll`]), at the rate
//! [`EdgeScroll`](crate::pointer::EdgeScroll) gives. The edges are those of
//! the grid the pane shows ([`ClientApp::shown`]): above a terminal sized
//! elsewhere and larger than its pane, the drag scrolls history while the
//! terminal's own top rows stay hidden above the pane, and the head stays on
//! the top row the pane shows.
//!
//! Each pointer pass ticks it from where the pointer is, or was last seen in
//! the drag: egui forgets the position the pass after the pointer leaves the
//! window, and the drag goes on. The room each way comes from the mirror as
//! it is in that pass, and the head is set again from the view as it is, so
//! it lands on the rows the server's answer brings, never on a predicted line.

use egui::Pos2;
use witty_protocol::TerminalId;

use crate::app::ClientApp;
use crate::pointer::{Room, past_edge};

impl ClientApp {
    /// Moves the selection's head to `term`'s cell under `pos`, clamped to
    /// its grid, as the view shows it now. A selection in another terminal
    /// is left alone.
    pub(super) fn extend_selection(&mut self, term: TerminalId, pos: Pos2) {
        if let Some(cell) = self.cell(term, pos) {
            let head = self.pos_of(term, cell);
            let sel = self.selection.current_mut().filter(|s| s.term == term);
            if let (Some(sel), Some(head)) = (sel, head) {
                sel.drag_to(head);
            }
        }
    }

    /// One pass of the selection drag's edge auto-scroll at egui's clock
    /// `time`: held past the top (bottom) of the grid its pane shows
    /// ([`ClientApp::shown`]) with history above (below)
    /// the view, it scrolls the rows due, moves the head with the view and
    /// asks for a repaint when the next row is due. Inside, or with no room,
    /// it asks for nothing.
    pub(super) fn auto_scroll_selection(&mut self, time: f64) {
        let seen = self.ctx.input(|i| i.pointer.interact_pos());
        let Some(drag) = self.pointer.selection_auto() else {
            return;
        };
        let term = drag.term;
        let pos = seen.or(drag.at);
        drag.at = pos;
        let (past, room) = match (pos, self.shown_of(term), self.mirror.term(term)) {
            (Some(pos), Some(grid), Some(v)) => (
                past_edge(pos.y, grid.top(), grid.bottom()),
                Room {
                    up: v.viewport_offset < v.history,
                    down: v.viewport_offset > 0,
                },
            ),
            _ => (
                0.0,
                Room {
                    up: false,
                    down: false,
                },
            ),
        };
        let Some(drag) = self.pointer.selection_auto() else {
            return;
        };
        let step = drag.auto.tick(past, room, time);
        if step.rows != 0 {
            // Rows up (negative) scroll back: the wheel's positive delta.
            self.scroll(term, Some(-step.rows));
        }
        if let Some(pos) = pos.filter(|_| past != 0.0) {
            self.extend_selection(term, pos);
        }
        if let Some(delay) = step.repaint {
            self.ctx.request_repaint_after(delay);
        }
    }
}
