//! The link worker's threads: the answer and the wake, the launch and open lanes apart from the links lane, and a
//! lane that stops leaving the others running.

use super::launch::{OpenRecorder, a_launch, launch_job};
use super::panics::{
    NOT_RUNNING, PanickingFiles, PanicsOnOpen, open_url_failed, open_url_job, panicked,
    panicking_launch_job,
};
use super::relaunch::{RelaunchRecorder, relaunch_failed, relaunch_job};
use super::screenshot::{SaveRecorder, save_job};
use super::*;

#[test]
fn the_thread_answers_and_wakes_the_window() {
    let files = FakeFiles::with(&[("/a.txt", Some(text()))]);
    let (woke_tx, woke) = unbounded();
    let mut worker = LinkWorker::spawn(files, Arc::new(FakeDesktop::default()), false, move || {
        let _ = woke_tx.send(());
    });
    worker.send(facts_job("/a.txt"));
    woke.recv_timeout(Duration::from_secs(10))
        .expect("the worker woke the window");
    let Some(Reply::Facts { facts, .. }) = worker.try_recv() else {
        panic!("a reply is waiting once the window is woken");
    };
    assert_eq!(facts, Some(text()));
}

// Launches and relaunches run on their own thread (#539).

/// A desktop whose login shell query and `open_url` each wait for the test's word (one per call, at most 30 s), then
/// answer: no editor, and opened.
struct GatedDesktop {
    gate: Receiver<()>,
}

impl Desktop for GatedDesktop {
    fn open_url(&self, _url: &str, _failed: OnOpenerFailure) -> io::Result<()> {
        let _ = self.gate.recv_timeout(Duration::from_secs(30));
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
        let _ = self.gate.recv_timeout(Duration::from_secs(30));
        None
    }
}

pub(super) fn launched() -> Reply {
    Reply::Launched {
        shows: a_launch().target,
        result: Ok(()),
    }
}

#[test]
fn a_launch_is_not_held_behind_the_other_threads() {
    // Another thread is busy: the links thread asking the login shell at start (`true`), or the open thread opening an
    // address (`false`). The launch must not queue behind either.
    for ask_login_shell in [true, false] {
        let (gate_tx, gate) = unbounded();
        let mut worker = LinkWorker::spawn(
            FakeFiles::with(&[]),
            Arc::new(GatedDesktop { gate }),
            ask_login_shell,
            || {},
        );
        if !ask_login_shell {
            worker.send(open_url_job("https://a.example/"));
        }
        let open = OpenRecorder::working();
        worker.send(launch_job(&open));
        let wait = Duration::from_secs(10);
        assert_eq!(
            worker.recv_timeout(wait),
            Some(launched()),
            "login shell: {ask_login_shell}; the launch ran while the other thread waited"
        );
        gate_tx.send(()).expect("the gate");
        if !ask_login_shell {
            assert_eq!(
                worker.recv_timeout(wait),
                Some(Reply::Opened {
                    open: Open::Url("https://a.example/".into()),
                    origin: Origin::Link,
                    result: Ok(()),
                })
            );
        }
    }
}

#[test]
fn the_launch_thread_keeps_launches_and_relaunches_in_the_order_sent() {
    let mut worker = LinkWorker::spawn(
        FakeFiles::with(&[]),
        Arc::new(FakeDesktop::default()),
        false,
        || {},
    );
    let open = OpenRecorder::working();
    let port = RelaunchRecorder::default();
    let ticket = RelaunchTicket::default();
    let later = WindowLaunch {
        target: WindowTarget::Workspace(jetty_protocol::WorkspaceId::from(4)),
        activation_token: jetty_platform::ActivationToken::new("tok"),
    };
    worker.send(launch_job(&open));
    worker.send(relaunch_job(&port, &ticket));
    worker.send(Job::Launch {
        open: open.opener(),
        launch: later.clone(),
    });
    let wait = Duration::from_secs(10);
    let replies: Vec<_> = (0..3).map(|_| worker.recv_timeout(wait)).collect();
    assert_eq!(
        replies,
        [
            Some(launched()),
            Some(relaunch_failed(&ticket, "no exec in a test")),
            Some(Reply::Launched {
                shows: later.target.clone(),
                result: Ok(()),
            }),
        ]
    );
    let opened: Vec<_> = open.calls().into_iter().map(|(_, l)| l).collect();
    assert_eq!(opened, [a_launch(), later]);
}

