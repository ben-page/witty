//! The drop-down scratch terminal in the window: which terminal the keyboard
//! drives, giving it on a click, drawing (an opaque fill, the grid, the bottom edge),
//! dragging the bottom edge to resize it, saving the new height
//! (`client_state`), and promoting the scratch terminal or a split pane to a
//! tab. Its place in the pane geometry is [`crate::mirror`]'s.

use egui::{CornerRadius, Pos2, Rect, Stroke, Ui, pos2};
use witty_core::{ClientState, ClientStateStore, NewerOnce};
use witty_protocol::{ClientMsg, ScratchView, TerminalId, WorkspaceView};
use witty_render::{TermCallback, ViewKey};

use super::ClientApp;
use crate::chrome::{EDGE_W, color32};
use crate::command::alone_in_tab;
use crate::mirror::{PaneRect, shows_in_tab};
use crate::scratch::{fraction_at, key_target};

/// Height of the bottom edge that resizes the scratch terminal, in points.
const EDGE: f32 = 4.0;

/// The bottom edge band of the scratch terminal's rect.
fn edge_rect(scratch: Rect) -> Rect {
    Rect::from_min_max(pos2(scratch.min.x, scratch.max.y - EDGE), scratch.max)
}

/// Whether a selection in `sel_term` survives the new view `ws`: while a tab
/// shows the terminal, or it is the shown scratch terminal. False when
/// `sel_term` is the scratch terminal and the scratch is hidden or gone, so a
/// hidden scratch terminal's selection cannot be copied.
pub(super) fn selection_survives_scratch(sel_term: TerminalId, ws: &WorkspaceView) -> bool {
    let shown_scratch = ws
        .scratch
        .as_ref()
        .is_some_and(|s| s.shown && s.term == sel_term);
    shown_scratch || shows_in_tab(ws, sel_term)
}

/// Saves `state`; a refusal is logged, the first one to a newer file at `warn`, later ones at `debug`.
pub(super) fn save_logged(store: &dyn ClientStateStore, newer: &NewerOnce, state: &ClientState) {
    if let Err(e) = store.save(state) {
        if newer.is_first(&e) {
            tracing::warn!(error = %e, "could not save the client state");
        } else {
            tracing::debug!(error = %e, "could not save the client state");
        }
    }
}

impl ClientApp {
    /// Promotes the scratch terminal to a tab, if the window has one.
    pub(super) fn promote_scratch(&mut self) {
        if self.mirror.workspace().is_some_and(|w| w.scratch.is_some()) {
            self.send(ClientMsg::PromoteScratch);
        }
    }

    /// Promotes split pane `term` to a tab, unless it is the scratch terminal
    /// or alone in its tab.
    pub(super) fn promote_pane(&mut self, term: TerminalId) {
        let promotable = self.mirror.workspace().is_some_and(|w| {
            w.scratch.as_ref().is_none_or(|s| s.term != term) && !alone_in_tab(&w.tabs, term)
        });
        if promotable {
            self.mirror.restore_panes();
            self.send(ClientMsg::PromotePane { term });
        }
    }

    /// The scratch terminal, if it is shown.
    pub(super) fn shown_scratch(&self) -> Option<&ScratchView> {
        self.mirror.shown_scratch()
    }

    /// The terminal keystrokes go to: the scratch terminal while it is shown
    /// and has the keyboard, else the focused pane.
    pub(super) fn key_target(&self) -> Option<TerminalId> {
        let scratch = self.mirror.workspace().and_then(|w| w.scratch.as_ref());
        key_target(self.mirror.focused(), scratch, self.scratch.has_keyboard)
    }

    /// Whether the shown scratch terminal has the keyboard.
    pub(super) fn scratch_has_keyboard(&self) -> bool {
        self.scratch.has_keyboard && self.shown_scratch().is_some()
    }

    /// A click on `term` gives it the keyboard: the scratch terminal, or a
    /// pane (which leaves the scratch shown).
    pub(super) fn give_keyboard(&mut self, term: TerminalId) {
        if self.shown_scratch().is_some_and(|s| s.term == term) {
            self.stop_broadcast();
            self.scratch.has_keyboard = true;
        } else {
            self.scratch.has_keyboard = false;
            self.focus(term);
        }
    }

    /// After a workspace view: the scratch terminal keeps the keyboard while
    /// it is still shown, and takes it when the view just showed it
    /// (`shown_now`).
    pub(super) fn scratch_keyboard_after_view(&mut self, shown_now: bool) {
        self.scratch.has_keyboard =
            self.shown_scratch().is_some() && (self.scratch.has_keyboard || shown_now);
    }

    /// A reconnect: the scratch terminal was the old server's, so the panes
    /// get the keyboard back.
    pub(super) fn drop_scratch_keyboard(&mut self) {
        self.scratch.has_keyboard = false;
    }

    /// Whether `pos` is on the scratch terminal's bottom edge.
    pub(super) fn on_scratch_edge(&self, pos: Pos2) -> bool {
        self.mirror
            .scratch_rect()
            .is_some_and(|r| edge_rect(r).contains(pos))
    }

    /// Starts a drag of the bottom edge if `pos` is on it.
    pub(super) fn start_edge_drag(&mut self, pos: Pos2) -> bool {
        if !self.on_scratch_edge(pos) {
            return false;
        }
        self.pointer
            .start_edge_drag(self.client_state.scratch_height());
        true
    }

    /// Follows an edge drag: the height changes live. Returns whether a drag
    /// is in progress.
    pub(super) fn drag_edge(&mut self, pos: Pos2) -> bool {
        if self.pointer.edge_drag().is_none() {
            return false;
        }
        let fraction = fraction_at(self.mirror.area(), pos.y);
        if self.shown_scratch().is_some()
            && (fraction - self.client_state.scratch_height()).abs() > f32::EPSILON
        {
            self.set_scratch_height(fraction);
            self.mirror.invalidate_layout();
        }
        true
    }

