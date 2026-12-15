//! The link worker's screenshot saves: through the saver, with no worker, and on the links thread.

use super::*;

/// A screenshot saver that fails with `error` (or saves, with `None`), recording each image and the name of the
/// thread it ran on.
#[derive(Clone)]
pub(super) struct SaveRecorder {
    calls: Calls<egui::ColorImage>,
    error: Option<&'static str>,
}

impl SaveRecorder {
    pub(super) fn failing(error: &'static str) -> Self {
        Self {
            calls: Arc::default(),
            error: Some(error),
        }
    }

    pub(super) fn working() -> Self {
        Self {
            calls: Arc::default(),
            error: None,
        }
    }

    fn saver(&self) -> ScreenshotSaver {
        let me = self.clone();
        ScreenshotSaver(Arc::new(move |img: &egui::ColorImage| {
            me.calls.lock().expect("save calls lock").push((
                std::thread::current().name().map(str::to_owned),
                img.clone(),
            ));
            me.error.map_or(Ok(()), |e| Err(io::Error::other(e)))
        }))
    }

    pub(super) fn calls(&self) -> Vec<(Option<String>, egui::ColorImage)> {
        self.calls.lock().expect("save calls lock").clone()
    }
}

fn an_image() -> egui::ColorImage {
    egui::ColorImage::new([2, 1], vec![egui::Color32::RED, egui::Color32::BLUE])
}

pub(super) fn save_job(save: &SaveRecorder) -> Job {
    Job::SaveScreenshot {
        save: save.saver(),
        image: Arc::new(an_image()),
    }
}

#[test]
fn a_screenshot_save_runs_through_the_port_and_answers_its_outcome() {
    let mut core = WorkerCore::new(
        FakeFiles::with(&[]),
        Arc::new(FakeDesktop::default()),
        false,
    );
    let failing = SaveRecorder::failing("disk full");
    assert_eq!(
        core.run(save_job(&failing), Instant::now()),
        Reply::ScreenshotSaved {
            result: Err("disk full".into()),
        }
    );
    let saved: Vec<_> = failing.calls().into_iter().map(|(_, i)| i).collect();
    assert_eq!(saved, [an_image()], "once, with the image");
    let working = SaveRecorder::working();
    assert_eq!(
        core.run(save_job(&working), Instant::now()),
        Reply::ScreenshotSaved { result: Ok(()) }
    );
    assert_eq!(working.calls().len(), 1);
}

#[test]
fn a_screenshot_save_with_no_worker_fails_at_once() {
    let save = SaveRecorder::working();
    let not_running = Some(Reply::ScreenshotSaved {
        result: Err("Jetty's link worker is not running".into()),
    });
    let mut off = LinkWorker::off();
    off.send(save_job(&save));
    assert_eq!(off.try_recv(), not_running);
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut gives_back = giving_back(&calls);
    gives_back.send(save_job(&save));
    assert_eq!(gives_back.try_recv(), not_running);
    assert!(save.calls().is_empty(), "the port is never called");
}

#[test]
fn the_thread_runs_a_screenshot_save_off_the_callers_thread() {
    let save = SaveRecorder::working();
    let (woke_tx, woke) = unbounded();
    let mut worker = LinkWorker::spawn(
        FakeFiles::with(&[]),
        Arc::new(FakeDesktop::default()),
        false,
        move || {
            let _ = woke_tx.send(());
        },
    );
    worker.send(save_job(&save));
    woke.recv_timeout(Duration::from_secs(10))
        .expect("the worker woke the window");
    assert_eq!(
        worker.try_recv(),
        Some(Reply::ScreenshotSaved { result: Ok(()) })
    );
    let calls = save.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].0.as_deref(),
        Some("jetty-links"),
        "the save ran on the worker's `jetty-links` thread"
    );
}
