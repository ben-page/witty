//! The link worker's jobs, through `WorkerCore` and `LinkWorker`.

use super::super::test_support::{DesktopCall, FakeDesktop, FakeFiles};
use super::worker_core::{FACTS_CAP, FACTS_TTL};
use super::*;
use std::io;
use std::time::Duration;

use jetty_preview::{FileFacts, FileKind};
use jetty_protocol::TerminalId;

use crate::app::{WindowLaunch, WindowTarget};
use crate::upgrade::{Relaunch, RelaunchTicket};

fn text() -> FileFacts {
    FileFacts {
        kind: FileKind::Text,
        mime: Some("text/plain".into()),
    }
}

fn png() -> FileFacts {
    FileFacts {
        kind: FileKind::Image,
        mime: Some("image/png".into()),
    }
}

fn facts_job(path: &str) -> Job {
    Job::Facts {
        term: TerminalId::from(1),
        request: 7,
        path: path.into(),
    }
}

fn app(id: &str, name: &str) -> DesktopApp {
    DesktopApp {
        id: id.into(),
        name: name.into(),
    }
}

#[test]
fn facts_are_cached_for_two_seconds() {
    let files = FakeFiles::with(&[("/a.txt", Some(text()))]);
    let mut core = WorkerCore::new(files.clone(), Arc::new(FakeDesktop::default()), false);
    let t0 = Instant::now();
    for t in [t0, t0 + Duration::from_millis(1999)] {
        let Reply::Facts { facts, .. } = core.run(facts_job("/a.txt"), t) else {
            panic!("a facts reply");
        };
        assert_eq!(facts, Some(text()));
    }
    assert_eq!(files.calls(), 1, "read once within the 2 s");
    core.run(facts_job("/a.txt"), t0 + FACTS_TTL);
    assert_eq!(files.calls(), 2, "read again once expired");
}

#[test]
fn the_facts_cache_is_capped() {
    let paths: Vec<String> = (0..=FACTS_CAP).map(|n| format!("/f{n}")).collect();
    let entries: Vec<(&str, Option<FileFacts>)> =
        paths.iter().map(|p| (p.as_str(), Some(text()))).collect();
    let files = FakeFiles::with(&entries);
    let mut core = WorkerCore::new(files.clone(), Arc::new(FakeDesktop::default()), false);
    let t0 = Instant::now();
    // Every entry is fresh (well inside the 2 s), each a little newer than the last.
    for (n, path) in paths.iter().enumerate() {
        let at = t0 + Duration::from_micros(u64::try_from(n).expect("small"));
        core.run(facts_job(path), at);
    }
    assert_eq!(core.facts.len(), FACTS_CAP, "held to the cap");
    assert_eq!(files.calls(), FACTS_CAP + 1);
    let later = t0 + Duration::from_millis(10);
    core.run(facts_job(&paths[FACTS_CAP]), later);
    assert_eq!(files.calls(), FACTS_CAP + 1, "the newest is still cached");
    core.run(facts_job(&paths[0]), later);
    assert_eq!(files.calls(), FACTS_CAP + 2, "the oldest made room");
}

#[test]
fn an_unreadable_file_has_no_facts() {
    let files = FakeFiles::with(&[]);
    let mut core = WorkerCore::new(files, Arc::new(FakeDesktop::default()), false);
    let reply = core.run(facts_job("/nope"), Instant::now());
    assert_eq!(
        reply,
        Reply::Facts {
            term: TerminalId::from(1),
            request: 7,
            facts: None,
            app: None,
            editor: None,
        }
    );
}

