//! [`EchoOff`] in a process outside its terminal's foreground process group.
//!
//! The kernel stops such a process only on its controlling terminal, and only if its group is not orphaned, so each
//! test runs itself twice more: as a *shell*, the leader of a new session with a pty as its controlling terminal, and
//! as the shell's *job*, in a process group of its own. The job does the checking. Both children die with the thread
//! that started them, and [`Reaped`] kills and reaps them before that on every path.

use std::fs::File;
use std::io::{Read as _, Seek as _};
use std::os::unix::process::CommandExt as _;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use rustix::process::{
    Pid, WaitId, WaitIdOptions, WaitIdStatus, getppid, ioctl_tiocsctty, setsid, waitid,
};
use witty_platform::die_with_parent;

use super::tests::{local_modes, pty};
use super::*;

/// Set to [`SHELL`] or [`JOB`] in the runs a test starts of itself.
const ROLE: &str = "WITTY_LATENCY_PROBE_TTY_ROLE";
const SHELL: &str = "shell";
const JOB: &str = "job";
/// What a job prints once its checks have passed: a filter that matches no test also exits 0.
const CHECKED: &str = "the job checked its terminal";

/// How long a job may take. The shell gets twice that, so it reports a stuck job before it counts as stuck itself.
const BOUND: Duration = Duration::from_secs(30);

#[test]
fn a_probe_in_the_background_is_refused_not_stopped() {
    let name = "a_probe_in_the_background_is_refused_not_stopped";
    run_in_a_session(name, false, || {
        let error = EchoOff::controlling_terminal().expect_err("the terminal is not the job's");
        assert!(error.to_string().contains("background"), "{error}");
        assert!(local_modes(&dev_tty()).contains(LocalModes::ECHO));
    });
}

#[test]
fn a_guard_dropped_in_the_background_leaves_the_terminal_alone() {
    let name = "a_guard_dropped_in_the_background_leaves_the_terminal_alone";
    run_in_a_session(name, true, || {
        let tty = dev_tty();
        let guard = EchoOff::controlling_terminal()
            .expect("in the foreground")
            .expect("a terminal");
        let flags = rustix::io::fcntl_getfd(&guard.tty).expect("F_GETFD");
        assert!(flags.contains(rustix::io::FdFlags::CLOEXEC));
        // Back to the shell, whose group has its pid, as after Ctrl-Z and `bg`.
        termios::tcsetpgrp(&tty, getppid().expect("the shell")).expect("tcsetpgrp");
        drop(guard);
        assert!(!local_modes(&tty).contains(LocalModes::ECHO));
    });
}

/// Runs `job` in the job's process, which is in the foreground at first if `foreground`, and checks that it ended by
/// itself. `name` is the calling test's.
fn run_in_a_session(name: &str, foreground: bool, job: impl FnOnce()) {
    match std::env::var(ROLE).ok().as_deref() {
        Some(SHELL) => shell(name, foreground),
        Some(JOB) => {
            // Ends when the shell has placed the job in the foreground or left it in the background.
            std::io::stdin()
                .read_to_end(&mut Vec::new())
                .expect("the shell's go");
            job();
            println!("{CHECKED}");
        }
        _ => {
            let (_master, slave) = pty();
            let mut output = tempfile::tempfile().expect("a file for the output");
            let to_output = |output: &File| Stdio::from(output.try_clone().expect("dup"));
            let mut shell = Reaped::start(
                rerun(name, SHELL)
                    .stdin(slave)
                    .stdout(to_output(&output))
                    .stderr(to_output(&output)),
            );
            let ended = shell.ended(BOUND * 2);
            drop(shell);
            let mut text = String::new();
            output.rewind().expect("rewind");
            output.read_to_string(&mut text).expect("the output");
            let status = ended.expect("the shell's run got stuck");
            assert_eq!(status.exit_status(), Some(0), "{text}");
            assert!(text.contains(CHECKED), "{text}");
        }
    }
}

/// The shell's run: takes the pty on stdin as its session's terminal, runs the job and fails if it did not exit with 0.
fn shell(name: &str, foreground: bool) {
    setsid().expect("setsid");
    let tty = std::io::stdin();
    ioctl_tiocsctty(&tty).expect("TIOCSCTTY");
    let mut job = Reaped::start(rerun(name, JOB).stdin(Stdio::piped()).process_group(0));
    if foreground {
        termios::tcsetpgrp(&tty, Pid::from_child(&job.0)).expect("tcsetpgrp");
    }
    drop(job.0.stdin.take());
    let status = job.ended(BOUND).expect("the job got stuck");
    assert_eq!(
        status.stopping_signal(),
        None,
        "the job was stopped by this signal"
    );
    assert_eq!(status.exit_status(), Some(0), "the job failed");
}

/// This test binary, running only the test `name`, in `role`.
fn rerun(name: &str, role: &str) -> Command {
    let mut cmd = Command::new(std::env::current_exe().expect("the test binary"));
    cmd.args([
        "--exact",
        &format!("tty::background_tests::{name}"),
        "--nocapture",
    ])
    .env(ROLE, role);
    die_with_parent(&mut cmd);
    cmd
}

fn dev_tty() -> OwnedFd {
    rustix::fs::open(
        "/dev/tty",
        OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .expect("the session's terminal")
}

/// A child that is killed, even while stopped, and reaped when dropped.
struct Reaped(Child);

impl Reaped {
    fn start(cmd: &mut Command) -> Self {
        Self(cmd.spawn().expect("the test binary runs"))
    }

    /// How the child ended or was stopped, or `None` if it did neither within `bound`; then it is killed. An ended child
    /// is left for the drop to reap.
    fn ended(&mut self, bound: Duration) -> Option<WaitIdStatus> {
        let pid = Pid::from_child(&self.0);
        let (sender, receiver) = mpsc::channel();
        let waiter = std::thread::spawn(move || {
            let options = WaitIdOptions::EXITED | WaitIdOptions::STOPPED | WaitIdOptions::NOWAIT;
            let _ = sender.send(waitid(WaitId::Pid(pid), options));
        });
        let ended = receiver.recv_timeout(bound);
        if ended.is_err() {
            // Ends the waiter too.
            let _ = self.0.kill();
        }
        waiter.join().expect("the waiter");
        ended.ok()?.expect("waitid")
    }
}

impl Drop for Reaped {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
