//! A hover's file check that hangs (#656): the hovers behind it are answered, its mount is refused, and its own answer
//! still comes when the pointer waits for it.
//!
//! These tests run the worker's threads; `overdue` drives a core by hand.

use std::path::Path;

use jetty_platform::probe::ProbeGuard;
use jetty_platform::probe::test_support::{FixedMounts, TIMEOUT};

use super::super::checks::{HOVER_THREADS, HoverChecks};
use super::gated_files::GatedFiles;
use super::open_lane::opened_ok;
use super::panics::open_url_job;
use super::*;

/// Long enough that a missing answer is a bug.
pub(super) const WAIT: Duration = Duration::from_secs(10);

/// The mounts of most tests: the root, the home folder's and the one that hangs.
pub(super) const MOUNTS: &[&str] = &["/", "/home", "/hung"];

/// A hover of `path` asked by request `request`.
pub(super) fn hover(path: &str, request: u32) -> Job {
    Job::Facts {
        term: TerminalId::from(u64::from(request)),
        request,
        path: path.into(),
        desktop_check: false,
    }
}

/// The answer to [`hover`] with this `request`: `facts`, and nothing else known.
pub(super) fn answer(request: u32, facts: Option<FileFacts>) -> Reply {
    Reply::Facts {
        term: TerminalId::from(u64::from(request)),
        request,
        facts,
        app: None,
        editor: None,
        desktop: DesktopCheck::NotAsked,
    }
}

/// A mount table of the points `mounts`.
pub(super) fn fixed(mounts: &[&str]) -> Arc<FixedMounts> {
    Arc::new(FixedMounts(mounts.iter().map(|&m| m.to_owned()).collect()))
}

/// Checks through `files` over the mount points `mounts`, with a short deadline.
fn checks(files: &Arc<GatedFiles>, mounts: &[&str]) -> HoverChecks {
    HoverChecks::new(files.clone(), ProbeGuard::new(fixed(mounts)), TIMEOUT)
}

/// A worker on threads whose checks have a short deadline, and what tells of each wake, until its threads end.
fn pooled(
    files: &Arc<GatedFiles>,
    desktop: Arc<dyn Desktop>,
    mounts: &[&str],
) -> (LinkWorker, Receiver<()>) {
    let (woke_tx, woke) = unbounded();
    let worker = LinkWorker::spawn_with(
        checks(files, mounts),
        files.clone(),
        desktop,
        false,
        move || {
            let _ = woke_tx.send(());
        },
    );
    (worker, woke)
}

/// A desktop that names no app.
pub(super) fn no_desktop() -> Arc<dyn Desktop> {
    Arc::new(FakeDesktop::default())
}

/// The files of most tests: one that can hang, another on its mount, and one elsewhere.
pub(super) fn files() -> Arc<GatedFiles> {
    GatedFiles::with(&[
        ("/hung/x", Some(text())),
        ("/hung/y", Some(text())),
        ("/a.txt", Some(text())),
    ])
}

#[test]
fn a_hover_after_a_stuck_one_is_answered() {
    let files = files();
    let stuck = files.hang("/hung/x");
    let (mut worker, woke) = pooled(&files, no_desktop(), MOUNTS);
    worker.send(hover("/hung/x", 1));
    // Not queued together: the newer job would replace the older.
    stuck.await_entered();
    worker.send(hover("/a.txt", 2));
    assert_eq!(
        worker.recv_timeout(WAIT),
        Some(answer(2, Some(text()))),
        "answered while the gate is shut"
    );
    woke.recv_timeout(WAIT).expect("the answer's wake");
}

#[test]
fn a_second_file_on_the_stuck_mount_is_refused_at_once() {
    let files = files();
    files.link("/home/nfs", "/hung");
    let stuck = files.hang("/hung/x");
    let (mut worker, _woke) = pooled(&files, no_desktop(), MOUNTS);
    worker.send(hover("/hung/x", 1));
    stuck.await_entered();
    worker.send(hover("/hung/y", 2));
    assert_eq!(worker.recv_timeout(WAIT), Some(answer(2, None)));
    assert_eq!(files.asked("/hung/y"), 0, "the reader was not called");
    // Through a link from a healthy mount: the walk stops before it touches the stuck one.
    worker.send(hover("/home/nfs/y", 3));
    assert_eq!(worker.recv_timeout(WAIT), Some(answer(3, None)));
    assert_eq!(files.touches("/home/nfs"), 1, "the link itself was read");
    assert_eq!(files.touches("/hung/y"), 0, "nothing behind it was");
}

#[test]
fn a_late_answer_shows_when_the_pointer_still_waits() {
    let files = files();
    let stuck = files.hang("/hung/x");
    let (mut worker, woke) = pooled(&files, no_desktop(), MOUNTS);
    worker.send(hover("/hung/x", 1));
    stuck.await_entered();
    assert_eq!(
        worker.recv_timeout(2 * TIMEOUT),
        None,
        "nothing is answered by the deadline"
    );
    assert!(woke.is_empty());
    drop(stuck.open);
    assert_eq!(worker.recv_timeout(WAIT), Some(answer(1, Some(text()))));
    woke.recv_timeout(WAIT).expect("the late answer's wake");
    assert_eq!(files.inner.calls(), 1, "one read");
}