#[test]
fn the_text_app_is_asked_once_and_media_apps_once_per_type() {
    let files = FakeFiles::with(&[
        ("/a.txt", Some(text())),
        ("/b.txt", Some(text())),
        ("/c.png", Some(png())),
    ]);
    let desktop = FakeDesktop::default();
    desktop.apps.lock().expect("apps lock").extend([
        ("text/plain".to_owned(), app("org.kde.kate.desktop", "Kate")),
        (
            "image/png".to_owned(),
            app("org.kde.gwenview.desktop", "Gwenview"),
        ),
    ]);
    let mut core = WorkerCore::new(files, Arc::new(desktop.clone()), false);
    let now = Instant::now();
    let app_of = |r: Reply| match r {
        Reply::Facts { app, .. } => app.map(|a| a.name),
        Reply::Opened { .. }
        | Reply::RelaunchFailed { .. }
        | Reply::Launched { .. }
        | Reply::ScreenshotSaved { .. } => panic!("a facts reply"),
    };
    for path in ["/a.txt", "/b.txt", "/a.txt"] {
        assert_eq!(app_of(core.run(facts_job(path), now)), Some("Kate".into()));
    }
    for _ in 0..2 {
        assert_eq!(
            app_of(core.run(facts_job("/c.png"), now)),
            Some("Gwenview".into())
        );
    }
    let asked: Vec<_> = desktop
        .calls()
        .into_iter()
        .map(|c| format!("{c:?}"))
        .collect();
    assert_eq!(
        asked,
        [r#"DefaultApp("text/plain")"#, r#"DefaultApp("image/png")"#]
    );
}

#[test]
fn only_the_newest_file_check_runs() {
    let mut jobs = vec![facts_job("/a"), facts_job("/b"), facts_job("/c")];
    prune_superseded(&mut jobs);
    assert_eq!(jobs, [facts_job("/c")]);
}

/// The outcome of opening `open` from a link.
fn open_with(core: &mut WorkerCore, open: Open) -> Result<(), OpenFailure> {
    let job = Job::Open {
        open,
        origin: Origin::Link,
    };
    match core.run(job, Instant::now()) {
        Reply::Opened { result, .. } => result,
        Reply::Facts { .. }
        | Reply::RelaunchFailed { .. }
        | Reply::Launched { .. }
        | Reply::ScreenshotSaved { .. } => panic!("an open reply"),
    }
}

#[test]
fn only_web_addresses_reach_the_desktop() {
    let desktop = FakeDesktop::default();
    let mut core = WorkerCore::new(FakeFiles::with(&[]), Arc::new(desktop.clone()), false);
    for url in ["https://a.example/", "HTTP://a.example/"] {
        assert_eq!(open_with(&mut core, Open::Url(url.into())), Ok(()));
    }
    for url in [
        "ssh://box",
        "javascript:alert(1)",
        "file:///etc/passwd",
        "https://",
    ] {
        assert!(
            open_with(&mut core, Open::Url(url.into())).is_err(),
            "{url}"
        );
    }
    assert_eq!(
        desktop.calls(),
        [
            DesktopCall::Url("https://a.example/".into()),
            DesktopCall::Url("HTTP://a.example/".into())
        ]
    );
}

#[test]
fn a_file_is_checked_again_before_it_opens() {
    let other = FileFacts {
        kind: FileKind::Other,
        mime: None,
    };
    let files = FakeFiles::with(&[("/a.png", Some(png())), ("/x", Some(other))]);
    let desktop = FakeDesktop::default();
    desktop
        .file_types
        .lock()
        .expect("file types lock")
        .push(("/a.png".into(), "image/png".into()));
    let mut core = WorkerCore::new(files.clone(), Arc::new(desktop.clone()), false);
    let now = Instant::now();
    // Cached by a hover's check: the open reads it again all the same.
    core.run(facts_job("/a.png"), now);
    let png_at = |path: &str| Open::Path {
        path: path.into(),
        kind: FileKind::Image,
    };
    assert_eq!(open_with(&mut core, png_at("/a.png")), Ok(()));
    assert_eq!(files.calls(), 2, "read again at the click");
    // Never an `Other` file, whatever the caller says; nor one whose kind changed.
    let as_other = Open::Path {
        path: "/x".into(),
        kind: FileKind::Other,
    };
    assert!(open_with(&mut core, as_other).is_err());
    assert!(open_with(&mut core, png_at("/x")).is_err());
    let editor = Open::Editor {
        argv: vec!["gedit".into(), "/a.png".into()],
        file: "/a.png".into(),
    };
    assert!(open_with(&mut core, editor).is_err(), "not a text file");
    assert_eq!(
        desktop.calls(),
        [
            DesktopCall::DefaultApp("image/png".into()),
            DesktopCall::FileType("/a.png".into()),
            DesktopCall::Path("/a.png".into())
        ]
    );
}

#[test]
fn an_open_with_no_worker_fails_at_once() {
    let mut worker = LinkWorker::off();
    worker.send(facts_job("/a.txt"));
    let open = Open::Url("https://a.example/".into());
    worker.send(Job::Open {
        open: open.clone(),
        origin: Origin::UserGuides,
    });
    assert_eq!(
        worker.try_recv(),
        Some(Reply::Opened {
            open,
            origin: Origin::UserGuides,
            result: Err(OpenFailure::Failed(
                "Jetty's link worker is not running".into()
            ))
        })
    );
    assert_eq!(worker.try_recv(), None, "a file check needs no answer");
}

/// An executor that gives every job back and counts the calls.
struct GivesBack(Arc<std::sync::atomic::AtomicUsize>);

impl Executor for GivesBack {
    fn run(&mut self, job: Job) -> Result<(), Job> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Err(job)
    }
}

