//! An overdue file check in a core driven by hand, where each step is known: what it leaves behind, what its late
//! answer does, and what is cached. The same on the worker's threads is in `hung`; a file whose path cools down after
//! its late answer is in `cooling`.

use std::sync::atomic::AtomicU64;

use jetty_platform::probe::ProbeGuard;
use jetty_platform::probe::test_support::{TIMEOUT, advance, test_clock};

use super::super::checks::{HOVER_THREADS, HoverChecks, LateCheck};
use super::gated_files::{GatedFiles, Hang};
use super::hung::{MOUNTS, WAIT, answer, files, fixed, hover, no_desktop};
use super::*;

/// A core with checks, driven by hand: each late answer is taken when the test says.
struct Pooled {
    core: WorkerCore,
    late: Receiver<LateCheck>,
    /// What every call is given as the time.
    now: Instant,
    /// The guard's clock, which moves with `now`.
    clock: Arc<AtomicU64>,
}

impl Pooled {
    fn new(files: &Arc<GatedFiles>, desktop: Arc<dyn Desktop>, mounts: &[&str]) -> Self {
        let (now, clock) = test_clock();
        let guard = ProbeGuard::with_clock(fixed(mounts), Arc::clone(&now));
        let checks = HoverChecks::new(files.clone(), guard, TIMEOUT);
        let core = WorkerCore::new(files.clone(), desktop, false).with_checks(checks);
        Self {
            late: core.late_checks(),
            core,
            now: now(),
            clock,
        }
    }

    /// Moves the time on by `by`.
    fn pass(&mut self, by: Duration) {
        advance(&self.clock, by);
        self.now += by;
    }

    /// How many checks are overdue.
    fn overdue(&self) -> usize {
        self.core.checks.as_ref().expect("checks").overdue()
    }

    /// Hovers `path`, whose check is to hang at `hang`, and waits past the deadline.
    fn hangs(&mut self, path: &str, request: u32, hang: &Hang) {
        let before = self.overdue();
        assert_eq!(self.core.answer(hover(path, request), self.now), None);
        hang.await_entered();
        assert_eq!(self.overdue(), before + 1, "{path} is overdue");
    }

    /// Hovers a healthy `path`. A loaded machine may answer it late.
    fn answers(&mut self, path: &str, request: u32) -> Reply {
        self.core
            .answer(hover(path, request), self.now)
            .or_else(|| self.next_late())
            .expect("a reply")
    }

    /// Takes the next overdue check's answer, and passes by those used in time.
    fn next_late(&mut self) -> Option<Reply> {
        let before = self.overdue();
        loop {
            let late = self.late.recv_timeout(WAIT).expect("a late answer");
            let reply = self.core.late_answer(late, self.now);
            if self.overdue() < before {
                return reply;
            }
            assert_eq!(reply, None, "an answer used in time is not used again");
        }
    }

    /// Whether the cache holds something for `path`, a missing file included.
    fn cached(&self, path: &str) -> bool {
        self.core.facts.get(path, self.now).is_some()
    }
}

#[test]
fn a_late_answer_for_an_older_hover_is_only_cached() {
    let files = files();
    let stuck = files.hang("/hung/x");
    let mut p = Pooled::new(&files, no_desktop(), MOUNTS);
    p.hangs("/hung/x", 1, &stuck);
    assert_eq!(p.answers("/a.txt", 2), answer(2, Some(text())));
    assert_eq!(p.overdue(), 1, "still awaited");
    drop(stuck.open);
    assert_eq!(p.next_late(), None, "no one waits for it");
    assert_eq!(p.overdue(), 0);
    let reads = files.inner.calls();
    assert_eq!(p.answers("/hung/x", 3), answer(3, Some(text())));
    assert_eq!(files.inner.calls(), reads, "answered from the cache");
    assert_eq!(files.asked("/hung/x"), 1);
}

