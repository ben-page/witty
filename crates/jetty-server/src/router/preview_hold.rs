//! Who holds a previewed terminal's size.
//!
//! A preview's resize of a terminal outside its window's workspace makes that
//! window the terminal's size holder; the latest such resize wins. The hold
//! ends when the holder releases it (`ReleasePreviewSize`), its preview moves
//! away, or it leaves; the window then showing the terminal, if another, gets
//! `SizeReleased` and sends its own size again. The server keeps no sizes, and
//! the owning window's own resizes apply as before.

use std::collections::HashMap;

use jetty_core::{TerminalId, WindowId};
use jetty_protocol::ServerMsg;

use super::Router;

/// For each terminal a preview resized, the window whose preview resize was
/// applied last. No sizes are kept.
#[derive(Default)]
pub(super) struct PreviewHolds {
    holder: HashMap<TerminalId, WindowId>,
}

impl PreviewHolds {
    /// Whether window `w` holds terminal `t`'s size.
    pub(super) fn held_by(&self, t: TerminalId, w: WindowId) -> bool {
        self.holder.get(&t) == Some(&w)
    }

    /// The terminals whose size window `w` holds.
    fn of(&self, w: WindowId) -> Vec<TerminalId> {
        self.holder
            .iter()
            .filter(|(_, h)| **h == w)
            .map(|(t, _)| *t)
            .collect()
    }
}

impl Router {
    /// Connection `w`'s preview resized terminal `t`, which its window's
    /// workspace does not hold: `w` holds `t`'s size from now on, in place of
    /// any earlier holder.
    pub(super) fn hold_preview_size(&mut self, w: WindowId, t: TerminalId) {
        self.preview_holds.holder.insert(t, w);
    }

    /// Ends connection `w`'s hold on terminal `t`'s size; nothing when another
    /// connection (or none) holds it. The window whose workspace holds `t` now,
    /// if there is one and it is not `w`, is told so and sends its own size
    /// again. Queued without blocking (ADR-0011).
    pub(super) fn end_preview_hold(&mut self, w: WindowId, t: TerminalId) {
        if !self.preview_holds.held_by(t, w) {
            return;
        }
        self.preview_holds.holder.remove(&t);
        if let Some(owner) = self.connections.holder_of(t).filter(|o| *o != w) {
            self.connections
                .send(owner, ServerMsg::SizeReleased { term: t.into() });
        }
    }

    /// Connection `w` left: every hold it has ends.
    pub(super) fn end_preview_holds_of(&mut self, w: WindowId) {
        for t in self.preview_holds.of(w) {
            self.end_preview_hold(w, t);
        }
    }

    /// Terminal `t` ended: no connection previews it or holds its size any
    /// more. Its hold is dropped first, so nobody is told about a terminal
    /// that is gone.
    pub(super) fn forget_previews(&mut self, t: TerminalId) {
        self.preview_holds.holder.remove(&t);
        let previewing: Vec<WindowId> = self
            .connections
            .iter()
            .filter(|(_, c)| c.preview() == Some(t))
            .map(|(w, _)| w)
            .collect();
        for w in previewing {
            self.set_preview(w, None);
        }
    }
}
