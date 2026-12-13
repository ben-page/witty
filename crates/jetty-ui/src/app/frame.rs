//! The window's two frame functions: [`ClientApp::logic_frame`] (every
//! pass, a hidden window's too) and [`ClientApp::ui_frame`] (a drawn pass,
//! after it). eframe's `logic` and `ui` call them, and so does the tests'
//! one frame entry (`test_support`), so a test runs the window's own order.

use std::time::Instant;

use super::ClientApp;
use crate::conn::ConnState;

impl ClientApp {
    /// One pass of the window's logic at `now` (the frame's time, read once
    /// by its caller), in its order: the window session, the link, the
    /// server's messages, the link worker's replies, a `Raise`, the window
    /// focus and settings work, the tokens and launches, a dropped tab, the
    /// title, then the closes.
    pub(super) fn logic_frame(
        &mut self,
        ctx: &egui::Context,
        frame: &mut eframe::Frame,
        now: Instant,
    ) {
        self.pump_window_session(frame);
        self.poll_link();
        // Here rather than in `ui`: eframe calls only `logic` while the
        // window is hidden, and the reader thread keeps delivering.
        self.drain();
        self.drain_link_worker();
        self.carry_out_raise(frame);
        self.frame_free_logic(ctx, now);
        self.reveal_tokens(frame);
        self.launch_windows(frame);
        self.claim_dropped_tab();
        self.sync_title();
        if matches!(
            self.conn_state(),
            Some(ConnState::Closed | ConnState::HandedOff)
        ) {
            // The server closed this window on purpose (last terminal ended,
            // or Quit and End Everything), or carried out this launch's
            // request in another window: nothing to detach from.
            self.life.mark_detached();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if self.life.quitting() && self.conn_state() != Some(ConnState::Ready) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        // Here rather than in `ui`: a hidden window closes too.
        self.device_loss.close_if_lost(ctx);
        if self.shot.plan.is_some() || self.shot.in_flight {
            // A screenshot run must draw even if the window is not on screen
            // (eframe skips the ui of hidden windows).
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
        }
        self.close_session_if_closing(ctx, frame);
    }

    /// One drawn pass, after [`Self::logic_frame`]: the keys, the chrome,
    /// the panes, the dialogs, the terminal focus report, the toast, then
    /// the frame's acknowledgements. The panes' renderer steps run only when
    /// `frame` has a render state.
    pub(super) fn ui_frame(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let frame_start = Instant::now();
        if self.conn_state() == Some(ConnState::Ready) {
            self.pace();
        }
        self.run_debug_actions();
        // Never waits: the provider arrives when its scan is done.
        self.system_fonts.install_when_ready(&self.ctx);
        self.handle_keys();
        self.chrome(ui);
        self.central(ui, frame.wgpu_render_state());
        self.dialogs();
        self.send_focus_reports();
        self.draw_toast();
        // A token for a reveal clicked or keyed in this frame is asked for now.
        self.reveal_tokens(frame);
        self.frame_done(frame_start);
        self.maybe_screenshot();
        if self.frame_trace.on() {
            self.trace_frame_end();
        }
    }
}