#[test]
fn a_newer_hover_takes_the_place_of_a_waiting_one_whatever_its_own_answer() {
    // Answered from the cache, then refused: the late answer must find no one waiting in either case.
    for (path, facts) in [("/a.txt", Some(text())), ("/hung/y", None)] {
        let files = files();
        let stuck = files.hang("/hung/x");
        let mut p = Pooled::new(&files, no_desktop(), MOUNTS);
        assert_eq!(p.answers("/a.txt", 1), answer(1, Some(text())));
        p.hangs("/hung/x", 2, &stuck);
        assert_eq!(p.answers(path, 3), answer(3, facts), "{path}");
        assert_eq!(files.asked("/hung/y"), 0);
        drop(stuck.open);
        assert_eq!(p.next_late(), None, "{path} took its place");
    }
}

#[test]
fn a_hover_that_joins_a_stuck_check_is_answered_under_its_own_request() {
    let files = files();
    let stuck = files.hang("/hung/x");
    let mut p = Pooled::new(&files, no_desktop(), MOUNTS);
    p.hangs("/hung/x", 1, &stuck);
    assert_eq!(p.core.answer(hover("/hung/x", 2), p.now), None);
    assert_eq!(p.overdue(), 1, "no second check");
    drop(stuck.open);
    assert_eq!(p.next_late(), Some(answer(2, Some(text()))));
    assert_eq!(files.asked("/hung/x"), 1);
}

#[test]
fn an_answer_that_has_arrived_is_used_by_the_next_hover_of_its_file() {
    let files = files();
    let stuck = files.hang("/hung/x");
    let mut p = Pooled::new(&files, no_desktop(), MOUNTS);
    p.hangs("/hung/x", 1, &stuck);
    drop(stuck.open);
    // Wait until it is in the channel, and leave it there.
    let late = p.late.recv_timeout(WAIT).expect("a late answer");
    let checks = p.core.checks.as_ref().expect("checks");
    checks.send_late(late);
    assert_eq!(
        p.core.answer(hover("/hung/x", 2), p.now),
        Some(answer(2, Some(text())))
    );
    assert_eq!(p.overdue(), 0);
    assert!(p.late.is_empty(), "answered once");
}

#[test]
fn a_refused_hover_is_not_cached() {
    let files = files();
    let stuck = files.hang("/hung/x");
    let mut p = Pooled::new(&files, no_desktop(), MOUNTS);
    p.hangs("/hung/x", 1, &stuck);
    assert_eq!(p.answers("/hung/y", 2), answer(2, None));
    assert!(!p.cached("/hung/y"), "a refusal says nothing of the file");
    assert_eq!(p.overdue(), 1, "a refusal leaves nothing overdue");
    // A walk refused at a step names no missing file either.
    files.link("/home/nfs", "/hung");
    assert_eq!(p.answers("/home/nfs/y", 3), answer(3, None));
    assert_eq!(files.asked("/home/nfs/y"), 1, "its walk ran");
    assert!(!p.cached("/home/nfs/y"));
    assert_eq!(p.overdue(), 1);
}

#[test]
fn a_check_that_panics_in_time_is_not_cached_nor_overdue() {
    let files = files();
    files.panic_at("/a.txt");
    let mut p = Pooled::new(&files, no_desktop(), MOUNTS);
    assert_eq!(p.answers("/a.txt", 1), answer(1, None));
    assert!(!p.cached("/a.txt"));
    assert_eq!(p.overdue(), 0);
}

#[test]
fn a_check_that_panics_late_answers_the_hover_and_is_not_cached() {
    let files = files();
    files.panic_at("/hung/x");
    let stuck = files.hang("/hung/x");
    let mut p = Pooled::new(&files, no_desktop(), MOUNTS);
    p.hangs("/hung/x", 1, &stuck);
    drop(stuck.open);
    assert_eq!(p.next_late(), Some(answer(1, None)));
    assert!(!p.cached("/hung/x"));
    assert_eq!(p.overdue(), 0, "the file can be asked about again");
}