    /// An edge drag that began at height `start` ended: if the height
    /// changed, saves it.
    pub(super) fn edge_drag_ended(&mut self, start: f32) {
        if (start - self.client_state.scratch_height()).abs() > f32::EPSILON {
            let height = self.client_state.scratch_height();
            self.save_client_state(move |s| s.set_scratch_height(height));
        }
    }

    /// Draws the shown scratch terminal over the panes: an opaque fill, its
    /// grid (where [`Self::drawn`] puts it, cut at its grid rect), and a line
    /// on its bottom edge (`divider`, or `highlight` while it has the
    /// keyboard).
    pub(super) fn draw_scratch(&mut self, ui: &Ui) {
        let Some(pane) = self.mirror.scratch_pane() else {
            return;
        };
        let PaneRect { term, outer, .. } = *pane;
        let painter = ui.painter();
        painter.rect_filled(
            outer,
            CornerRadius::ZERO,
            color32(self.settings.get().colors.background),
        );
        if let Some(view) = self.mirror.term(term) {
            painter
                .with_clip_rect(pane.grid)
                .add(egui_wgpu::Callback::new_paint_callback(
                    self.drawn(pane),
                    TermCallback {
                        key: ViewKey::Terminal(term),
                    },
                ));
            if let Some(layer) = &view.images {
                let grid = self.drawn(pane);
                self.graphics.paint(
                    layer,
                    &painter.with_clip_rect(pane.grid.intersect(grid)),
                    grid.min,
                    self.cell_px,
                );
            }
        }
        let line = if self.scratch.has_keyboard {
            ui.visuals().selection.bg_fill
        } else {
            self.chrome.divider
        };
        painter.hline(
            outer.x_range(),
            outer.bottom() - 0.5,
            Stroke::new(EDGE_W, line),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use witty_core::StoreError;
    use witty_protocol::{LayoutNode, TabView};

    /// Refuses every save as a newer file refuses it.
    struct NewerStore;

    impl ClientStateStore for NewerStore {
        fn load(&self) -> Result<ClientState, StoreError> {
            Ok(ClientState::default())
        }
        fn save(&self, _: &ClientState) -> Result<(), StoreError> {
            Err(StoreError::Newer {
                path: "client.json".into(),
                found: 9,
                supported: 1,
            })
        }
    }

    #[test]
    fn a_newer_store_file_is_warned_about_once() {
        #[derive(Clone, Default)]
        struct Buf(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Buf {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let buf = Buf::default();
        let sink = buf.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .with_ansi(false)
            .with_writer(move || sink.clone())
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            let newer = NewerOnce::new();
            let state = ClientState::default();
            save_logged(&NewerStore, &newer, &state);
            save_logged(&NewerStore, &newer, &state);
        });
        let log = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
        assert_eq!(log.matches("WARN").count(), 1, "{log}");
        assert_eq!(log.matches("DEBUG").count(), 1, "{log}");
    }

    fn t(n: u64) -> TerminalId {
        TerminalId::from(n)
    }

    /// One tab showing terminal 1, and scratch terminal 9 if `scratch`
    /// says whether it is shown.
    fn ws(scratch: Option<bool>) -> WorkspaceView {
        let mut ws = WorkspaceView::default();
        let mut tab = TabView::default();
        tab.layout_mut()
            .expect("terminal tab")
            .nodes
            .try_push(LayoutNode::Leaf(t(1)))
            .expect("within the cap");
        ws.tabs.try_push(tab).expect("within the cap");
        ws.scratch = scratch.map(|shown| {
            let mut s = ScratchView::default();
            s.term = t(9);
            s.shown = shown;
            s
        });
        ws
    }

    #[test]
    fn the_scratch_edge_is_the_divider_without_the_keyboard() {
        use super::super::test_support::{FrameIn, shapes, split, term, with_scratch};
        use witty_protocol::SplitDir;
        let mut app = ClientApp::for_test();
        let ws = split(SplitDir::Right, term(1), term(2));
        app.show(with_scratch(ws, term(9)));
        for has_keyboard in [false, true] {
            app.scratch.has_keyboard = has_keyboard;
            let out = app.frame(FrameIn::idle());
            let y = app.mirror.scratch_pane().expect("shown").outer.bottom() - 0.5;
            let edge: Vec<Stroke> = shapes(&out)
                .into_iter()
                .filter_map(|s| match s {
                    egui::Shape::LineSegment { points, stroke }
                        if points.iter().all(|p| (p.y - y).abs() < 0.1) =>
                    {
                        Some(*stroke)
                    }
                    _ => None,
                })
                .collect();
            let want = if has_keyboard {
                app.ctx.global_style().visuals.selection.bg_fill
            } else {
                app.chrome.divider
            };
            assert_eq!(edge, [Stroke::new(1.0, want)], "keyboard: {has_keyboard}");
        }
    }

    #[test]
    fn hidden_scratch_selection_is_dropped() {
        assert!(selection_survives_scratch(t(9), &ws(Some(true))), "shown");
        assert!(
            !selection_survives_scratch(t(9), &ws(Some(false))),
            "hidden"
        );
        assert!(!selection_survives_scratch(t(9), &ws(None)), "gone");
        // A tab's terminal keeps its selection whatever the scratch does.
        for scratch in [Some(true), Some(false), None] {
            assert!(selection_survives_scratch(t(1), &ws(scratch)));
        }
        assert!(!selection_survives_scratch(t(2), &ws(None)), "a gone pane");
    }
}
