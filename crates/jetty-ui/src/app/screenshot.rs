//! The `--screenshot` debug option: [`ShotState`] and the frame step that takes the picture and closes the window.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::{ClientApp, Screenshot};

/// Progress of the `--screenshot` debug option.
pub(super) struct ShotState {
    /// Still to be taken.
    plan: Option<Screenshot>,
    /// Requested and not saved yet.
    in_flight: bool,
    /// Set by the screenshot callback once the image is saved.
    done: Arc<AtomicBool>,
    started: Instant,
}

impl ShotState {
    /// A screenshot to take `plan.after` from now, if any.
    pub(super) fn new(plan: Option<Screenshot>) -> Self {
        Self {
            plan,
            in_flight: false,
            done: Arc::new(AtomicBool::new(false)),
            started: Instant::now(),
        }
    }

    /// Whether a screenshot is still to be taken or saved.
    pub(super) fn pending(&self) -> bool {
        self.plan.is_some() || self.in_flight
    }
}

impl ClientApp {
    pub(super) fn maybe_screenshot(&mut self) {
        if self.shot.done.load(Ordering::Acquire) {
            self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if self.shot.in_flight {
            // The capture completes on a later frame; keep frames coming.
            self.ctx.request_repaint_after(Duration::from_millis(50));
            return;
        }
        let Some(plan) = &self.shot.plan else {
            return;
        };
        let remaining = plan.after.saturating_sub(self.shot.started.elapsed());
        if !remaining.is_zero() {
            self.ctx.request_repaint_after(remaining);
            return;
        }
        let Some(plan) = self.shot.plan.take() else {
            return;
        };
        self.shot.in_flight = true;
        let done = Arc::clone(&self.shot.done);
        self.ctx
            .send_viewport_cmd(egui::ViewportCommand::Screenshot(
                egui::ScreenshotCallback::new(move |img| {
                    (plan.save)(&img);
                    done.store(true, Ordering::Release);
                }),
            ));
        self.ctx.request_repaint_after(Duration::from_millis(50));
    }
}