/// A worker whose lanes each give every job back, counting the calls in `calls`.
fn giving_back(calls: &Arc<std::sync::atomic::AtomicUsize>) -> LinkWorker {
    let launch_calls = Arc::clone(calls);
    let links_calls = Arc::clone(calls);
    LinkWorker::new(
        Box::new(move |_| Some(Box::new(GivesBack(links_calls)))),
        Box::new(move |_| Some(Box::new(GivesBack(launch_calls)))),
    )
}

#[test]
fn a_job_the_executor_gives_back_fails_and_the_worker_stays_off() {
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut worker = giving_back(&calls);
    // The first job given back is a file check: no answer, and the worker is off.
    worker.send(facts_job("/a.txt"));
    assert_eq!(worker.try_recv(), None, "a file check needs no answer");
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    let open = Open::Url("https://a.example/".into());
    worker.send(Job::Open {
        open: open.clone(),
        origin: Origin::Link,
    });
    assert_eq!(
        worker.try_recv(),
        Some(Reply::Opened {
            open,
            origin: Origin::Link,
            result: Err(OpenFailure::Failed(
                "Jetty's link worker is not running".into()
            ))
        })
    );
    assert_eq!(worker.try_recv(), None);
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "the executor is never called again"
    );
}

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

/// A recording port's calls, each with the name of the thread it ran on.
type Calls<T> = Arc<std::sync::Mutex<Vec<(Option<String>, T)>>>;

/// An upgrade port whose relaunch fails, recording each relaunch and the name of the thread it ran on.
#[derive(Clone, Default)]
struct RelaunchRecorder(Calls<Relaunch>);

impl RelaunchRecorder {
    fn calls(&self) -> Vec<(Option<String>, Relaunch)> {
        self.0.lock().expect("relaunch calls lock").clone()
    }
}

impl crate::upgrade::UpgradePort for RelaunchRecorder {
    fn servers(&self) -> Vec<crate::upgrade::ServerSeen> {
        Vec::new()
    }

    fn take_over(&self) -> crate::upgrade::TakeOver {
        crate::upgrade::TakeOver::Failed("not in this test".into())
    }

    fn held_terminals(&self, _pid: u32) -> Vec<String> {
        Vec::new()
    }

    fn relaunch(&self, relaunch: Relaunch) -> io::Error {
        self.0
            .lock()
            .expect("relaunch calls lock")
            .push((std::thread::current().name().map(str::to_owned), relaunch));
        io::Error::other("no exec in a test")
    }
}

fn a_relaunch() -> Relaunch {
    Relaunch {
        exe: "/opt/jetty-new/jetty".into(),
        args: vec!["--overview".into()],
        activation_token: None,
        carried: crate::upgrade::CarriedText::default(),
    }
}

fn relaunch_job(port: &RelaunchRecorder, ticket: &RelaunchTicket) -> Job {
    Job::Relaunch {
        port: UpgradeHandle(Arc::new(port.clone())),
        relaunch: Box::new(a_relaunch()),
        ticket: ticket.clone(),
    }
}

/// The worker's answer to the relaunch of `ticket` that failed with `error`.
fn relaunch_failed(ticket: &RelaunchTicket, error: &str) -> Reply {
    Reply::RelaunchFailed {
        ticket: ticket.clone(),
        error: error.into(),
    }
}

#[test]
fn a_relaunch_runs_through_the_port_and_answers_its_failure() {
    let port = RelaunchRecorder::default();
    let ticket = RelaunchTicket::default();
    let mut core = WorkerCore::new(
        FakeFiles::with(&[]),
        Arc::new(FakeDesktop::default()),
        false,
    );
    assert_eq!(
        core.run(relaunch_job(&port, &ticket), Instant::now()),
        relaunch_failed(&ticket, "no exec in a test")
    );
    let relaunched: Vec<_> = port.calls().into_iter().map(|(_, r)| r).collect();
    assert_eq!(relaunched, [a_relaunch()]);
}

#[test]
fn a_relaunch_the_window_gave_up_on_never_reaches_the_port() {
    let port = RelaunchRecorder::default();
    let ticket = RelaunchTicket::default();
    let mut core = WorkerCore::new(
        FakeFiles::with(&[]),
        Arc::new(FakeDesktop::default()),
        false,
    );
    ticket.cancel();
    assert_eq!(
        core.run(relaunch_job(&port, &ticket), Instant::now()),
        relaunch_failed(&ticket, "the window gave up on it")
    );
    assert!(port.calls().is_empty(), "no `exec`");
}

