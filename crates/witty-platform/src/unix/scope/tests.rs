//! The held spawn with fake placements and real programs.

use std::io::ErrorKind;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;
use std::sync::mpsc;

use super::*;

/// Long enough that only a hang reaches it.
const HANG: Duration = Duration::from_secs(20);
const LABEL: ScopeLabel = ScopeLabel::Server;
/// Set in the child run of [`nothing_is_left_open`].
const ISOLATED: &str = "WITTY_PLATFORM_SCOPE_FDS_CHILD";

/// Scopes whose placement is a closure over the pid, counting the calls.
struct Fake<F> {
    place: F,
    calls: AtomicUsize,
}

impl<F: Fn(u32) -> Result<(), ScopeError> + Send + Sync> Fake<F> {
    fn new(place: F) -> Self {
        Self {
            place,
            calls: AtomicUsize::new(0),
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl<F: Fn(u32) -> Result<(), ScopeError> + Send + Sync> ProcessScopes for Fake<F> {
    fn place(&self, pid: u32, label: ScopeLabel, deadline: Instant) -> Result<(), ScopeError> {
        assert_eq!(label, LABEL);
        assert!(deadline <= Instant::now() + PLACE_LIMIT);
        self.calls.fetch_add(1, Ordering::SeqCst);
        (self.place)(pid)
    }
}

/// A program that leaves the file it returns, in `dir`.
fn marking(dir: &Path) -> (Command, PathBuf) {
    let marker = dir.join("ran");
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", ": > \"$0\""]).arg(&marker);
    (cmd, marker)
}

/// Waits until `happened`; false when it has not by [`HANG`].
fn within_hang(happened: impl Fn() -> bool) -> bool {
    let started = Instant::now();
    while !happened() {
        if started.elapsed() > HANG {
            return false;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    true
}

fn assert_runs(child: io::Result<Child>, marker: &Path) {
    assert!(child.unwrap().wait().unwrap().success());
    assert!(marker.exists());
}

#[test]
fn the_program_does_not_run_before_it_is_placed() {
    let dir = tempfile::tempdir().unwrap();
    let (mut cmd, marker) = marking(dir.path());
    let placed = Mutex::new(None);
    let scopes = Fake::new(|pid| {
        // Time for a program that is not held to run.
        std::thread::sleep(Duration::from_millis(100));
        *placed.lock().unwrap() = Some((pid, marker.exists()));
        Ok(())
    });
    let child = spawn_placed(&mut cmd, &scopes, LABEL, None).unwrap();
    assert_eq!(*placed.lock().unwrap(), Some((child.id(), false)));
    assert_runs(Ok(child), &marker);
}

#[test]
fn a_failed_placement_still_runs_the_program() {
    let dir = tempfile::tempdir().unwrap();
    let (mut cmd, marker) = marking(dir.path());
    let scopes = Fake::new(|_| Err(ScopeError::Refused));
    assert_runs(spawn_placed(&mut cmd, &scopes, LABEL, None), &marker);
    assert_eq!(scopes.calls(), 1);
}

#[test]
fn a_program_is_let_go_once_its_placement_has_ended() {
    let scopes = Fake::new(|_| Ok(()));
    // A child that is not let go waits for the whole limit every time; a busy machine does not.
    let released = (0..10).any(|_| {
        let started = Instant::now();
        let child = spawn_placed(&mut Command::new("/bin/true"), &scopes, LABEL, None);
        let took = started.elapsed();
        assert!(child.unwrap().wait().unwrap().success());
        took < HOLD_LIMIT
    });
    assert!(released);
}

#[test]
fn a_placement_that_panics_still_runs_the_program() {
    let dir = tempfile::tempdir().unwrap();
    let (mut cmd, marker) = marking(dir.path());
    let scopes = Fake::new(|_| panic!("a placement that panics, on purpose"));
    let child = spawn_placed(&mut cmd, &scopes, LABEL, None);
    assert_runs(child, &marker);
    assert_eq!(scopes.calls(), 1);
}

#[test]
fn a_missing_program_is_still_not_found() {
    let scopes = Fake::new(|_| Ok(()));
    let mut cmd = Command::new("/no/such/witty-program");
    let failed = spawn_placed(&mut cmd, &scopes, LABEL, None).unwrap_err();
    assert_eq!(failed.kind(), ErrorKind::NotFound);
}

#[test]
fn a_missing_folder_fails_without_placing() {
    let dir = tempfile::tempdir().unwrap();
    let (mut cmd, marker) = marking(dir.path());
    cmd.current_dir(dir.path().join("missing"));
    let scopes = Fake::new(|_| Ok(()));
    let failed = spawn_placed(&mut cmd, &scopes, LABEL, None).unwrap_err();
    assert_eq!(failed.kind(), ErrorKind::NotFound);
    assert_eq!(scopes.calls(), 0);
    assert!(!marker.exists());
}

#[test]
fn a_cancelled_hold_runs_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (mut cmd, marker) = marking(dir.path());
    let cancel = Arc::new(event().unwrap());
    let scopes = Fake::new(|pid| {
        signal(&cancel);
        // Not released before the child has ended and been reaped: only the cancel can have ended it.
        let gone = within_hang(|| !Path::new(&format!("/proc/{pid}")).exists());
        assert!(gone, "the cancelled child is still there");
        Ok(())
    });
    let failed = spawn_placed(&mut cmd, &scopes, LABEL, Some(Arc::clone(&cancel))).unwrap_err();
    assert_eq!(failed.raw_os_error(), Some(libc::ECANCELED));
    assert_eq!(scopes.calls(), 1);
    assert!(!marker.exists());
}

#[test]
fn a_start_cancelled_before_its_hold_is_not_placed() {
    let dir = tempfile::tempdir().unwrap();
    let (mut cmd, marker) = marking(dir.path());
    let cancel = Arc::new(event().unwrap());
    signal(&cancel);
    let scopes = Fake::new(|_| Ok(()));
    let failed = spawn_placed(&mut cmd, &scopes, LABEL, Some(cancel)).unwrap_err();
    assert_eq!(failed.raw_os_error(), Some(libc::ECANCELED));
    assert_eq!(scopes.calls(), 0);
    assert!(!marker.exists());
}

#[test]
fn a_cancel_wins_over_a_release() {
    let (release, cancel) = (event().unwrap(), event().unwrap());
    signal(&release);
    let verdict = |cancel: &OwnedFd| wait_held(release.as_raw_fd(), cancel.as_raw_fd(), HANG);
    assert_eq!(verdict(&cancel), Verdict::Run);
    signal(&cancel);
    assert_eq!(verdict(&cancel), Verdict::Cancel);
}

#[test]
fn the_child_lets_itself_go() {
    let dir = tempfile::tempdir().unwrap();
    let (mut cmd, marker) = marking(dir.path());
    let started = Instant::now();
    let ran_after = Mutex::new(None);
    let scopes = Fake::new(|_| {
        if within_hang(|| marker.exists()) {
            *ran_after.lock().unwrap() = Some(started.elapsed());
        }
        Ok(())
    });
    let child = spawn_placed(&mut cmd, &scopes, LABEL, None);
    let ran_after = ran_after.lock().unwrap().expect("ran while place blocked");
    assert!(ran_after >= HOLD_LIMIT, "{ran_after:?}");
    assert_runs(child, &marker);
}

#[test]
#[allow(unsafe_code)]
fn an_interrupted_hold_still_ends_on_time() {
    static INTERRUPTS: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn count(_: libc::c_int) {
        INTERRUPTS.fetch_add(1, Ordering::SeqCst);
    }
    let handler: extern "C" fn(libc::c_int) = count;
    // SAFETY: the handler only adds to an atomic, and nothing else in this test binary uses SIGUSR2.
    let before = unsafe { libc::signal(libc::SIGUSR2, handler as libc::sighandler_t) };
    assert_ne!(before, libc::SIG_ERR);

    let limit = Duration::from_millis(300);
    let (sender, receiver) = mpsc::channel();
    let release = event().unwrap();
    let held = std::thread::spawn(move || {
        // SAFETY: takes no argument and cannot fail.
        sender.send(unsafe { libc::pthread_self() }).unwrap();
        let started = Instant::now();
        let verdict = wait_held(release.as_raw_fd(), -1, limit);
        (verdict, started.elapsed())
    });
    let thread = receiver.recv().unwrap();
    let started = Instant::now();
    // Interrupted far more often than the limit is long, until it ends.
    while !held.is_finished() && started.elapsed() < HANG {
        // SAFETY: the thread is not joined before this loop ends, so its id is valid.
        unsafe { libc::pthread_kill(thread, libc::SIGUSR2) };
        std::thread::sleep(Duration::from_millis(1));
    }
    let (verdict, took) = held.join().unwrap();
    assert_eq!(verdict, Verdict::Run);
    assert!(took >= limit, "ended after {took:?}");
    assert!(took < HANG / 2, "ended after {took:?}");
    assert!(INTERRUPTS.load(Ordering::SeqCst) > 0);
}

#[test]
fn without_its_descriptors_the_program_just_starts() {
    let dir = tempfile::tempdir().unwrap();
    let (mut cmd, marker) = marking(dir.path());
    let scopes = Fake::new(|_| Ok(()));
    let no_hold = Err(io::Error::from_raw_os_error(libc::EMFILE));
    assert_runs(spawn_held(&mut cmd, &scopes, LABEL, no_hold), &marker);
    assert_eq!(scopes.calls(), 0);
}

/// How many eventfds this process has open.
fn open_events() -> usize {
    std::fs::read_dir("/proc/self/fd")
        .unwrap()
        .filter_map(|fd| std::fs::read_link(fd.unwrap().path()).ok())
        .filter(|target| target.to_string_lossy().contains("eventfd"))
        .count()
}

#[test]
fn nothing_is_left_open() {
    if std::env::var_os(ISOLATED).is_none() {
        // Descriptors belong to the whole process, so this runs in one where no other test does.
        let run = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "unix::scope::tests::nothing_is_left_open"])
            .env(ISOLATED, "1")
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&run.stdout);
        assert!(run.status.success() && out.contains("1 passed"), "{out}");
        return;
    }
    let mut cmd = Command::new("/bin/sh");
    // The standard input has to be listed too, or a listing that failed would look like one without eventfds.
    let listing = "fds=$(ls -l /proc/self/fd); echo \"$fds\" | grep ' 0 -> ' && ! echo \"$fds\" | grep eventfd";
    cmd.args(["-c", listing]);
    let scopes = Fake::new(|_| Ok(()));
    let mut child = spawn_placed(&mut cmd, &scopes, LABEL, None).unwrap();
    assert_eq!(open_events(), 0, "in this process");
    assert!(child.wait().unwrap().success(), "in the program");

    // The hook stays on `cmd`, and these now have the numbers its descriptors had.
    let reused = [event().unwrap(), event().unwrap(), event().unwrap()];
    assert!(cmd.status().unwrap().success(), "started again");
    for fd in &reused {
        let mut count = [0; 8];
        assert_eq!(rustix::io::read(fd, &mut count), Err(Errno::AGAIN));
    }
    assert_eq!(scopes.calls(), 1);
}