#[test]
fn going_back_to_a_stuck_file_waits_for_its_check() {
    let files = files();
    let stuck = files.hang("/hung/x");
    let (mut worker, _woke) = pooled(&files, no_desktop(), MOUNTS);
    worker.send(hover("/hung/x", 1));
    stuck.await_entered();
    worker.send(hover("/a.txt", 2));
    assert_eq!(worker.recv_timeout(WAIT), Some(answer(2, Some(text()))));
    worker.send(hover("/hung/x", 3));
    assert_eq!(
        worker.recv_timeout(TIMEOUT),
        None,
        "it waits for the check, and is not refused"
    );
    drop(stuck.open);
    assert_eq!(worker.recv_timeout(WAIT), Some(answer(3, Some(text()))));
    assert_eq!(files.asked("/hung/x"), 1, "asked about once");
    // Every earlier answer is in before this one's.
    worker.send(hover("/a.txt", 4));
    assert_eq!(
        worker.recv_timeout(WAIT),
        Some(answer(4, Some(text()))),
        "the first hover of the file got no answer of its own"
    );
}

#[test]
fn with_every_thread_stuck_file_hovers_are_refused_and_opens_run() {
    let paths: Vec<String> = (0..HOVER_THREADS).map(|n| format!("/m{n}/x")).collect();
    let mounts: Vec<String> = (0..HOVER_THREADS).map(|n| format!("/m{n}")).collect();
    let mut points: Vec<&str> = mounts.iter().map(String::as_str).collect();
    points.push("/");
    let files = GatedFiles::with(&[("/a.txt", Some(text()))]);
    let (mut worker, _woke) = pooled(&files, no_desktop(), &points);
    let mut stuck = Vec::new();
    for (n, path) in (1..).zip(&paths) {
        let hang = files.hang(path);
        worker.send(hover(path, n));
        hang.await_entered();
        stuck.push(hang);
    }
    worker.send(hover("/a.txt", 9));
    assert_eq!(
        worker.recv_timeout(WAIT),
        Some(answer(9, None)),
        "a healthy file is refused too"
    );
    assert_eq!(files.asked("/a.txt"), 0, "the reader was not called");
    worker.send(open_url_job("https://a.example/"));
    assert_eq!(
        worker.recv_timeout(WAIT),
        Some(opened_ok(Open::Url("https://a.example/".into())))
    );
}

#[test]
fn a_file_check_that_panics_is_answered_and_the_lane_runs_on() {
    let files = files();
    files.panic_at("/a.txt");
    let (mut worker, _woke) = pooled(&files, no_desktop(), MOUNTS);
    worker.send(hover("/a.txt", 1));
    assert_eq!(worker.recv_timeout(WAIT), Some(answer(1, None)));
    worker.send(hover("/hung/y", 2));
    assert_eq!(worker.recv_timeout(WAIT), Some(answer(2, Some(text()))));
}

/// A desktop whose `default_app` panics.
pub(super) struct PanicsOnDefaultApp;

impl Desktop for PanicsOnDefaultApp {
    fn open_url(&self, _url: &str, _failed: OnOpenerFailure) -> io::Result<()> {
        Ok(())
    }

    fn open_path(&self, _path: &Path, _failed: OnOpenerFailure) -> io::Result<()> {
        Ok(())
    }

    fn spawn_detached(&self, _argv: &[String], _failed: OnOpenerFailure) -> io::Result<()> {
        Ok(())
    }

    fn default_app(&self, mime: &str) -> Option<DesktopApp> {
        panic!("no app for {mime}");
    }

    fn file_type(&self, _path: &Path) -> Option<String> {
        None
    }
}

#[test]
fn a_panic_after_a_late_answer_stops_the_lane_and_wakes_the_window() {
    let files = files();
    let stuck = files.hang("/hung/x");
    let (mut worker, woke) = pooled(&files, Arc::new(PanicsOnDefaultApp), MOUNTS);
    worker.send(hover("/hung/x", 1));
    stuck.await_entered();
    assert_eq!(worker.recv_timeout(2 * TIMEOUT), None, "the check is late");
    assert!(worker.links.is_some());
    drop(stuck.open);
    woke.recv_timeout(WAIT)
        .expect("the links thread wakes the window as it stops");
    assert_eq!(worker.try_recv(), None, "a hover needs no failure");
    worker.send(hover("/a.txt", 2));
    assert!(worker.links.is_none(), "the links thread stopped");
    worker.send(open_url_job("https://a.example/"));
    assert_eq!(
        worker.recv_timeout(WAIT),
        Some(opened_ok(Open::Url("https://a.example/".into()))),
        "the open thread carries on"
    );
}

#[test]
fn the_threads_end_with_the_worker_while_a_check_is_stuck() {
    let files = files();
    let stuck = files.hang("/hung/x");
    let (mut worker, woke) = pooled(&files, no_desktop(), MOUNTS);
    worker.send(hover("/hung/x", 1));
    stuck.await_entered();
    assert_eq!(worker.recv_timeout(2 * TIMEOUT), None, "the check is late");
    drop(worker);
    // Each of the three threads holds the wake: its channel ends with the last of them.
    assert_eq!(
        woke.recv_timeout(WAIT),
        Err(crossbeam_channel::RecvTimeoutError::Disconnected),
        "every thread ended, and none answered"
    );
    drop(stuck);
}