#[test]
fn a_thread_that_stops_leaves_the_others_running() {
    let wait = Duration::from_secs(10);
    // The launch thread stops: opens and file checks still run, and launches are not run.
    let mut worker = LinkWorker::spawn(
        FakeFiles::with(&[("/a.txt", Some(text()))]),
        Arc::new(FakeDesktop::default()),
        false,
        || {},
    );
    worker.send(panicking_launch_job("no fork"));
    assert_eq!(
        worker.recv_timeout(wait),
        Some(Reply::Launched {
            shows: a_launch().target,
            result: Err(panicked("no fork")),
        })
    );
    worker.send(open_url_job("https://a.example/"));
    assert_eq!(
        worker.recv_timeout(wait),
        Some(opened_ok(Open::Url("https://a.example/".into()))),
        "the open thread carries on"
    );
    worker.send(facts_job("/a.txt"));
    assert!(
        matches!(worker.recv_timeout(wait), Some(Reply::Facts { .. })),
        "the links thread carries on"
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
    // The open thread stops alone: launches and file checks still run, and opens are not run.
    let (gate_tx, gate) = unbounded();
    let desktop = Arc::new(PanicsOnOpen {
        gate,
        opened: std::sync::Mutex::default(),
    });
    let mut worker = LinkWorker::spawn(
        FakeFiles::with(&[("/a.txt", Some(text()))]),
        desktop,
        false,
        || {},
    );
    worker.send(open_url_job("https://a.example/"));
    gate_tx.send(()).expect("the gate");
    assert_eq!(
        worker.recv_timeout(wait),
        Some(open_url_failed(
            "https://a.example/",
            &panicked("cannot open https://a.example/")
        ))
    );
    worker.send(launch_job(&open));
    assert_eq!(
        worker.recv_timeout(wait),
        Some(launched()),
        "the launch thread carries on"
    );
    worker.send(facts_job("/a.txt"));
    assert!(
        matches!(worker.recv_timeout(wait), Some(Reply::Facts { .. })),
        "the links thread carries on"
    );
    worker.send(open_url_job("https://b.example/"));
    assert_eq!(
        worker.recv_timeout(wait),
        Some(open_url_failed("https://b.example/", NOT_RUNNING))
    );
    // The links thread stops alone: opens and launches still run, and a screenshot save is not run.
    let mut worker = LinkWorker::spawn(
        Arc::new(PanickingFiles),
        Arc::new(FakeDesktop::default()),
        false,
        || {},
    );
    worker.send(facts_job("/a.txt"));
    let save = SaveRecorder::working();
    worker.send(save_job(&save));
    assert_eq!(
        worker.recv_timeout(wait),
        Some(Reply::ScreenshotSaved {
            result: Err(NOT_RUNNING.into()),
        }),
        "the links thread stopped"
    );
    worker.send(open_url_job("https://a.example/"));
    assert_eq!(
        worker.recv_timeout(wait),
        Some(opened_ok(Open::Url("https://a.example/".into()))),
        "the open thread carries on"
    );
    worker.send(launch_job(&open));
    assert_eq!(
        worker.recv_timeout(wait),
        Some(launched()),
        "the launch thread carries on"
    );
    assert!(save.calls().is_empty(), "the save never ran");
}

// Opens run on their own thread, apart from a stuck file check (#257).

/// A file reader whose `facts` for `/hung/x` waits for the test's word (at most 30 s), as a check on a hung mount
/// does; every other path answers from `inner`.
struct GatedFiles {
    inner: Arc<FakeFiles>,
    gate: Receiver<()>,
}

impl FileReader for GatedFiles {
    fn facts(
        &self,
        path: &std::path::Path,
    ) -> Result<Option<FileFacts>, jetty_preview::PreviewError> {
        if path == std::path::Path::new("/hung/x") {
            let _ = self.gate.recv_timeout(Duration::from_secs(30));
        }
        self.inner.facts(path)
    }

    fn head(
        &self,
        path: &std::path::Path,
    ) -> Result<Option<jetty_preview::FileHead>, jetty_preview::PreviewError> {
        self.inner.head(path)
    }
}

/// A desktop whose login shell query waits for the test's word (at most 30 s); the rest answers as a
/// [`FakeDesktop`] does.
struct StuckLoginShell {
    inner: FakeDesktop,
    gate: Receiver<()>,
}

impl Desktop for StuckLoginShell {
    fn open_url(&self, url: &str, failed: OnOpenerFailure) -> io::Result<()> {
        self.inner.open_url(url, failed)
    }

    fn open_path(&self, path: &std::path::Path, failed: OnOpenerFailure) -> io::Result<()> {
        self.inner.open_path(path, failed)
    }

    fn spawn_detached(&self, argv: &[String], failed: OnOpenerFailure) -> io::Result<()> {
        self.inner.spawn_detached(argv, failed)
    }

    fn default_app(&self, mime: &str) -> Option<DesktopApp> {
        self.inner.default_app(mime)
    }

    fn file_type(&self, path: &std::path::Path) -> Option<String> {
        self.inner.file_type(path)
    }

    fn login_shell_editor(&self) -> Option<ShellEditor> {
        let _ = self.gate.recv_timeout(Duration::from_secs(30));
        None
    }
}

/// A desktop that hands `/a.txt` to a text app, so opening it succeeds.
fn desktop_with_a_text_app() -> FakeDesktop {
    let desktop = FakeDesktop::default();
    desktop
        .file_types
        .lock()
        .expect("file types lock")
        .push(("/a.txt".into(), "text/plain".into()));
    desktop
        .apps
        .lock()
        .expect("apps lock")
        .push(("text/plain".into(), app("org.kde.kate.desktop", "Kate")));
    desktop
}

pub(super) fn opened_ok(open: Open) -> Reply {
    Reply::Opened {
        open,
        origin: Origin::Link,
        result: Ok(()),
    }
}

#[test]
fn an_open_is_not_held_behind_a_stuck_file_check() {
    let wait = Duration::from_secs(10);
    let (gate_tx, gate) = unbounded();
    let files = GatedFiles {
        inner: FakeFiles::with(&[("/hung/x", Some(text())), ("/a.txt", Some(text()))]),
        gate,
    };
    let mut worker = LinkWorker::spawn(
        Arc::new(files),
        Arc::new(desktop_with_a_text_app()),
        false,
        || {},
    );
    // The links thread is stuck on a file on a hung mount.
    worker.send(facts_job("/hung/x"));
    worker.send(open_url_job("https://a.example/"));
    assert_eq!(
        worker.recv_timeout(wait),
        Some(opened_ok(Open::Url("https://a.example/".into()))),
        "the open ran while the file check hung"
    );
    // A file open is answered too: it checks its own file, not the hung one.
    let path = Open::Path {
        path: "/a.txt".into(),
        kind: FileKind::Text,
    };
    worker.send(Job::Open {
        open: path.clone(),
        origin: Origin::Link,
    });
    assert_eq!(worker.recv_timeout(wait), Some(opened_ok(path)));
    // Opens keep the order sent.
    worker.send(open_url_job("https://b.example/"));
    worker.send(open_url_job("https://c.example/"));
    let replies: Vec<_> = (0..2).map(|_| worker.recv_timeout(wait)).collect();
    assert_eq!(
        replies,
        [
            Some(opened_ok(Open::Url("https://b.example/".into()))),
            Some(opened_ok(Open::Url("https://c.example/".into()))),
        ]
    );
    // The check, once the mount answers, is answered too.
    gate_tx.send(()).expect("the gate");
    assert!(matches!(
        worker.recv_timeout(wait),
        Some(Reply::Facts { facts: Some(_), .. })
    ));
}

#[test]
fn an_open_is_not_held_behind_the_login_shell() {
    let (gate_tx, gate) = unbounded();
    let desktop = StuckLoginShell {
        inner: FakeDesktop::default(),
        gate,
    };
    // The links thread asks the login shell first, and it is stuck.
    let mut worker = LinkWorker::spawn(FakeFiles::with(&[]), Arc::new(desktop), true, || {});
    worker.send(open_url_job("https://a.example/"));
    assert_eq!(
        worker.recv_timeout(Duration::from_secs(10)),
        Some(opened_ok(Open::Url("https://a.example/".into()))),
        "the open ran while the login shell was asked"
    );
    gate_tx.send(()).expect("the gate");
}

// An opener that fails after it started (#256).

#[test]
fn a_late_opener_failure_is_answered_and_wakes_the_window() {
    let desktop = FakeDesktop::default();
    let (woke_tx, woke) = unbounded();
    let mut worker = LinkWorker::spawn(
        FakeFiles::with(&[]),
        Arc::new(desktop.clone()),
        false,
        move || {
            let _ = woke_tx.send(());
        },
    );
    let wait = Duration::from_secs(10);
    worker.send(open_url_job("https://a.example/"));
    assert_eq!(
        worker.recv_timeout(wait),
        Some(opened_ok(Open::Url("https://a.example/".into())))
    );
    woke.recv_timeout(wait).expect("the open's wake");
    assert!(desktop.fail_opener("x"), "the open kept its callback");
    assert_eq!(
        worker.recv_timeout(wait),
        Some(open_url_failed("https://a.example/", "x"))
    );
    assert_eq!(woke.try_recv(), Ok(()), "the late failure woke the window");
}

#[test]
fn a_late_failure_after_the_worker_is_gone_is_dropped() {
    let desktop = FakeDesktop::default();
    let (woke_tx, woke) = unbounded();
    let mut worker = LinkWorker::spawn(
        FakeFiles::with(&[]),
        Arc::new(desktop.clone()),
        false,
        move || {
            let _ = woke_tx.send(());
        },
    );
    let wait = Duration::from_secs(10);
    worker.send(open_url_job("https://a.example/"));
    assert_eq!(
        worker.recv_timeout(wait),
        Some(opened_ok(Open::Url("https://a.example/".into())))
    );
    woke.recv_timeout(wait).expect("the open's wake");
    drop(worker);
    // The window is gone: the failure has nowhere to go, and neither blocks nor panics.
    assert!(desktop.fail_opener("x"), "the open kept its callback");
    assert!(woke.try_recv().is_err(), "no wake for an answer not sent");
}