#[test]
fn a_relaunch_with_no_worker_fails_at_once() {
    let port = RelaunchRecorder::default();
    let ticket = RelaunchTicket::default();
    let mut off = LinkWorker::off();
    off.send(relaunch_job(&port, &ticket));
    assert_eq!(
        off.try_recv(),
        Some(relaunch_failed(
            &ticket,
            "Jetty's link worker is not running"
        ))
    );
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut gives_back = giving_back(&calls);
    gives_back.send(relaunch_job(&port, &ticket));
    assert_eq!(
        gives_back.try_recv(),
        Some(relaunch_failed(
            &ticket,
            "Jetty's link worker is not running"
        ))
    );
    assert!(port.calls().is_empty(), "the port is never called");
}

#[test]
fn the_thread_runs_a_relaunch_off_the_callers_thread() {
    let port = RelaunchRecorder::default();
    let (woke_tx, woke) = unbounded();
    let mut worker = LinkWorker::spawn(
        FakeFiles::with(&[]),
        Arc::new(FakeDesktop::default()),
        false,
        move || {
            let _ = woke_tx.send(());
        },
    );
    let ticket = RelaunchTicket::default();
    worker.send(relaunch_job(&port, &ticket));
    woke.recv_timeout(Duration::from_secs(10))
        .expect("the worker woke the window");
    assert_eq!(
        worker.try_recv(),
        Some(relaunch_failed(&ticket, "no exec in a test"))
    );
    let calls = port.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].0.as_deref(),
        Some("jetty-launch"),
        "the relaunch ran on the worker's `jetty-launch` thread"
    );
}

/// A window opener that fails with `error` (or succeeds, with `None`), recording each launch and the name of the
/// thread it ran on.
#[derive(Clone)]
struct OpenRecorder {
    calls: Calls<WindowLaunch>,
    error: Option<&'static str>,
}

impl OpenRecorder {
    fn failing(error: &'static str) -> Self {
        Self {
            calls: Arc::default(),
            error: Some(error),
        }
    }

    fn working() -> Self {
        Self {
            calls: Arc::default(),
            error: None,
        }
    }

    fn opener(&self) -> WindowOpener {
        let me = self.clone();
        WindowOpener(Arc::new(move |l: WindowLaunch| {
            me.calls
                .lock()
                .expect("open calls lock")
                .push((std::thread::current().name().map(str::to_owned), l));
            me.error.map_or(Ok(()), |e| Err(io::Error::other(e)))
        }))
    }

    fn calls(&self) -> Vec<(Option<String>, WindowLaunch)> {
        self.calls.lock().expect("open calls lock").clone()
    }
}

fn a_launch() -> WindowLaunch {
    WindowLaunch {
        target: WindowTarget::Workspace(jetty_protocol::WorkspaceId::from(3)),
        activation_token: jetty_platform::ActivationToken::new("tok"),
    }
}

fn launch_job(open: &OpenRecorder) -> Job {
    Job::Launch {
        open: open.opener(),
        launch: a_launch(),
    }
}

#[test]
fn a_launch_runs_through_the_window_opener_and_answers_its_outcome() {
    let mut core = WorkerCore::new(
        FakeFiles::with(&[]),
        Arc::new(FakeDesktop::default()),
        false,
    );
    let failing = OpenRecorder::failing("no display");
    assert_eq!(
        core.run(launch_job(&failing), Instant::now()),
        Reply::Launched {
            shows: a_launch().target,
            result: Err("no display".into()),
        }
    );
    let opened: Vec<_> = failing.calls().into_iter().map(|(_, l)| l).collect();
    assert_eq!(opened, [a_launch()], "once, with its target and token");
    let working = OpenRecorder::working();
    assert_eq!(
        core.run(launch_job(&working), Instant::now()),
        Reply::Launched {
            shows: a_launch().target,
            result: Ok(()),
        }
    );
    assert_eq!(working.calls().len(), 1);
}

#[test]
fn a_launch_with_no_worker_fails_at_once() {
    let open = OpenRecorder::working();
    let not_running = Some(Reply::Launched {
        shows: a_launch().target,
        result: Err("Jetty's link worker is not running".into()),
    });
    let mut off = LinkWorker::off();
    off.send(launch_job(&open));
    assert_eq!(off.try_recv(), not_running);
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut gives_back = giving_back(&calls);
    gives_back.send(launch_job(&open));
    assert_eq!(gives_back.try_recv(), not_running);
    assert!(open.calls().is_empty(), "the port is never called");
}

