//! The link worker's threads: the answer and the wake, the launch lane apart from the links lane, and a lane that
//! stops leaving the other running.

use super::launch::{OpenRecorder, a_launch, launch_job};
use super::panics::{
    NOT_RUNNING, PanicsOnOpen, open_url_failed, open_url_job, panicked, panicking_launch_job,
};
use super::relaunch::{RelaunchRecorder, relaunch_failed, relaunch_job};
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
    fn open_url(&self, _url: &str) -> io::Result<()> {
        let _ = self.gate.recv_timeout(Duration::from_secs(30));
        Ok(())
    }

    fn open_path(&self, _path: &std::path::Path) -> io::Result<()> {
        Ok(())
    }

    fn spawn_detached(&self, _argv: &[String]) -> io::Result<()> {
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
fn a_launch_is_not_held_behind_the_links_thread() {
    // The links thread is busy: asking the login shell at start, or opening an address.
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
            "login shell: {ask_login_shell}; the launch ran while the links thread waited"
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
fn a_thread_that_stops_leaves_the_other_running() {
    let wait = Duration::from_secs(10);
    // The launch thread stops: opens still run, and launches are not run.
    let mut worker = LinkWorker::spawn(
        FakeFiles::with(&[]),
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
        Some(Reply::Opened {
            open: Open::Url("https://a.example/".into()),
            origin: Origin::Link,
            result: Ok(()),
        }),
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
    // The links thread stops: launches still run, and opens are not run.
    let (gate_tx, gate) = unbounded();
    let desktop = Arc::new(PanicsOnOpen {
        gate,
        opened: std::sync::Mutex::default(),
    });
    let mut worker = LinkWorker::spawn(FakeFiles::with(&[]), desktop, false, || {});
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
    worker.send(open_url_job("https://b.example/"));
    assert_eq!(
        worker.recv_timeout(wait),
        Some(open_url_failed("https://b.example/", NOT_RUNNING))
    );
}
