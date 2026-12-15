//! The link worker's open lane, `jetty-open`: an open apart from a stuck file check and the login shell, and an
//! opener's failure after its start.

use super::panics::{open_url_failed, open_url_job};
use super::*;

// Opens run on their own thread, apart from a stuck file check (#257).

/// A file reader whose `facts` for `/hung/x` waits for the test's word (at most 30 s), as a check on a hung mount
/// does; every other path answers from `inner`.
pub(super) struct GatedFiles {
    pub(super) inner: Arc<FakeFiles>,
    pub(super) gate: Receiver<()>,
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
