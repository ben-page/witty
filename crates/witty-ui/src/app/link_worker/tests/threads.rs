//! The link worker's threads: the answer and the wake, the launch lane apart from the others, and a lane that
//! stops leaving the others running. The open lane's own tests are in `open_lane`.

use super::hung::PanicsOnDefaultApp;
use super::launch::{OpenRecorder, a_launch, launch_job};
use super::open_lane::opened_ok;
use super::panics::{
    NOT_RUNNING, PanicsOnOpen, open_url_failed, open_url_job, panicked, panicking_launch_job,
};
use super::relaunch::{RelaunchRecorder, relaunch_failed, relaunch_job};
use super::screenshot::{SaveRecorder, save_job};
use super::*;

#[test]
fn the_thread_answers_and_wakes_the_window() {
    let files = FakeFiles::with(&[("/a.txt", Some(text()))]);
    let (woke_tx, woke) = unbounded();
    let mut worker = LinkWorker::spawn(
        files,
        Arc::new(FakeDesktop::default()),
        Arc::new(witty_platform::NoMountTable),
        false,
        move || {
            let _ = woke_tx.send(());
        },
    );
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

/// A worker on threads, and what tells of each wake.
pub(super) fn waking(
    files: Arc<dyn FileReader>,
    desktop: Arc<dyn Desktop>,
    ask_login_shell: bool,
) -> (LinkWorker, Receiver<()>) {
    let (woke_tx, woke) = unbounded();
    let worker = LinkWorker::spawn(
        files,
        desktop,
        Arc::new(witty_platform::NoMountTable),
        ask_login_shell,
        move || {
            let _ = woke_tx.send(());
        },
    );
    (worker, woke)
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
            Arc::new(witty_platform::NoMountTable),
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
        Arc::new(witty_platform::NoMountTable),
        false,
        || {},
    );
    let open = OpenRecorder::working();
    let port = RelaunchRecorder::default();
    let ticket = RelaunchTicket::default();
    let later = WindowLaunch {
        target: WindowTarget::Workspace(witty_protocol::WorkspaceId::from(4)),
        activation_token: witty_platform::ActivationToken::new("tok"),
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
        Arc::new(witty_platform::NoMountTable),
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
        Arc::new(witty_platform::NoMountTable),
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
    // The links thread stops alone: file checks are dropped, and screenshot saves and launches still run.
    let (mut worker, woke) = waking(
        FakeFiles::with(&[("/a.txt", Some(text()))]),
        Arc::new(PanicsOnDefaultApp),
        false,
    );
    worker.send(facts_job("/a.txt"));
    woke.recv_timeout(wait)
        .expect("the links thread wakes the window as it stops");
    worker.send(facts_job("/a.txt"));
    assert!(worker.links.is_none(), "the links thread stopped");
    let save = SaveRecorder::working();
    worker.send(save_job(&save));
    assert_eq!(
        worker.recv_timeout(wait),
        Some(Reply::ScreenshotSaved { result: Ok(()) }),
        "the open thread carries on"
    );
    worker.send(launch_job(&open));
    assert_eq!(
        worker.recv_timeout(wait),
        Some(launched()),
        "the launch thread carries on"
    );
    assert_eq!(worker.try_recv(), None, "no file check was answered");
}