#[test]
fn a_check_refused_late_answers_the_hover_and_is_not_cached() {
    let files = GatedFiles::with(&[("/m2/y", Some(text()))]);
    files.link("/m1/a", "/m2/y");
    let (at_link, behind) = (files.hang("/m1/a"), files.hang("/m2/z"));
    let mut p = Pooled::new(&files, no_desktop(), &["/", "/m1", "/m2"]);
    p.hangs("/m1/a", 1, &at_link);
    p.hangs("/m2/z", 2, &behind);
    assert_eq!(p.core.answer(hover("/m1/a", 3), p.now), None, "it joins");
    // The walk moves on, onto a mount another check is stuck on by now.
    drop(at_link.open);
    assert_eq!(p.next_late(), Some(answer(3, None)));
    assert_eq!(files.touches("/m2/y"), 0, "refused before the touch");
    assert!(!p.cached("/m1/a"));
    assert_eq!(p.overdue(), 1, "only the other check is");
}

#[test]
fn no_more_checks_are_overdue_than_threads_are_stuck() {
    let files = GatedFiles::with(&[]);
    let mounts: Vec<String> = (0..HOVER_THREADS).map(|n| format!("/m{n}")).collect();
    let points: Vec<&str> = mounts.iter().map(String::as_str).collect();
    let mut p = Pooled::new(&files, no_desktop(), &points);
    let mut stuck = Vec::new();
    for (n, mount) in (1..).zip(&mounts) {
        let path = format!("{mount}/x");
        let hang = files.hang(&path);
        p.hangs(&path, n, &hang);
        stuck.push(hang);
    }
    assert_eq!(p.answers("/a.txt", 8), answer(8, None));
    assert_eq!(p.overdue(), HOVER_THREADS);
    for (left, hang) in stuck.into_iter().enumerate() {
        drop(hang.open);
        assert_eq!(p.next_late(), None, "no one waits for it");
        assert_eq!(p.overdue(), HOVER_THREADS - 1 - left);
    }
}

/// A desktop that opens `path`, plain text, in a text app the editor table does not know.
fn opening(path: &str) -> Arc<FakeDesktop> {
    let desktop = FakeDesktop::default();
    desktop
        .apps
        .lock()
        .expect("apps lock")
        .push(("text/plain".into(), app("org.example.viewer.desktop", "V")));
    desktop
        .file_types
        .lock()
        .expect("file types lock")
        .push((path.into(), "text/plain".into()));
    Arc::new(desktop)
}

/// The desktop check `p` answers for a hover of `path` that asks for one.
fn verdict(p: &mut Pooled, path: &str) -> DesktopCheck {
    let job = Job::Facts {
        term: TerminalId::from(1),
        request: 1,
        path: path.into(),
        desktop_check: true,
    };
    match p.core.answer(job, p.now).or_else(|| p.next_late()) {
        Some(Reply::Facts { facts, desktop, .. }) => {
            assert_eq!(facts, Some(text()));
            desktop
        }
        other => panic!("a facts reply, not {other:?}"),
    }
}

#[test]
fn a_hovers_head_is_read_at_the_canonical_path() {
    let files = files();
    files.link("/home/l", "/a.txt");
    let mut p = Pooled::new(&files, opening("/home/l"), MOUNTS);
    assert_eq!(verdict(&mut p, "/home/l"), DesktopCheck::Opens);
}

#[test]
fn a_head_that_hangs_leaves_the_desktop_check_unmade() {
    let files = files();
    let mut p = Pooled::new(&files, opening("/a.txt"), MOUNTS);
    // The facts are cached, so the next touch is the head's.
    assert!(matches!(p.answers("/a.txt", 1), Reply::Facts { .. }));
    let stuck = files.hang("/a.txt");
    assert_eq!(verdict(&mut p, "/a.txt"), DesktopCheck::NotAsked);
    stuck.await_entered();
    assert_eq!(p.overdue(), 0, "no hover waits for a head");
}

mod cooling;
