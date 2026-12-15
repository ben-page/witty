//! The link worker's jobs that panic: answered, the lane stopped, the jobs behind it answered as not run.

use super::launch::{OpenRecorder, a_launch, launch_job};
use super::relaunch::{RelaunchRecorder, a_relaunch, relaunch_failed, relaunch_job};
use super::screenshot::{SaveRecorder, save_job};
use super::threads::{launched, opened_ok};
use super::*;

// A job that panics (#542).

/// The answer a job that panicked with the one-line `message` gets.
pub(super) fn panicked(message: &str) -> String {
    format!("an internal error stopped it ({message})")
}

/// The answer a job gets when no worker runs it.
pub(super) const NOT_RUNNING: &str = "Jetty's link worker is not running";

/// A desktop whose `open_url` waits for the test's word (one per call), then panics naming the address.
pub(super) struct PanicsOnOpen {
    pub(super) gate: Receiver<()>,
    pub(super) opened: std::sync::Mutex<Vec<String>>,
}

impl Desktop for PanicsOnOpen {
    fn open_url(&self, url: &str, _failed: OnOpenerFailure) -> io::Result<()> {
        self.opened
            .lock()
            .expect("opened lock")
            .push(url.to_owned());
        let _ = self.gate.recv_timeout(Duration::from_secs(10));
        panic!("cannot open {url}");
    }

    fn open_path(&self, _path: &std::path::Path, _failed: OnOpenerFailure) -> io::Result<()> {
        Ok(())
    }

    fn spawn_detached(&self, _argv: &[String], _failed: OnOpenerFailure) -> io::Result<()> {
        Ok(())
    }

    fn default_app(&self, _mime: &str) -> Option<DesktopApp> {
        None
    }

    fn file_type(&self, _path: &std::path::Path) -> Option<String> {
        None
    }
}

pub(super) fn open_url_job(url: &str) -> Job {
    Job::Open {
        open: Open::Url(url.into()),
        origin: Origin::Link,
    }
}

pub(super) fn open_url_failed(url: &str, error: &str) -> Reply {
    Reply::Opened {
        open: Open::Url(url.into()),
        origin: Origin::Link,
        result: Err(OpenFailure::Failed(error.into())),
    }
}

#[test]
fn a_job_that_panics_on_the_thread_is_answered_and_the_worker_stops() {
    let (gate_tx, gate) = unbounded();
    let desktop = Arc::new(PanicsOnOpen {
        gate,
        opened: std::sync::Mutex::default(),
    });
    let mut worker = LinkWorker::spawn(FakeFiles::with(&[]), desktop.clone(), false, || {});
    // The first open holds the thread at the gate, so the second is queued behind it when it panics.
    worker.send(open_url_job("https://a.example/"));
    worker.send(open_url_job("https://b.example/"));
    gate_tx.send(()).expect("the gate");
    let wait = Duration::from_secs(10);
    assert_eq!(
        worker.recv_timeout(wait),
        Some(open_url_failed(
            "https://a.example/",
            &panicked("cannot open https://a.example/")
        )),
        "the job that panicked is answered with the panic"
    );
    assert_eq!(
        worker.recv_timeout(wait),
        Some(open_url_failed("https://b.example/", NOT_RUNNING)),
        "the job queued behind it is answered as not run"
    );
    worker.send(open_url_job("https://c.example/"));
    assert_eq!(
        worker.recv_timeout(wait),
        Some(open_url_failed("https://c.example/", NOT_RUNNING)),
        "the worker is off"
    );
    assert_eq!(
        *desktop.opened.lock().expect("opened lock"),
        ["https://a.example/"],
        "only the first reached the desktop"
    );
}

/// A launch whose window opener panics with `message`.
pub(super) fn panicking_launch_job(message: &'static str) -> Job {
    Job::Launch {
        open: WindowOpener(Arc::new(move |_: WindowLaunch| -> io::Result<()> {
            panic!("{message}")
        })),
        launch: a_launch(),
    }
}

#[test]
fn a_launch_that_panics_on_the_thread_is_answered_and_the_next_is_not_run() {
    let mut worker = LinkWorker::spawn(
        FakeFiles::with(&[]),
        Arc::new(FakeDesktop::default()),
        false,
        || {},
    );
    worker.send(panicking_launch_job("no fork"));
    let wait = Duration::from_secs(10);
    assert_eq!(
        worker.recv_timeout(wait),
        Some(Reply::Launched {
            shows: a_launch().target,
            result: Err(panicked("no fork")),
        })
    );
    let open = OpenRecorder::working();
    worker.send(launch_job(&open));
    assert_eq!(
        worker.recv_timeout(wait),
        Some(Reply::Launched {
            shows: a_launch().target,
            result: Err(NOT_RUNNING.into()),
        })
    );
    assert!(open.calls().is_empty(), "the next launch never ran");
}

