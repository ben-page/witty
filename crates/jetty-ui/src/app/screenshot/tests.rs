//! The `--screenshot` option through the window's frames: egui's callback only hands the image over, the link
//! worker saves it, and the window closes on the worker's answer. The tests complete the very callback the window
//! registered, as egui would, with no GPU.

use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::super::link_worker::{HeldJobs, LinkWorker};
use super::super::test_support::{FakeDesktop, FakeFiles, FrameIn};
use super::*;
use crate::app::{SaveScreenshot, Screenshot};

/// What a [`recording_save`] was called with.
type Saved = Arc<Mutex<Vec<egui::ColorImage>>>;

/// A save port that fails with `error` (`None`: it saves), and the images it was called with.
fn recording_save(error: Option<&'static str>) -> (SaveScreenshot, Saved) {
    let saved: Saved = Arc::default();
    let seen = Arc::clone(&saved);
    let save: SaveScreenshot = Arc::new(move |img: &egui::ColorImage| {
        seen.lock().expect("lock").push(img.clone());
        error.map_or(Ok(()), |e| Err(io::Error::other(e)))
    });
    (save, saved)
}

fn saved(saved: &Saved) -> Vec<egui::ColorImage> {
    saved.lock().expect("lock").clone()
}

fn image() -> egui::ColorImage {
    egui::ColorImage::new([2, 1], vec![egui::Color32::RED, egui::Color32::BLUE])
}

/// A test app taking a screenshot at once through `save`, its link worker held.
fn held_app(save: SaveScreenshot) -> (ClientApp, HeldJobs) {
    let mut app = ClientApp::for_test();
    let (worker, held) = LinkWorker::held(FakeFiles::with(&[]), Arc::new(FakeDesktop::default()));
    app.link_worker = worker;
    app.shot = shot(save);
    (app, held)
}

fn shot(save: SaveScreenshot) -> ShotState {
    ShotState::new(Some(Screenshot {
        after: Duration::ZERO,
        save,
    }))
}

/// The window's root viewport commands in `out`.
fn viewport_commands(out: &egui::FullOutput) -> Vec<egui::ViewportCommand> {
    out.viewport_output
        .get(&egui::ViewportId::ROOT)
        .map_or_else(Vec::new, |v| v.commands.clone())
}

fn closes(out: &egui::FullOutput) -> bool {
    viewport_commands(out).contains(&egui::ViewportCommand::Close)
}

/// The screenshot callback the frame that made `out` registered with egui.
fn callback(out: &egui::FullOutput) -> egui::ScreenshotCallback {
    viewport_commands(out)
        .into_iter()
        .find_map(|c| match c {
            egui::ViewportCommand::Screenshot(cb) => Some(cb),
            _ => None,
        })
        .expect("the frame asked egui for a screenshot")
}

#[test]
fn the_callback_only_hands_the_image_over_and_the_worker_saves_it() {
    let (save, seen) = recording_save(None);
    let (mut app, held) = held_app(save);
    let cb = callback(&app.frame(FrameIn::idle()));
    cb.complete(Arc::new(image()));
    assert_eq!(saved(&seen), [], "egui's callback saves nothing");
    let out = app.frame(FrameIn::idle());
    assert_eq!(saved(&seen), [], "nor does the window's frame");
    assert!(!closes(&out), "the window waits for the save");
    assert!(!closes(&app.frame(FrameIn::idle())), "still waiting");
    assert!(held.run_next(), "the save waits on the worker");
    assert_eq!(saved(&seen), [image()], "once, with the image");
    assert!(
        closes(&app.frame(FrameIn::idle())),
        "the next frame closes the window"
    );
    assert!(!held.run_next(), "nothing else went to the worker");
}

#[test]
fn a_failed_save_closes_the_window() {
    let (save, seen) = recording_save(Some("disk full"));
    let (mut app, held) = held_app(save);
    callback(&app.frame(FrameIn::idle())).complete(Arc::new(image()));
    assert!(!closes(&app.frame(FrameIn::idle())));
    assert_eq!(saved(&seen), [], "the save waits on the worker");
    assert!(held.run_next());
    assert_eq!(saved(&seen), [image()]);
    assert!(
        closes(&app.frame(FrameIn::idle())),
        "a failed save closes the window too"
    );
}

#[test]
fn with_the_link_worker_off_the_window_still_closes() {
    let (save, seen) = recording_save(None);
    let mut app = ClientApp::for_test();
    app.link_worker = LinkWorker::new(|_| None);
    app.shot = shot(save);
    callback(&app.frame(FrameIn::idle())).complete(Arc::new(image()));
    // This frame hands the image to the worker, which is off: the not-running answer waits for the next frame.
    assert!(
        !closes(&app.frame(FrameIn::idle())),
        "no answer has been drained yet"
    );
    assert!(
        closes(&app.frame(FrameIn::idle())),
        "the not-running answer closes the window"
    );
    assert_eq!(saved(&seen), [], "nothing saves on the window's thread");
}

#[test]
fn a_callback_egui_drops_uncalled_fails_the_screenshot_and_closes_the_window() {
    let (save, seen) = recording_save(None);
    let (mut app, held) = held_app(save);
    // egui-wgpu drops the callback without calling it when it cannot read the picture back.
    drop(callback(&app.frame(FrameIn::idle())));
    assert!(
        closes(&app.frame(FrameIn::idle())),
        "no picture will come: the window closes"
    );
    assert!(!held.run_next(), "nothing went to the worker");
    assert_eq!(saved(&seen), [], "nothing saved");
}

#[test]
fn a_save_that_panics_closes_the_window() {
    let save: SaveScreenshot =
        Arc::new(|_: &egui::ColorImage| -> io::Result<()> { panic!("no space") });
    let (mut app, held) = held_app(save);
    callback(&app.frame(FrameIn::idle())).complete(Arc::new(image()));
    assert!(
        !closes(&app.frame(FrameIn::idle())),
        "the save waits on the worker"
    );
    assert!(held.run_next(), "the save ran, and panicked");
    assert!(
        closes(&app.frame(FrameIn::idle())),
        "the panic's answer closes the window"
    );
}
