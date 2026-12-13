//! The `--screenshot` debug option: [`ShotState`] and the frame step that takes the picture, hands it to the link
//! worker to save, and closes the window once the worker has answered. egui runs the screenshot callback on eframe's
//! thread, the UI thread (inside a later frame's `Queue::submit`), so the callback only hands the image over; the
//! save, a file and a PNG encode, runs on the link worker (`Job::SaveScreenshot`, ADR-0053). A callback egui drops
//! uncalled fails the screenshot, and the window closes too.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, TryRecvError, bounded};

use super::link_worker::{Job, ScreenshotSaver};
use super::{ClientApp, SaveScreenshot, Screenshot};

/// How often a frame comes while the picture is taken and saved.
const SHOT_POLL: Duration = Duration::from_millis(50);

/// Progress of the `--screenshot` debug option.
pub(super) struct ShotState {
    stage: Stage,
    started: Instant,
}

/// Where a screenshot is.
enum Stage {
    /// None was asked for.
    NotAsked,
    /// Still to be taken, `after` from start.
    Planned(Screenshot),
    /// Asked of egui; its callback leaves the image in `image` for the next frame (or egui drops it uncalled, which
    /// disconnects `image`).
    Taking {
        /// The save port, for the link worker.
        save: SaveScreenshot,
        /// Where egui's callback sends the image.
        image: Receiver<Arc<egui::ColorImage>>,
    },
    /// Handed to the link worker, which has not answered yet.
    Saving,
    /// The worker answered, saved or failed, or egui gave no picture: the window closes.
    Answered,
}

impl ShotState {
    /// A screenshot to take `plan.after` from now, if any.
    pub(super) fn new(plan: Option<Screenshot>) -> Self {
        Self {
            stage: plan.map_or(Stage::NotAsked, Stage::Planned),
            started: Instant::now(),
        }
    }

    /// Whether a screenshot was asked for: it is still to be taken or saved, or the window closes after it.
    pub(super) fn pending(&self) -> bool {
        !matches!(self.stage, Stage::NotAsked)
    }
}

impl ClientApp {
    /// The screenshot's step this frame: take it when due, hand the image egui gave to the link worker, keep frames
    /// coming while it is taken and saved, and close the window once the worker has answered (or at once when egui
    /// gives no picture).
    pub(super) fn maybe_screenshot(&mut self) {
        let stage = std::mem::replace(&mut self.shot.stage, Stage::NotAsked);
        self.shot.stage = match stage {
            Stage::NotAsked => Stage::NotAsked,
            Stage::Planned(plan) => {
                let remaining = plan.after.saturating_sub(self.shot.started.elapsed());
                if remaining.is_zero() {
                    self.take_screenshot(plan.save)
                } else {
                    self.ctx.request_repaint_after(remaining);
                    Stage::Planned(plan)
                }
            }
            Stage::Taking { save, image } => {
                // The capture completes on a later frame; keep frames coming.
                self.ctx.request_repaint_after(SHOT_POLL);
                match image.try_recv() {
                    Ok(image) => {
                        self.link_worker.send(Job::SaveScreenshot {
                            save: ScreenshotSaver(save),
                            image,
                        });
                        Stage::Saving
                    }
                    Err(TryRecvError::Empty) => Stage::Taking { save, image },
                    // egui dropped the callback uncalled (egui-wgpu does when it cannot read the picture back): no
                    // picture will come.
                    Err(TryRecvError::Disconnected) => {
                        tracing::error!(error = "egui gave no picture", "screenshot failed");
                        self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        Stage::Answered
                    }
                }
            }
            Stage::Saving => {
                // The worker's answer wakes the window too; this keeps a hidden window's frames coming.
                self.ctx.request_repaint_after(SHOT_POLL);
                Stage::Saving
            }
            Stage::Answered => {
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                Stage::Answered
            }
        };
    }

    /// Asks egui for the picture; its callback, run on this thread inside a later frame's paint, only hands the
    /// image over.
    fn take_screenshot(&self, save: SaveScreenshot) -> Stage {
        let (tx, image) = bounded(1);
        self.ctx
            .send_viewport_cmd(egui::ViewportCommand::Screenshot(
                egui::ScreenshotCallback::new(move |img| {
                    let _ = tx.try_send(img);
                }),
            ));
        self.ctx.request_repaint_after(SHOT_POLL);
        Stage::Taking { save, image }
    }

    /// The link worker's answer to the save: logged when it failed, and the window closes either way (the
    /// composition root's exit code tells the failure).
    pub(super) fn screenshot_saved(&mut self, result: Result<(), String>) {
        if let Err(e) = result {
            tracing::error!(error = %e, "screenshot failed");
        }
        self.shot.stage = Stage::Answered;
    }
}

#[cfg(test)]
mod tests;