#[test]
fn a_panic_with_no_text_is_still_answered_inline() {
    let mut worker = LinkWorker::inline(FakeFiles::with(&[]), Arc::new(FakeDesktop::default()));
    worker.send(Job::Launch {
        open: WindowOpener(Arc::new(|_: WindowLaunch| -> io::Result<()> {
            std::panic::panic_any(7_u8)
        })),
        launch: a_launch(),
    });
    assert_eq!(
        worker.try_recv(),
        Some(Reply::Launched {
            shows: a_launch().target,
            result: Err("an internal error stopped it".into()),
        })
    );
    let open = OpenRecorder::working();
    worker.send(launch_job(&open));
    assert_eq!(
        worker.try_recv(),
        Some(Reply::Launched {
            shows: a_launch().target,
            result: Err(NOT_RUNNING.into()),
        }),
        "the launch lane is off"
    );
    assert!(open.calls().is_empty(), "the launch never ran");
}

/// A file reader that panics.
pub(super) struct PanickingFiles;

impl FileReader for PanickingFiles {
    fn facts(
        &self,
        path: &std::path::Path,
    ) -> Result<Option<FileFacts>, jetty_preview::PreviewError> {
        panic!("cannot read {}", path.display());
    }

    fn head(
        &self,
        path: &std::path::Path,
    ) -> Result<Option<jetty_preview::FileHead>, jetty_preview::PreviewError> {
        panic!("cannot read {}", path.display());
    }
}

#[test]
fn a_file_check_that_panics_needs_no_answer_and_stops_its_lane() {
    let mut worker = LinkWorker::inline(Arc::new(PanickingFiles), Arc::new(FakeDesktop::default()));
    worker.send(facts_job("/a.txt"));
    assert_eq!(worker.try_recv(), None, "a file check needs no answer");
    let save = SaveRecorder::working();
    worker.send(save_job(&save));
    assert_eq!(
        worker.try_recv(),
        Some(Reply::ScreenshotSaved {
            result: Err(NOT_RUNNING.into()),
        }),
        "the links lane is off"
    );
    worker.send(open_url_job("https://a.example/"));
    assert_eq!(
        worker.try_recv(),
        Some(opened_ok(Open::Url("https://a.example/".into()))),
        "the open lane carries on"
    );
}

/// A desktop whose login shell query waits for the test's word, then panics.
struct PanicsOnLoginShell {
    gate: Receiver<()>,
}

impl Desktop for PanicsOnLoginShell {
    fn open_url(&self, _url: &str, _failed: OnOpenerFailure) -> io::Result<()> {
        Ok(())
    }

    fn open_path(&self, _path: &std::path::Path, _failed: OnOpenerFailure) -> io::Result<()> {
        Ok(())
    }

    fn spawn_detached(&self, _argv: &[String], _failed: OnOpenerFailure) -> io::Result<()> {
        Ok(())
    }

    fn default_app(&self, _mime: &str) -> Option<DesktopApp> {
        None
    }

    fn file_type(&self, _path: &std::path::Path) -> Option<String> {
        None
    }

    fn login_shell_editor(&self) -> Option<ShellEditor> {
        let _ = self.gate.recv_timeout(Duration::from_secs(10));
        panic!("no shell");
    }
}

#[test]
fn a_login_shell_query_that_panics_answers_the_jobs_queued_behind_it() {
    let (gate_tx, gate) = unbounded();
    let mut worker = LinkWorker::spawn(
        FakeFiles::with(&[]),
        Arc::new(PanicsOnLoginShell { gate }),
        true,
        || {},
    );
    let save = SaveRecorder::working();
    let wait = Duration::from_secs(10);
    worker.send(open_url_job("https://a.example/"));
    assert_eq!(
        worker.recv_timeout(wait),
        Some(opened_ok(Open::Url("https://a.example/".into()))),
        "an open does not wait for the query"
    );
    // Queued behind the query, which holds the links thread until the gate opens.
    worker.send(facts_job("/a.txt"));
    worker.send(save_job(&save));
    gate_tx.send(()).expect("the gate");
    assert_eq!(
        worker.recv_timeout(wait),
        Some(Reply::ScreenshotSaved {
            result: Err(NOT_RUNNING.into()),
        }),
        "the file check needs no answer; the save gets its own"
    );
    worker.send(save_job(&save));
    assert_eq!(
        worker.recv_timeout(wait),
        Some(Reply::ScreenshotSaved {
            result: Err(NOT_RUNNING.into()),
        }),
        "the links thread is off"
    );
    worker.send(open_url_job("https://b.example/"));
    assert_eq!(
        worker.recv_timeout(wait),
        Some(opened_ok(Open::Url("https://b.example/".into()))),
        "the open thread carries on"
    );
    let open = OpenRecorder::working();
    worker.send(launch_job(&open));
    assert_eq!(
        worker.recv_timeout(wait),
        Some(launched()),
        "the launch thread carries on"
    );
    assert!(save.calls().is_empty(), "the save never ran");
}

