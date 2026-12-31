//! A click on an image a program drew: it opens in the side preview, even where
//! the program reads the mouse. The press waits: a release on the same cell is
//! the click, and the pointer leaving the cell gives the press to whoever would
//! have had it (the program, or a selection, which starts with the press). A
//! press with a modifier held is never taken, so a program can still be sent one.

use std::sync::Arc;

use egui::{CursorIcon, LayerId, Modifiers, Pos2};
use witty_protocol::{ImageSource, MouseKind, TerminalId};

use super::ClientApp;
use super::graphics::{ImageView, Snapshot};
use crate::cell::Cell;
use crate::pointer::ReportedPress;

/// The primary button, as reports number it.
const PRIMARY: u8 = 0;

/// A primary press on an image, not yet a click or a drag.
#[derive(Clone, Copy, Debug)]
pub(super) struct ImagePress {
    term: TerminalId,
    cell: Cell,
    /// The program reads the mouse and has not been told of the press.
    withheld: bool,
}

impl ClientApp {
    /// The image drawn over the text of `term` at `pos`.
    fn image_source(&self, term: TerminalId, pos: Pos2) -> Option<&Arc<ImageSource>> {
        let layer = self.mirror.term(term)?.images.as_deref()?;
        let shown = self.shown_of(term)?;
        let origin = self.drawn_of(term)?.min;
        shown
            .contains(pos)
            .then(|| layer.at(pos, origin, self.cell_px, self.ppp))?
    }

    /// The image of `term` at `pos`, as it is shown now.
    pub(super) fn image_at(&self, term: TerminalId, pos: Pos2) -> Option<Snapshot> {
        let source = self.image_source(term, pos)?;
        let view = ImageView {
            view: self.mirror.term(term)?,
            scheme: &self.settings.get().colors,
            chrome: &self.chrome,
        };
        Some(self.graphics.snapshot(&view, source))
    }

    /// A primary press at `cell` of `term`. Returns whether the program must not hear of it yet.
    pub(super) fn press_image(
        &mut self,
        term: TerminalId,
        cell: Cell,
        pos: Pos2,
        mods: Modifiers,
    ) -> bool {
        if !mods.is_none() || self.image_source(term, pos).is_none() {
            return false;
        }
        let withheld = self.reports_mouse(term);
        self.image_press = Some(ImagePress {
            term,
            cell,
            withheld,
        });
        withheld
    }

    /// Forgets the press: its release will not reach the window, or another press began.
    pub(super) fn forget_image_press(&mut self) {
        self.image_press = None;
    }

    /// The pointer moved to `pos`. Off the pressed cell it is a drag, which the program gets from
    /// its start.
    pub(super) fn image_press_moved(&mut self, pos: Pos2, mods: Modifiers) {
        let Some(press) = self.image_press else {
            return;
        };
        if self.cell(press.term, pos) == Some(press.cell) {
            return;
        }
        self.image_press = None;
        if press.withheld && self.reports_mouse(press.term) {
            self.report(press.term, MouseKind::Press, PRIMARY, press.cell, mods);
            self.pointer.hold(ReportedPress {
                term: press.term,
                button: PRIMARY,
                cell: press.cell,
            });
        }
    }

    /// The primary release at `pos`, before anything else takes it: moves the press on if the
    /// release is on another cell. Returns the press if this completes a click.
    pub(super) fn take_image_click(&mut self, pos: Pos2, mods: Modifiers) -> Option<ImagePress> {
        self.image_press_moved(pos, mods);
        self.image_press.take()
    }

    /// Opens the image a completed click is on. If it went away under the button, the program
    /// gets the click it was not told of.
    pub(super) fn click_image(&mut self, press: ImagePress, pos: Pos2, mods: Modifiers) {
        // The next click here is a single one, not a double-click's word selection.
        self.pointer.forget_clicks();
        if let Some(image) = self.image_at(press.term, pos) {
            self.preview_image(press.term, image);
        } else if press.withheld && self.reports_mouse(press.term) {
            for kind in [MouseKind::Press, MouseKind::Release] {
                self.report(press.term, kind, PRIMARY, press.cell, mods);
            }
        }
    }

    /// Shows the hand over an image a click would open, unless another cursor is set.
    pub(super) fn image_cursor(&self, hover: Option<Pos2>, layer: LayerId) {
        let Some(pos) = hover else { return };
        let free = self.ctx.input(|i| {
            i.modifiers.is_none() && (!i.pointer.any_down() || self.image_press.is_some())
        });
        if free
            && self.ctx.output(|o| o.cursor_icon) == CursorIcon::Default
            && self.on_panes(pos, layer)
            && let Some((term, _)) = self.pane_at(pos)
            && self.image_source(term, pos).is_some()
        {
            self.ctx.set_cursor_icon(CursorIcon::PointingHand);
        }
    }
}

#[cfg(test)]
pub(super) mod tests;
