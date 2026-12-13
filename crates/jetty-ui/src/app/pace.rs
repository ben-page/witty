//! Pacing and the latency trace: `Pace` when the display's refresh rate is first known or changes, `FrameDone` for
//! every update a drawn frame applied, and the trace of a frame's end.

use std::time::Instant;

use jetty_protocol::ClientMsg;

use super::ClientApp;
use crate::latency::FrameStamps;

/// Refresh rate assumed when the monitor does not report one.
const DEFAULT_HZ: f32 = 60.0;

impl ClientApp {
    /// A new connection has heard no `Pace`: the next one is sent even for the same refresh rate.
    pub(super) fn forget_sent_hz(&mut self) {
        self.sent_hz = None;
    }

    /// Sends `Pace` when the display's refresh rate is first known or changes.
    pub(super) fn pace(&mut self) {
        // Under an upgrade's overlay the window sends nothing but `Detach`: the rate is held, so it is not lost, and
        // sent once the upgrade aborts (the window is relaunched else).
        if self.upgrade.holds_input() {
            return;
        }
        let hz = self
            .ctx
            .input(|i| i.viewport().monitor_refresh_rate)
            .filter(|hz| hz.is_finite() && *hz > 0.0)
            .unwrap_or(DEFAULT_HZ);
        if self.sent_hz != Some(hz) {
            self.sent_hz = Some(hz);
            self.send(ClientMsg::Pace { refresh_hz: hz });
        }
    }

    /// Acknowledges every update applied since the last drawn frame. Called
    /// only from `ui`, after drawing: while the window is hidden nothing is
    /// acknowledged, so the server stops pushing once its credit runs out.
    /// With the latency trace on, it also logs each update's arrival and
    /// this frame, and keeps the `seq`s for this frame's paint stamp, which
    /// the next frame's end logs (see [`crate::latency`]).
    /// Under an upgrade's overlay nothing is acknowledged: the window sends nothing but `Detach` then, so it holds
    /// the acks rather than lose them (the server's pacer would wait on them for good), and sends them once the
    /// upgrade aborts.
    pub(super) fn frame_done(&mut self, frame_start: Instant) {
        if self.seqs.is_empty() || self.upgrade.holds_input() {
            return;
        }
        let draw_ms = frame_start.elapsed().as_secs_f32() * 1000.0;
        if self.trace.on() {
            trace_drawn(&self.trace, &self.seqs);
        }
        if self.frame_trace.on() {
            self.frame_trace.drawn(&self.seqs);
            // The next frame logs this one's paint: make sure it comes, even
            // on an idle screen.
            self.ctx.request_repaint();
        }
        // Taken because `send` needs `&mut self`; put back empty, so the next
        // frame's pushes reuse its allocation.
        let mut seqs = std::mem::take(&mut self.seqs);
        for &seq in &seqs {
            self.send(ClientMsg::FrameDone { seq, draw_ms });
        }
        seqs.clear();
        self.seqs = seqs;
    }

    /// The latency trace at the end of a frame, after its work and before
    /// its paint: logs this frame's `key_in`, if its input held a key, then
    /// `painted` for each update the last frame applied, with that frame's
    /// paint stamp (see [`crate::latency`]). Called only when the trace is on.
    pub(super) fn trace_frame_end(&mut self) {
        if let Some(key_in) = self.frame_trace.take_key_in() {
            tracing::info!(target: "jetty_latency", key_in, "key in");
        }
        self.frame_trace
            .frame_end(self.paint_stamp.take(), |seq, painted| {
                tracing::info!(target: "jetty_latency", seq, painted, "update painted");
            });
    }
}

/// Logs, once per `seq`, when each of `seqs` arrived and that the frame
/// that applied it was drawn now (see [`crate::latency`]).
fn trace_drawn(trace: &FrameStamps, seqs: &[u64]) {
    let drawn = jetty_platform::monotonic_ns();
    for &seq in seqs {
        if let Some(received) = trace.drawn(seq) {
            tracing::info!(target: "jetty_latency", seq, received, drawn, "update drawn");
        }
    }
}