/// What a launch whose opener panics with `message` is answered with (inline).
fn launch_panic_answer(message: String) -> Option<Reply> {
    let mut worker = LinkWorker::inline(FakeFiles::with(&[]), Arc::new(FakeDesktop::default()));
    worker.send(Job::Launch {
        open: WindowOpener(Arc::new(move |_: WindowLaunch| -> io::Result<()> {
            panic!("{message}")
        })),
        launch: a_launch(),
    });
    worker.try_recv()
}

pub(super) fn launch_failed(error: String) -> Reply {
    Reply::Launched {
        shows: a_launch().target,
        result: Err(error),
    }
}

#[test]
fn a_long_panic_message_is_cut_at_a_character() {
    // 2-byte characters: a cut by bytes past the 120th would split one.
    let long = "é".repeat(200);
    assert_eq!(
        launch_panic_answer(long),
        Some(launch_failed(format!(
            "an internal error stopped it ({}…)",
            "é".repeat(120)
        )))
    );
    let fits = "é".repeat(120);
    assert_eq!(
        launch_panic_answer(fits.clone()),
        Some(launch_failed(panicked(&fits))),
        "120 characters fit uncut"
    );
}

#[test]
fn a_panic_message_of_several_lines_keeps_its_first() {
    assert_eq!(
        launch_panic_answer("assertion `left == right` failed\n  left: 1\n right: 2".into()),
        Some(launch_failed(
            "an internal error stopped it (assertion `left == right` failed…)".into()
        ))
    );
}

/// An upgrade port whose relaunch panics.
struct PanicsOnRelaunch;

impl crate::upgrade::UpgradePort for PanicsOnRelaunch {
    fn servers(&self) -> Vec<crate::upgrade::ServerSeen> {
        Vec::new()
    }

    fn take_over(&self) -> crate::upgrade::TakeOver {
        crate::upgrade::TakeOver::Failed("not in this test".into())
    }

    fn held_terminals(&self, _pid: u32) -> Vec<String> {
        Vec::new()
    }

    fn relaunch(&self, _relaunch: Relaunch) -> io::Error {
        panic!("no exec");
    }
}

#[test]
fn a_relaunch_that_panics_is_answered_with_its_ticket() {
    let mut worker = LinkWorker::inline(FakeFiles::with(&[]), Arc::new(FakeDesktop::default()));
    let ticket = RelaunchTicket::default();
    worker.send(Job::Relaunch {
        port: UpgradeHandle(Arc::new(PanicsOnRelaunch)),
        relaunch: Box::new(a_relaunch()),
        ticket: ticket.clone(),
    });
    assert_eq!(
        worker.try_recv(),
        Some(relaunch_failed(&ticket, &panicked("no exec")))
    );
    let port = RelaunchRecorder::default();
    worker.send(relaunch_job(&port, &ticket));
    assert_eq!(
        worker.try_recv(),
        Some(relaunch_failed(&ticket, NOT_RUNNING)),
        "the launch lane is off"
    );
    assert!(port.calls().is_empty(), "the next relaunch never ran");
}

#[test]
fn a_held_worker_answers_the_jobs_it_holds_after_a_panic() {
    let (mut worker, held) =
        LinkWorker::held(FakeFiles::with(&[]), Arc::new(FakeDesktop::default()));
    let open = OpenRecorder::working();
    worker.send(panicking_launch_job("no fork"));
    worker.send(open_url_job("https://a.example/"));
    worker.send(facts_job("/a.txt"));
    worker.send(launch_job(&open));
    assert!(held.run_next(), "the launch ran, and panicked");
    let replies: Vec<_> = std::iter::from_fn(|| worker.try_recv()).collect();
    assert_eq!(
        replies,
        [
            launch_failed(panicked("no fork")),
            open_url_failed("https://a.example/", NOT_RUNNING),
            launch_failed(NOT_RUNNING.into()),
        ],
        "the job that panicked, then each held job that needs an answer, as not run"
    );
    assert!(!held.run_next(), "nothing is left to run");
    worker.send(open_url_job("https://b.example/"));
    assert_eq!(
        worker.try_recv(),
        Some(open_url_failed("https://b.example/", NOT_RUNNING)),
        "later jobs are given back"
    );
    assert!(open.calls().is_empty(), "the held launch never ran");
}
