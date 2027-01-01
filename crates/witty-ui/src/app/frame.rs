//! The window's two frame functions: [`ClientApp::logic_frame`] (every
//! pass, a hidden window's too) and [`ClientApp::ui_frame`] (a drawn pass,
//! after it). eframe's `logic` and `ui` call them, and so does the tests'
//! one frame entry (`test_support`), so a test runs the window's own order.

use std::time::Instant;

use super::ClientApp;
use crate::conn::ConnState;

impl ClientApp {
    /// One pass of the window's logic at `now` (the frame's time, read once
    /// by its caller), in its order: the window session, the server connection, the
    /// server's messages, the link worker's replies, a `Raise`, the window
    /// focus and settings work, whether the window is in use, the tokens and
    /// launches, a dropped tab and the raise after it, the title, then the closes.
    pub(super) fn logic_frame(
        &mut self,
        ctx: &egui::Context,
        frame: &mut eframe::Frame,
        now: Instant,
    ) {
        self.pump_window_session(frame);
        self.poll_server();
        // Here rather than in `ui`: eframe calls only `logic` while the
        // window is hidden, and the reader thread keeps delivering.
        self.drain();
        self.poll_upgrade();
        self.drain_link_worker();
        self.poll_image_copy();
        self.carry_out_raise(frame, now);
        self.frame_free_logic(ctx, now);
        self.note_in_use();
        self.reveal_tokens(frame, now);
        self.expire_clipboard();
        self.drop_stale_paste(now);
        self.launch_windows(frame, now);
        self.claim_dropped_tab();
        self.carry_out_self_raise(frame, now);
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
        // After an aborted upgrade, closing the window ends its terminals: it asks first (ADR-0037).
        let closing = ctx.input(|i| i.viewport().close_requested());
        let after_abort = closing
            && self.upgrade.aborted()
            && self.conn_state() == Some(ConnState::Ready)
            && self.mirror.workspace().is_some();
        let deferred = after_abort || closing && self.guard_window_close();
        if deferred {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if after_abort && !self.dialog.is_open() {
                self.ask_close_after_abort();
            }
        }
        // Here rather than in `ui`: a hidden window closes too.
        self.device_loss.close_if_lost(ctx);
        if self.shot.pending() {
            // A screenshot run must draw even if the window is not on screen
            // (eframe skips the ui of hidden windows).
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
        }
        if !deferred {
            self.close_session_if_closing(ctx, frame);
        }
    }

    /// One drawn pass at `now` (as [`Self::logic_frame`]'s), after it: the keys, the chrome,
    /// the panes, the dialogs, the terminal focus report, the toasts, then
    /// the frame's acknowledgements. The panes' renderer steps run only when
    /// `frame` has a render state.
    pub(super) fn ui_frame(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame, now: Instant) {
        // The real clock: `frame_done` measures how long this frame took.
        let frame_start = Instant::now();
        self.graphics.begin(&self.ctx);
        if self.conn_state() == Some(ConnState::Ready) {
            self.pace();
        }
        self.run_debug_actions();
        // Never waits: the provider arrives when its scan is done.
        self.system_fonts.install_when_ready(&self.ctx);
        super::ui_font::follow_size(&self.ctx, self.settings.get().ui_font_size_px);
        self.ui_font.update(
            &self.ctx,
            self.settings.get().ui_font.as_deref(),
            frame.wgpu_render_state(),
        );
        self.set_handed_text();
        // Before the key pass, which can end the cover (Escape closes the
        // Overview): the activity outputs read it when they draw (#579).
        let covered = super::pointer::covers_panes(self.input_owner());
        self.activity_outputs.note_covered_at_start(covered);
        // While the server hands its terminals over, the overlay takes every key and click: none is routed.
        if self.upgrade.holds_input() {
            self.events.clear();
        } else {
            self.handle_keys();
        }
        // After the fonts are installed, which can clear egui's atlas in this very pass.
        crate::kept_text::begin_frame(&self.ctx);
        self.sync_title_bar(frame.winit_window());
        self.chrome(ui);
        self.central(ui, frame.wgpu_render_state());
        self.dialogs();
        self.sync_message_feed();
        self.draw_upgrade_overlay();
        self.send_focus_reports();
        self.draw_toasts(frame_start);
        // A token for a reveal clicked or keyed in this frame is asked for now.
        self.reveal_tokens(frame, now);
        // After everything is drawn: a kept text not drawn by now is dropped.
        crate::kept_text::end_frame(&self.ctx);
        self.note_copies();
        self.frame_done(frame_start);
        self.maybe_screenshot();
        if self.frame_trace.on() {
            self.trace_frame_end();
        }
    }
}