#[test]
fn the_thread_runs_a_launch_off_the_callers_thread() {
    let open = OpenRecorder::working();
    let (woke_tx, woke) = unbounded();
    let mut worker = LinkWorker::spawn(
        FakeFiles::with(&[]),
        Arc::new(FakeDesktop::default()),
        false,
        move || {
            let _ = woke_tx.send(());
        },
    );
    worker.send(launch_job(&open));
    woke.recv_timeout(Duration::from_secs(10))
        .expect("the worker woke the window");
    assert_eq!(
        worker.try_recv(),
        Some(Reply::Launched {
            shows: a_launch().target,
            result: Ok(()),
        })
    );
    let calls = open.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].0.as_deref(),
        Some("jetty-launch"),
        "the launch ran on the worker's `jetty-launch` thread"
    );
}

/// A screenshot saver that fails with `error` (or saves, with `None`), recording each image and the name of the
/// thread it ran on.
#[derive(Clone)]
struct SaveRecorder {
    calls: Calls<egui::ColorImage>,
    error: Option<&'static str>,
}

impl SaveRecorder {
    fn failing(error: &'static str) -> Self {
        Self {
            calls: Arc::default(),
            error: Some(error),
        }
    }

    fn working() -> Self {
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

    fn calls(&self) -> Vec<(Option<String>, egui::ColorImage)> {
        self.calls.lock().expect("save calls lock").clone()
    }
}

fn an_image() -> egui::ColorImage {
    egui::ColorImage::new([2, 1], vec![egui::Color32::RED, egui::Color32::BLUE])
}

fn save_job(save: &SaveRecorder) -> Job {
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

// A job that panics (#542).

/// The answer a job that panicked with the one-line `message` gets.
fn panicked(message: &str) -> String {
    format!("an internal error stopped it ({message})")
}

/// The answer a job gets when no worker runs it.
const NOT_RUNNING: &str = "Jetty's link worker is not running";

/// A desktop whose `open_url` waits for the test's word (one per call), then panics naming the address.
struct PanicsOnOpen {
    gate: Receiver<()>,
    opened: std::sync::Mutex<Vec<String>>,
}

impl Desktop for PanicsOnOpen {
    fn open_url(&self, url: &str) -> io::Result<()> {
        self.opened
            .lock()
            .expect("opened lock")
            .push(url.to_owned());
        let _ = self.gate.recv_timeout(Duration::from_secs(10));
        panic!("cannot open {url}");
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
}

fn open_url_job(url: &str) -> Job {
    Job::Open {
        open: Open::Url(url.into()),
        origin: Origin::Link,
    }
}

fn open_url_failed(url: &str, error: &str) -> Reply {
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
fn panicking_launch_job(message: &'static str) -> Job {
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
struct PanickingFiles;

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
fn a_file_check_that_panics_needs_no_answer_and_stops_the_worker() {
    let mut worker = LinkWorker::inline(Arc::new(PanickingFiles), Arc::new(FakeDesktop::default()));
    worker.send(facts_job("/a.txt"));
    assert_eq!(worker.try_recv(), None, "a file check needs no answer");
    worker.send(open_url_job("https://a.example/"));
    assert_eq!(
        worker.try_recv(),
        Some(open_url_failed("https://a.example/", NOT_RUNNING)),
        "the worker is off"
    );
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

fn launched() -> Reply {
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

/// A desktop whose login shell query waits for the test's word, then panics.
struct PanicsOnLoginShell {
    gate: Receiver<()>,
}

impl Desktop for PanicsOnLoginShell {
    fn open_url(&self, _url: &str) -> io::Result<()> {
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
    // Queued behind the query, which holds the links thread until the gate opens.
    let save = SaveRecorder::working();
    worker.send(open_url_job("https://a.example/"));
    worker.send(facts_job("/a.txt"));
    worker.send(save_job(&save));
    gate_tx.send(()).expect("the gate");
    let wait = Duration::from_secs(10);
    assert_eq!(
        worker.recv_timeout(wait),
        Some(open_url_failed("https://a.example/", NOT_RUNNING))
    );
    assert_eq!(
        worker.recv_timeout(wait),
        Some(Reply::ScreenshotSaved {
            result: Err(NOT_RUNNING.into()),
        }),
        "the file check needs no answer; the save gets its own"
    );
    worker.send(open_url_job("https://b.example/"));
    assert_eq!(
        worker.recv_timeout(wait),
        Some(open_url_failed("https://b.example/", NOT_RUNNING)),
        "the links thread is off"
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

fn launch_failed(error: String) -> Reply {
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
