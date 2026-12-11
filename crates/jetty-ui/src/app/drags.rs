//! The drags that resize things: a separator between panes (live while it
//! moves, one `SetRatio` to the server when it ends), the activity panel's
//! edge (live, saved once when it ends), ending drags (every one on a primary
//! release; a drag whose tab or terminal left the layout at the next move)
//! and finishing what ended, and the resize cursor over a drag handle.
//! `pointer` routes the presses and motion here; the scratch terminal's
//! bottom edge lives in `scratch`. The drags themselves are
//! [`PointerState`](crate::pointer::PointerState)'s.

use egui::{CursorIcon, LayerId, Pos2};
use jetty_config::SettingChange;
use jetty_protocol::{ClientMsg, TabId, TerminalId};

use super::ClientApp;
use crate::panes::{Separator, min_grid_width, panel_edge, panel_width_at};
use crate::pointer::{Ended, SepDrag};

impl ClientApp {
    /// Ends every drag (a primary release; a dialog or the Overview over the
    /// panes) and finishes each; returns the terminal of the selection drag
    /// that ended, if one did.
    pub(super) fn end_drags(&mut self) -> Option<TerminalId> {
        let ended = self.pointer.end_drags();
        self.finish_drags(ended);
        ended.selection
    }

    /// Ends every drag but the selection's (a lost release, a focus loss) and
    /// finishes each.
    pub(super) fn end_drags_but_selection(&mut self) {
        let ended = self.pointer.end_drags_but_selection();
        self.finish_drags(ended);
    }

    /// Ends each drag whose tab or terminal left the layout, and finishes it.
    pub(super) fn end_orphaned_drags(&mut self) {
        let ended = self.pointer.end_orphaned_drags(&self.mirror);
        self.finish_drags(ended);
    }

    /// Finishes drags that ended, in the order a release ends them: a
    /// separator that moved tells the server its final ratio (one `SetRatio`
    /// per drag; the local override stays until the server's view carries
    /// it), the scratch terminal's edge and a panel's edge save what changed.
    pub(super) fn finish_drags(&mut self, ended: Ended) {
        if let Some(SepDrag {
            sep,
            tab,
            ratio: Some(ratio),
        }) = ended.sep
        {
            self.send_ratio(tab, &sep, ratio);
        }
        if let Some(start) = ended.edge {
            self.edge_drag_ended(start);
        }
        if let Some(drag) = ended.panel {
            let width = self.settings.activity_panel.width_px;
            if (width - drag.start).abs() > f32::EPSILON {
                self.save_setting(&SettingChange::ActivityPanelWidth(width));
            }
        }
    }

    fn send_ratio(&self, tab: TabId, sep: &Separator, ratio: f32) {
        self.send(ClientMsg::SetRatio {
            tab,
            a: sep.a,
            b: sep.b,
            ratio,
        });
    }

    /// Records a dragged ratio and applies it to the active tab right away.
    pub(super) fn set_ratio(&mut self, sep: &Separator, ratio: f32) {
        self.mirror.set_ratio(sep, ratio);
    }

    /// Applies a ratio to the active tab and tells the server at once (a
    /// keyboard step, unlike a drag, is complete on its own).
    pub(super) fn commit_ratio(&mut self, sep: &Separator, ratio: f32) {
        self.set_ratio(sep, ratio);
        if let Some(tab) = self.active_tab_id() {
            self.send_ratio(tab, sep, ratio);
        }
    }

    /// Whether `pos` is on an open activity panel's drag handle.
    fn on_panel_edge(&self, pos: Pos2) -> bool {
        if self.mirror.scratch_rect().is_some_and(|r| r.contains(pos)) {
            return false;
        }
        let side = self.settings.activity_panel.side;
        self.mirror
            .panels()
            .iter()
            .any(|(_, rect)| panel_edge(*rect, side).contains(pos))
    }

    /// Starts dragging the activity panel edge under `pos`, if any.
    pub(super) fn start_panel_drag(&mut self, pos: Pos2) -> bool {
        if self.mirror.scratch_rect().is_some_and(|r| r.contains(pos)) {
            return false;
        }
        let side = self.settings.activity_panel.side;
        let Some(term) = self
            .mirror
            .panels()
            .iter()
            .find(|(_, rect)| panel_edge(*rect, side).contains(pos))
            .map(|(t, _)| *t)
        else {
            return false;
        };
        self.pointer
            .start_panel_drag(term, self.settings.activity_panel.width_px);
        true
    }

    /// Follows a panel drag: the width changes live, the layout with it.
    /// Returns whether a drag is in progress.
    pub(super) fn drag_panel(&mut self, pos: Pos2) -> bool {
        let Some(drag) = self.pointer.panel_drag() else {
            return false;
        };
        let outer = self.mirror.pane(drag.term).map(|p| p.outer);
        let panel = self
            .mirror
            .panels()
            .iter()
            .find(|(t, _)| *t == drag.term)
            .map(|(_, rect)| *rect);
        let (Some(outer), Some(panel)) = (outer, panel) else {
            // The terminal or its panel left the layout: the drag is over
            // (the one owner check ends it and saves a changed width).
            self.end_orphaned_drags();
            return false;
        };
        let ap = &mut self.settings.activity_panel;
        let width = panel_width_at(
            outer.union(panel),
            ap.side,
            pos.x,
            min_grid_width(self.cell_px.0, self.ppp),
            ap.width_px,
        );
        if (width - ap.width_px).abs() > f32::EPSILON {
            ap.width_px = width;
            self.mirror.invalidate_layout();
        }
        true
    }

    /// The resize cursor over (or while dragging) a separator or the scratch
    /// terminal's bottom edge.
    pub(super) fn resize_cursor(&self, hover: Option<Pos2>, layer: LayerId) {
        let hover = hover.filter(|p| self.on_panes(*p, layer));
        if self.pointer.edge_drag().is_some() || hover.is_some_and(|p| self.on_scratch_edge(p)) {
            self.ctx.set_cursor_icon(CursorIcon::ResizeVertical);
            return;
        }
        if self.pointer.panel_drag().is_some() || hover.is_some_and(|p| self.on_panel_edge(p)) {
            self.ctx.set_cursor_icon(CursorIcon::ResizeHorizontal);
            return;
        }
        let sep = self
            .pointer
            .sep_drag()
            .map(|d| d.sep)
            .or_else(|| hover.and_then(|p| self.separator_at(p)));
        if let Some(sep) = sep {
            self.ctx.set_cursor_icon(match sep.dir {
                jetty_core::SplitDir::Right => CursorIcon::ResizeHorizontal,
                jetty_core::SplitDir::Down => CursorIcon::ResizeVertical,
            });
        }
    }
}
