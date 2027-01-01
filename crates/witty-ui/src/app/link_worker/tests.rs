//! The link worker's jobs, through `WorkerCore` and `LinkWorker`.
//!
//! The facts and open tests are here, with the helpers. The children hold the rest: `desktop_check` (a hover's
//! desktop check), `hung` (a hover's file check that hangs, on the threads), `overdue` (the same in a core driven by
//! hand), `gated_files` (the reader of both), `relaunch`, `launch` and `screenshot` (each job through its port),
//! `threads` (the lanes apart), `open_lane` (the open lane's own tests), `stalls` (file and desktop deadlines),
//! `panics` (a job that panics) and `panic_message` (how its message reads).

use super::super::test_support::{DesktopCall, FakeDesktop, FakeFiles};
use super::desktop_check::APPS_TTL;
use super::facts_cache::{FACTS_CAP, FACTS_TTL};
use super::jobs::prune_superseded;
use super::*;
use std::io;
use std::time::Duration;

use witty_platform::OnOpenerFailure;
use witty_preview::{FileFacts, FileKind};
use witty_protocol::TerminalId;

use crate::app::{WindowLaunch, WindowTarget};
use crate::links::DesktopCheck;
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
        desktop_check: false,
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
            desktop: DesktopCheck::NotAsked,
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
    desktop
        .file_types
        .lock()
        .expect("file types lock")
        .push(("/c.png".into(), "image/png".into()));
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
        .filter(|c| matches!(c, DesktopCall::DefaultApp(_)))
        .map(|c| format!("{c:?}"))
        .collect();
    assert_eq!(
        asked,
        [r#"DefaultApp("text/plain")"#, r#"DefaultApp("image/png")"#]
    );
}

#[test]
fn a_default_app_is_asked_again_after_apps_ttl() {
    let files = FakeFiles::with(&[("/a.txt", Some(text()))]);
    let desktop = FakeDesktop::default();
    desktop
        .apps
        .lock()
        .expect("apps lock")
        .push(("text/plain".to_owned(), app("org.kde.kate.desktop", "Kate")));
    let mut core = WorkerCore::new(files, Arc::new(desktop.clone()), false);
    let now = Instant::now();
    let asked = || {
        desktop
            .calls()
            .into_iter()
            .filter(|c| format!("{c:?}") == r#"DefaultApp("text/plain")"#)
            .count()
    };
    for at in [now, now + APPS_TTL.saturating_sub(Duration::from_millis(1))] {
        core.run(facts_job("/a.txt"), at);
    }
    assert_eq!(
        asked(),
        1,
        "asked once while the answer is younger than APPS_TTL"
    );
    core.run(facts_job("/a.txt"), now + APPS_TTL);
    assert_eq!(asked(), 2, "asked again once it is APPS_TTL old");
    core.run(
        facts_job("/a.txt"),
        now + APPS_TTL + Duration::from_millis(1),
    );
    assert_eq!(
        asked(),
        2,
        "the new answer is kept, dated when it was asked"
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
        deadline: Instant::now() + OPEN_TIMEOUT,
        path: path.into(),
        kind: FileKind::Image,
    };
    assert_eq!(open_with(&mut core, png_at("/a.png")), Ok(()));
    assert_eq!(files.calls(), 2, "read again at the click");
    // Never an `Other` file, whatever the caller says; nor one whose kind changed.
    let as_other = Open::Path {
        deadline: Instant::now() + OPEN_TIMEOUT,
        path: "/x".into(),
        kind: FileKind::Other,
    };
    assert!(open_with(&mut core, as_other).is_err());
    assert!(open_with(&mut core, png_at("/x")).is_err());
    let editor = Open::Editor {
        deadline: Instant::now() + OPEN_TIMEOUT,
        argv: vec!["gedit".into(), "/a.png".into()],
        file: "/a.png".into(),
    };
    assert!(open_with(&mut core, editor).is_err(), "not a text file");
    // The hover asks for the type, for the app's name and its desktop check, and the click asks again.
    assert_eq!(
        desktop.calls(),
        [
            DesktopCall::FileType("/a.png".into()),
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
                "Witty's link worker is not running".into()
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

/// A worker whose three lanes each give every job back, counting the calls in `calls`.
fn giving_back(calls: &Arc<std::sync::atomic::AtomicUsize>) -> LinkWorker {
    let launch_calls = Arc::clone(calls);
    let links_calls = Arc::clone(calls);
    let open_calls = Arc::clone(calls);
    LinkWorker::new(
        Box::new(move |_| Some(Box::new(GivesBack(links_calls)))),
        Box::new(move |_| Some(Box::new(GivesBack(launch_calls)))),
        Box::new(move |_| Some(Box::new(GivesBack(open_calls)))),
    )
}

#[test]
fn a_job_the_executor_gives_back_fails_and_the_worker_stays_off() {
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut worker = giving_back(&calls);
    // The first job given back is a file check: no answer, and its lane is off.
    worker.send(facts_job("/a.txt"));
    assert_eq!(worker.try_recv(), None, "a file check needs no answer");
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    worker.send(facts_job("/b.txt"));
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "the links executor is never called again"
    );
    // An open is another lane's: its executor gives the job back, and the open fails.
    let open = Open::Url("https://a.example/".into());
    let failed = Reply::Opened {
        open: open.clone(),
        origin: Origin::Link,
        result: Err(OpenFailure::Failed(
            "Witty's link worker is not running".into(),
        )),
    };
    for expected_calls in [2, 2] {
        worker.send(Job::Open {
            open: open.clone(),
            origin: Origin::Link,
        });
        assert_eq!(worker.try_recv(), Some(failed.clone()));
        assert_eq!(
            calls.load(std::sync::atomic::Ordering::SeqCst),
            expected_calls,
            "the open executor is called once, then never again"
        );
    }
    assert_eq!(worker.try_recv(), None);
}

/// A recording port's calls, each with the name of the thread it ran on.
type Calls<T> = Arc<std::sync::Mutex<Vec<(Option<String>, T)>>>;

#[cfg(test)]
mod desktop_check;
#[cfg(test)]
mod gated_files;
#[cfg(test)]
mod hung;
#[cfg(test)]
mod launch;
#[cfg(test)]
mod open_lane;
#[cfg(test)]
mod overdue;
#[cfg(test)]
mod panic_message;
#[cfg(test)]
mod panics;
#[cfg(test)]
mod relaunch;
#[cfg(test)]
mod screenshot;
#[cfg(test)]
mod threads;

mod stalls;
