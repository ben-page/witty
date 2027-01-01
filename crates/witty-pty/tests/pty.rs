//! Integration tests against real PTYs.
#![allow(clippy::expect_used)]

mod common;

use std::os::fd::AsFd;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use common::{ID, TestSink, screen, start, start_sized, start_with, wait_until};
use crossbeam_channel::{Sender, unbounded};
use witty_core::TerminalId;
use witty_platform::{ProcessHandle, ProcessScopes, ScopeError, ScopeLabel, Signal, Waker};
use witty_pty::{KILL_GRACE, PAUSE_WAIT, PtySpawner, ScopedPtySpawner, TerminalHandle};
use witty_term::TermEvent;
use witty_term::ports::{
    EmulatorSettings, PtyError, SpawnSpec, TerminalIo, TerminalSink, TerminalSpawner,
};

/// Pauses `io` as an upgrade does: asks, then waits for the park until `PAUSE_WAIT` from now.
fn pause(io: &dyn TerminalIo) -> Result<(), PtyError> {
    io.begin_pause();
    io.await_pause(Instant::now() + PAUSE_WAIT)
}

#[test]
fn echo_output_reaches_state() {
    let h = start(&["sh", "-c", "printf hi"]);
    wait_until("row 0 to start with hi", Duration::from_secs(2), || {
        screen(&*h.io).starts_with("hi")
    });
}

#[test]
fn writer_delivers_input() {
    let h = start(&["sh", "-c", "stty -echo; read x; printf 'got:%s' \"$x\""]);
    h.io.write(b"ping\n".to_vec());
    wait_until("input echoed by program", Duration::from_secs(2), || {
        screen(&*h.io).contains("got:ping")
    });
}

#[test]
fn large_paste_into_flooding_program_does_not_deadlock() {
    // `yes` floods output and never reads stdin: a big paste fills the tty input buffer.
    // Writing input on the thread that drains PTY output would block it forever.
    let h = start(&["sh", "-c", "stty raw -echo; yes"]);
    wait_until("flood to start", Duration::from_secs(30), || {
        h.sink.damaged.load(Ordering::SeqCst) > 0
    });
    // 512 KiB into a program that never reads fills the tty input queue (about 4 KiB) at once, so
    // no wait is needed. The deadline only a real deadlock reaches; load merely slows the rate.
    h.io.write(b"x\n".repeat(256 * 1024));
    // Wait for progress, not a rate. A deadlock stops output for good; a slow
    // reader only slows it: damage is signalled once per batch (up to 1 MiB
    // of `yes` output), which is about 3 a second in an unoptimized build and
    // fewer on a loaded machine. Two more batches can't be one already in
    // flight finishing; the generous timeout only bounds a real hang.
    let before = h.sink.damaged.load(Ordering::SeqCst);
    wait_until(
        "output to keep flowing after the paste",
        Duration::from_secs(30),
        || h.sink.damaged.load(Ordering::SeqCst) >= before + 2,
    );
    h.io.kill();
}

/// Diagnostic for issue #12: runs the flood-paste scenario for 20 s and reports damage-signal gaps.
#[test]
#[ignore = "diagnostic: 20 s; run with --ignored --nocapture"]
fn large_paste_flood_progress_trace() {
    let h = start(&["sh", "-c", "stty raw -echo; yes"]);
    wait_until("flood to start", Duration::from_secs(5), || {
        h.sink.damaged.load(Ordering::SeqCst) > 0
    });
    let paste_at = Instant::now();
    h.io.write(b"x\n".repeat(256 * 1024));
    std::thread::sleep(Duration::from_secs(20));
    let stamps = h.sink.stamps.lock().expect("stamps").clone();
    let (mut longest, mut at) = (Duration::ZERO, Duration::ZERO);
    for w in stamps.windows(2) {
        let gap = w[1] - w[0];
        if gap > longest {
            longest = gap;
            at = w[0].saturating_duration_since(paste_at);
        }
    }
    // The trailing gap counts too: a stall that never ends has no closing signal.
    if let Some(last) = stamps.last() {
        let tail = last.elapsed();
        if tail > longest {
            longest = tail;
            at = last.saturating_duration_since(paste_at);
        }
    }
    eprintln!(
        "signals={} longest gap={longest:?} starting {at:?} after the paste",
        stamps.len()
    );
    if longest > Duration::from_secs(3) {
        for entry in std::fs::read_dir("/proc/self/task")
            .expect("task dir")
            .flatten()
        {
            let p = entry.path();
            let rd = |n: &str| {
                std::fs::read_to_string(p.join(n))
                    .unwrap_or_default()
                    .trim()
                    .to_string()
            };
            eprintln!(
                "gap thread {} comm={} wchan={}",
                entry.file_name().to_string_lossy(),
                rd("comm"),
                rd("wchan")
            );
        }
    }
    h.io.kill();
}

#[test]
fn exit_reported_with_code() {
    let h = start(&["sh", "-c", "exit 3"]);
    let code = h
        .exited
        .recv_timeout(Duration::from_secs(3))
        .expect("exited");
    assert_eq!(code, Some(3));
    assert!(h.exited.recv_timeout(Duration::from_millis(200)).is_err());
}

#[test]
fn killed_by_signal_reports_none() {
    let h = start(&["sh", "-c", "echo ready; sleep 30"]);
    wait_until("the program to start", Duration::from_secs(5), || {
        screen(&*h.io).contains("ready")
    });
    h.io.kill();
    h.io.kill(); // idempotent
    let code = h
        .exited
        .recv_timeout(Duration::from_secs(3))
        .expect("exited");
    assert_eq!(code, None);
}

#[test]
fn foreground_is_shell_false_while_sleep_runs() {
    let h = start(&["sh", "-i"]);
    wait_until("shell to be foreground", Duration::from_secs(2), || {
        h.io.foreground_is_shell()
    });
    h.io.write(b"sleep 2\n".to_vec());
    wait_until(
        "sleep to take the foreground",
        Duration::from_secs(1),
        || !h.io.foreground_is_shell(),
    );
    wait_until(
        "shell to regain the foreground",
        Duration::from_secs(3),
        || h.io.foreground_is_shell(),
    );
    h.io.kill();
}

/// A program that replaced the shell keeps its pid, and another shell that did is still a shell; once the process has
/// ended nothing replaced it.
#[test]
fn shell_replaced_sees_a_program_the_shell_execed() {
    let h = start(&["sh", "-i"]);
    h.io.write(b"exec bash --norc\n".to_vec());
    h.io.write(b"echo SHELL-$BASH\n".to_vec());
    wait_until("bash to run", Duration::from_secs(5), || {
        screen(&*h.io).lines().any(|l| l.starts_with("SHELL-/"))
    });
    assert!(!h.io.shell_replaced(), "bash is a shell");
    h.io.write(b"exec cat\n".to_vec());
    wait_until("cat to replace it", Duration::from_secs(5), || {
        h.io.shell_replaced()
    });
    assert_eq!(h.io.foreground_pid(), Some(h.io.shell_pid()));
    h.io.kill();
    h.exited
        .recv_timeout(Duration::from_secs(5))
        .expect("exited");
    assert!(!h.io.shell_replaced(), "the process has ended");
}

/// A stand-in program: `/proc` has the name and the arguments of the one in front, and it reads the terminal or it
/// does not.
#[test]
fn the_front_command_is_read_with_its_arguments() {
    let dir = tempfile::tempdir().expect("test directory");
    let ssh = dir.path().join("ssh");
    // `wait` leaves its input alone, so both looks find it as it was started.
    std::fs::write(&ssh, "#!/bin/sh\necho ready\nsleep 60 &\nwait\n").expect("write the script");
    std::fs::set_permissions(&ssh, std::os::unix::fs::PermissionsExt::from_mode(0o700))
        .expect("make it executable");
    for (input, stdin_is_terminal) in [("", true), ("</dev/null", false)] {
        let line = format!("exec '{}' build-box {input}", ssh.display());
        let h = start(&["sh", "-c", &line]);
        wait_until("the program to run", Duration::from_secs(5), || {
            screen(&*h.io).contains("ready")
        });
        let pid = h.io.foreground_pid().expect("a process in front");
        let read = |name: &'static str| h.io.foreground_command(pid, &move |n| n == name);
        assert_eq!(read("vim"), None, "another name is wanted");
        let command = read("ssh").expect("a program in front");
        assert_eq!(command.name, "ssh");
        let args = command.args_of("ssh").expect("ssh in its own arguments");
        assert_eq!(args, ["build-box"]);
        assert_eq!(command.stdin_is_terminal, stdin_is_terminal, "{input:?}");
        let own = || h.io.foreground_command(std::process::id(), &|_| true);
        let own_name = own().expect("this test's process").name;
        assert_ne!(own_name, "ssh", "the process asked for is the one read");
        h.io.kill();
        h.exited
            .recv_timeout(Duration::from_secs(5))
            .expect("exited");
        assert_eq!(read("ssh"), None, "the process has ended");
        assert_eq!(own(), None, "nor is any other process read then");
    }
}

#[test]
fn foreground_pid_follows_child() {
    // `exec` keeps the pid, so the printed `$$` is the shell's real pid.
    let h = start(&["sh", "-c", "echo shellpid=$$; exec sh -i"]);
    let mut shell = 0u32;
    wait_until("the shell to print its pid", Duration::from_secs(2), || {
        screen(&*h.io)
            .lines()
            .find_map(|l| l.strip_prefix("shellpid="))
            .and_then(|n| n.trim().parse().ok())
            .is_some_and(|n| {
                shell = n;
                true
            })
    });
    wait_until("shell to be foreground", Duration::from_secs(2), || {
        h.io.foreground_is_shell()
    });
    assert_eq!(h.io.foreground_pid(), Some(shell));
    h.io.write(b"sleep 5\r".to_vec());
    // The child takes the foreground before it execs, still named `sh`.
    wait_until(
        "sleep to take the foreground",
        Duration::from_secs(2),
        || {
            let child = h.io.foreground_pid().filter(|p| *p != shell);
            child
                .and_then(witty_platform::proc_identity)
                .is_some_and(|id| id.name == "sleep")
        },
    );
    h.io.kill();
}

#[test]
fn shell_pid_is_the_started_process_and_the_prompt_foreground() {
    // `exec` keeps the pid, so the printed `$$` is the started process's pid.
    let h = start(&["sh", "-c", "echo shellpid=$$; exec sh -i"]);
    let mut shell = 0u32;
    wait_until("the shell to print its pid", Duration::from_secs(2), || {
        screen(&*h.io)
            .lines()
            .find_map(|l| l.strip_prefix("shellpid="))
            .and_then(|n| n.trim().parse().ok())
            .is_some_and(|n| {
                shell = n;
                true
            })
    });
    assert_eq!(h.io.shell_pid(), shell);
    wait_until("shell to be foreground", Duration::from_secs(2), || {
        h.io.foreground_pid() == Some(h.io.shell_pid())
    });
    h.io.kill();
}

#[test]
fn damaged_is_coalesced() {
    let bytes = 1_000_000usize;
    let h = start(&["sh", "-c", "head -c 1000000 /dev/zero | tr '\\0' y"]);
    h.exited
        .recv_timeout(Duration::from_secs(10))
        .expect("exited");
    let n = h.sink.damaged.load(Ordering::SeqCst);
    assert!(n > 0, "no damage reported");
    assert!(n < bytes / 4096, "damaged called {n} times");
}

#[test]
fn resize_reaches_pty_and_state() {
    // The program reports the PTY size after the resize landed.
    let h = start_sized(&["sh", "-c", "read x; stty size"], 80, 24);
    h.io.shared()
        .with(|s| h.io.resize(s, 100, 30))
        .expect("resize");
    h.io.write(b"\n".to_vec());
    wait_until("PTY size reported", Duration::from_secs(2), || {
        screen(&*h.io).contains("30 100")
    });
}

#[test]
fn title_event_is_delivered_and_query_reply_goes_to_pty() {
    // OSC 2 title -> events(); DSR cursor-position query -> reply written back to the program.
    let h = start(&[
        "sh",
        "-c",
        "stty raw -echo; printf '\\033]2;hello\\007\\033[6n'; dd bs=1 count=6 2>/dev/null | od -c | head -1",
    ]);
    let ev = h
        .events
        .recv_timeout(Duration::from_secs(2))
        .expect("events");
    assert!(ev.contains(&TermEvent::Title("hello".into())));
    wait_until("DSR reply echoed", Duration::from_secs(3), || {
        screen(&*h.io).contains("033")
    });
}

#[test]
fn empty_shell_is_an_error() {
    let (sink, _exited, _events) = TestSink::new();
    assert!(
        PtySpawner
            .spawn(TerminalId::from(ID), SpawnSpec::default(), sink)
            .is_err()
    );
}

#[test]
fn background_job_does_not_block_exit() {
    // A background job keeps the slave open, so the master never sees EOF.
    let h = start(&["sh", "-i"]);
    wait_until("shell to be foreground", Duration::from_secs(2), || {
        h.io.foreground_is_shell()
    });
    h.io.write(b"sleep 30 & exit\n".to_vec());
    h.exited
        .recv_timeout(Duration::from_secs(3))
        .expect("exited despite background job");
}

#[test]
fn kill_escalates_when_hup_ignored() {
    // The marker prints after the trap is set, so SIGHUP is ignored from here on.
    let h = start(&["sh", "-c", "trap '' HUP; echo ready; sleep 30"]);
    wait_until("the trap to be set", Duration::from_secs(5), || {
        screen(&*h.io).contains("ready")
    });
    let sent = Instant::now();
    h.io.kill();
    let code = h
        .exited
        .recv_timeout(KILL_GRACE + Duration::from_secs(5))
        .expect("exited");
    assert_eq!(code, None);
    let waited = sent.elapsed();
    assert!(
        waited >= KILL_GRACE,
        "SIGHUP alone ended the child after {waited:?}, before the {KILL_GRACE:?} grace"
    );
}

#[test]
fn reply_flood_is_bounded() {
    // The program floods DA/DSR queries and never reads its stdin, so replies pile up.
    let (sink, _exited, _events) = TestSink::new();
    let spec = SpawnSpec {
        shell: vec![
            "sh".into(),
            "-c".into(),
            "stty raw -echo; while :; do printf '\\033[c\\033[6n'; done".into(),
        ],
        cols: 80,
        rows: 24,
        emulator: EmulatorSettings {
            colors: None,
            scrollback: 100,
            ..EmulatorSettings::default()
        },
        ..SpawnSpec::default()
    };
    let h = TerminalHandle::spawn(TerminalId::from(ID), spec, sink).expect("spawn");
    let mut max = 0;
    wait_until("the first reply to queue", Duration::from_secs(10), || {
        max = max.max(h.pending_reply_bytes());
        max > 0
    });
    // Only now sample the bound, for a window in which the flood keeps going. The 1 s window is
    // time-based on purpose: "the bound is never passed" is a negative property, so no event can
    // end the sampling; a longer window only makes the check stronger.
    let end = Instant::now() + Duration::from_secs(1);
    wait_until("the sampling window", Duration::from_secs(10), || {
        max = max.max(h.pending_reply_bytes());
        Instant::now() >= end
    });
    assert!(max <= 64 * 1024, "pending replies reached {max} bytes");
}

/// The one writer of a FIFO that a test's processes read (`cat`) instead of sleeping: opened
/// before the terminal is spawned, so however the test ends (a panic before a pid is known, or
/// the test process dying) the kernel closes it and they see EOF and exit.
struct Lifeline {
    fifo: std::path::PathBuf,
    _file: std::fs::File,
    _dir: tempfile::TempDir,
}

impl Lifeline {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let fifo = dir.path().join("lifeline");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("run mkfifo");
        assert!(made.success(), "mkfifo failed");
        // Read and write: opening a FIFO so never waits for the other end (Linux), and std opens
        // it close-on-exec, so no child inherits a writer.
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&fifo)
            .expect("open the lifeline");
        Self {
            fifo,
            _file: file,
            _dir: dir,
        }
    }
}

/// A process that holds a terminal's slave open after its shell is gone: it ignores SIGHUP and
/// never reads the tty. Killed on drop; its lifeline ends it however the test ends.
struct SlaveHolder {
    pidfd: ProcessHandle,
    _lifeline: Lifeline,
}

impl Drop for SlaveHolder {
    fn drop(&mut self) {
        let _ = self.pidfd.send_signal(Signal::Kill);
    }
}

/// What a process's stdout is, read from `/proc`.
fn stdout_of(pid: u32) -> std::path::PathBuf {
    std::fs::read_link(format!("/proc/{pid}/fd/1")).expect("read the process's stdout link")
}

/// A terminal whose program never reads and whose slave a background process holds open after
/// the shell has gone, with its writer blocked on a full tty input queue. With
/// `shell_ignores_hup`, the shell outlives SIGHUP and ends only at the kill's SIGKILL.
fn blocked_writer(
    shell_ignores_hup: bool,
) -> (
    TerminalHandle,
    crossbeam_channel::Receiver<Option<i32>>,
    std::thread::JoinHandle<()>,
    SlaveHolder,
) {
    let lifeline = Lifeline::new();
    let (sink, exited, _events) = TestSink::new();
    // The holder ignores SIGHUP (the session leader's exit sends the foreground group one); its
    // stdout and stderr are the slave. It prints its own pid once it ignores the signal: a pid the
    // shell printed could be read, and the shell ended, before then. The `sh` it becomes keeps
    // ignoring it, and `$$` there is its own pid (in a subshell, `$$` is the shell's). Neither it
    // nor the shell ever reads the tty: both read the lifeline, so they end when the test does.
    // The period ends the pid, so a half-parsed line is never taken for it.
    let trap = if shell_ignores_hup {
        "trap '' HUP; "
    } else {
        ""
    };
    let script = format!(
        "stty -echo; {trap}(trap '' HUP; exec sh -c 'echo \"holder=$$.\"; exec cat \"$1\"' sh \"$1\") & \
         exec cat \"$1\""
    );
    let spec = SpawnSpec {
        shell: vec![
            "sh".into(),
            "-c".into(),
            script,
            "sh".into(),
            lifeline.fifo.to_str().expect("a UTF-8 temp path").into(),
        ],
        cols: 80,
        rows: 24,
        emulator: EmulatorSettings {
            colors: None,
            scrollback: 100,
            ..EmulatorSettings::default()
        },
        ..SpawnSpec::default()
    };
    let h = TerminalHandle::spawn(TerminalId::from(ID), spec, sink).expect("spawn");
    let mut pid = None;
    wait_until("the holder's pid", Duration::from_secs(10), || {
        let text = screen(&h);
        pid = text
            .split_once("holder=")
            .and_then(|(_, rest)| rest.split_once('.'))
            .and_then(|(digits, _)| digits.parse::<u32>().ok());
        pid.is_some()
    });
    let pid = pid.expect("parsed above");
    let holder = SlaveHolder {
        pidfd: ProcessHandle::open(pid).expect("open the holder's pidfd"),
        _lifeline: lifeline,
    };
    assert_eq!(
        stdout_of(pid),
        stdout_of(h.shell_pid()),
        "the holder holds the terminal's slave"
    );
    let writer = h.take_writer_thread().expect("the writer thread");
    // Far more than the tty input queue (4 KiB) and the PTY buffer (64 KiB) hold: nothing reads
    // it, so the writer blocks.
    h.write(b"x\n".repeat(256 * 1024));
    (h, exited, writer, holder)
}

#[test]
fn dropping_the_terminal_ends_a_blocked_writer() {
    // The shell ignores SIGHUP, so it lives until the kill's SIGKILL, `KILL_GRACE` after the
    // drop, and the reader cannot have woken the writer before then: only the drop can.
    let (h, exited, writer, holder) = blocked_writer(true);
    drop(h);
    wait_until(
        "the writer thread to end after the drop",
        Duration::from_secs(5),
        || writer.is_finished(),
    );
    assert!(
        exited.try_recv().is_err(),
        "the writer ended only after the shell exited: the reader woke it, not the drop"
    );
    assert!(
        !holder.pidfd.has_exited(),
        "the slave was still held when the writer ended"
    );
}

#[test]
fn the_shell_exiting_ends_a_blocked_writer() {
    let (h, exited, writer, holder) = blocked_writer(false);
    // SIGHUP ends the shell; the handle (and its sender to the writer) stays alive.
    h.kill();
    exited
        .recv_timeout(Duration::from_secs(5))
        .expect("the shell exited");
    wait_until(
        "the writer thread to end after the shell exited",
        Duration::from_secs(5),
        || writer.is_finished(),
    );
    assert!(
        !holder.pidfd.has_exited(),
        "the slave was still held when the writer ended"
    );
    drop(h);
}

struct PanicSink {
    exited_tx: Sender<Option<i32>>,
}

impl TerminalSink for PanicSink {
    fn damaged(&self, _t: TerminalId) {
        panic!("injected sink panic");
    }
    fn events(&self, _t: TerminalId, _ev: Vec<TermEvent>) {}
    fn exited(&self, _t: TerminalId, code: Option<i32>) {
        let _ = self.exited_tx.send(code);
    }
}

#[test]
fn reader_panic_kills_child_and_reports_exit_once() {
    let (exited_tx, exited) = unbounded();
    let spec = SpawnSpec {
        shell: vec!["sh".into(), "-c".into(), "printf hi; sleep 30".into()],
        cols: 80,
        rows: 24,
        emulator: EmulatorSettings {
            colors: None,
            scrollback: 100,
            ..EmulatorSettings::default()
        },
        ..SpawnSpec::default()
    };
    let _h = PtySpawner
        .spawn(
            TerminalId::from(ID),
            spec,
            Arc::new(PanicSink { exited_tx }),
        )
        .expect("spawn");
    let code = exited.recv_timeout(Duration::from_secs(3)).expect("exited");
    assert_eq!(code, None);
    assert!(exited.recv_timeout(Duration::from_millis(200)).is_err());
}

#[test]
fn cwd_follows_the_shell_without_osc7() {
    // `sh` reports nothing (no OSC 7): the folder comes from /proc.
    let h = start(&["sh"]);
    wait_until("a starting folder", Duration::from_secs(2), || {
        h.io.cwd().is_some()
    });
    let tmp = std::fs::canonicalize("/tmp").expect("canonical /tmp");
    h.io.write(b"cd /tmp\n".to_vec());
    wait_until("the shell to cd", Duration::from_secs(2), || {
        h.io.cwd().as_deref() == tmp.to_str()
    });
    h.io.kill();
    h.exited
        .recv_timeout(Duration::from_secs(5))
        .expect("exited");
    assert_eq!(h.io.cwd(), None, "no folder once the shell is gone");
}

#[test]
fn cwd_is_canonical_is_false_once_the_program_ended() {
    let h = start(&["sh"]);
    assert!(h.io.cwd_is_canonical());
    h.io.kill();
    h.exited
        .recv_timeout(Duration::from_secs(5))
        .expect("exited");
    assert!(!h.io.cwd_is_canonical());
}

fn spec_in(shell: &[&str], cwd: Option<String>) -> SpawnSpec {
    SpawnSpec {
        shell: shell.iter().map(|s| (*s).to_string()).collect(),
        cwd,
        cols: 80,
        rows: 24,
        emulator: EmulatorSettings {
            colors: None,
            scrollback: 100,
            ..EmulatorSettings::default()
        },
        ..SpawnSpec::default()
    }
}

fn spawn_result(
    spec: SpawnSpec,
) -> Result<Box<dyn witty_term::ports::TerminalIo>, witty_term::ports::PtyError> {
    let (sink, _, _) = TestSink::new();
    PtySpawner.spawn(TerminalId::from(ID), spec, sink)
}

#[test]
fn the_child_sees_term_program_witty() {
    let mut spec = spec_in(
        &["sh", "-c", "printf 'tp=%s;%s' \"$TERM_PROGRAM\" \"$TERM\""],
        None,
    );
    spec.env = vec![("TERM_PROGRAM".into(), "other".into())];
    let h = common::start_spec(spec);
    wait_until("the variables", Duration::from_secs(2), || {
        screen(&*h.io).contains("tp=witty;xterm-256color")
    });
}

#[test]
fn relative_program_and_profile_shell_use_the_child_environment() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::os::unix::fs::symlink("/bin/sh", dir.path().join("relative")).expect("symlink");
    for program in ["./relative", "relative"] {
        let mut spec = spec_in(
            &[
                program,
                "-c",
                r#"test -t 0 && test -t 1 && test -t 2 && printf 'shell=%s;' "$SHELL""#,
            ],
            Some(dir.path().to_str().expect("utf-8").into()),
        );
        spec.env = vec![
            ("PATH".into(), ".".into()),
            ("SHELL".into(), "/custom/shell".into()),
        ];
        let h = common::start_spec(spec);
        wait_until("the child environment", Duration::from_secs(2), || {
            screen(&*h.io).contains("shell=/custom/shell;")
        });
    }
}

#[test]
fn a_missing_folder_is_an_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    let gone = dir.path().join("gone");
    let spec = spec_in(
        &["sh", "-c", "true"],
        Some(gone.to_str().expect("utf-8").into()),
    );
    match spawn_result(spec) {
        Err(witty_term::ports::PtyError::NotAFolder { path, .. }) => assert_eq!(path, gone),
        Err(other) => panic!("wrong error: {other}"),
        Ok(_) => panic!("a missing folder spawned"),
    }
}

#[test]
fn a_path_that_names_a_file_is_an_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("f");
    std::fs::write(&file, b"x").expect("write");
    let spec = spec_in(
        &["sh", "-c", "true"],
        Some(file.to_str().expect("utf-8").into()),
    );
    assert!(matches!(
        spawn_result(spec),
        Err(witty_term::ports::PtyError::NotAFolder { .. })
    ));
}

#[test]
fn a_folder_is_where_the_shell_starts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let real = std::fs::canonicalize(dir.path()).expect("canonicalize");
    let spec = spec_in(
        &["sh", "-c", "printf 'at=%s;' \"$(pwd -P)\""],
        Some(real.to_str().expect("utf-8").into()),
    );
    let h = common::start_spec(spec);
    let want = format!("at={};", real.display());
    wait_until("the folder", Duration::from_secs(2), || {
        screen(&*h.io).replace('\n', "").contains(&want)
    });
}

#[test]
fn no_folder_starts_in_the_home_folder() {
    let home =
        witty_platform::home_dir().expect("needs HOME or a home folder in the user database");
    let home = std::fs::canonicalize(home).expect("needs an accessible home folder");
    let h = common::start_spec(spec_in(
        &["sh", "-c", "printf 'at=%s;' \"$(pwd -P)\""],
        None,
    ));
    let want = format!("at={};", home.display());
    wait_until("the home folder", Duration::from_secs(2), || {
        screen(&*h.io).replace('\n', "").contains(&want)
    });
}

/// Whether descriptor `fd` of this process is close-on-exec, from `/proc/self/fdinfo` (its `flags` field, in
/// octal, holds `O_CLOEXEC`).
fn close_on_exec(fd: &std::os::fd::OwnedFd) -> bool {
    use std::os::fd::AsRawFd;
    const O_CLOEXEC: u32 = 0o2_000_000;
    let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{}", fd.as_raw_fd()))
        .expect("read fdinfo");
    let flags = info
        .lines()
        .find_map(|l| l.strip_prefix("flags:"))
        .and_then(|f| u32::from_str_radix(f.trim(), 8).ok())
        .expect("fdinfo has flags");
    flags & O_CLOEXEC != 0
}

#[test]
fn keeper_fds_are_close_on_exec_copies_of_the_master_and_the_process() {
    let h = start(&[
        "sh",
        "-c",
        "stty -echo; read x; printf 'got:%s' \"$x\"; sleep 30",
    ]);
    let (master, pidfd) = h.io.keeper_fds().expect("the keeper's copies");
    assert!(
        close_on_exec(&master),
        "the master copy leaks into children"
    );
    assert!(close_on_exec(&pidfd), "the pidfd copy leaks into children");

    // The master copy is the terminal's: what is written to it is the program's input.
    std::io::Write::write_all(&mut std::fs::File::from(master), b"ping\n").expect("write");
    wait_until("input through the copy", Duration::from_secs(5), || {
        screen(&*h.io).contains("got:ping")
    });

    // The pidfd copy names the terminal's process.
    let process = ProcessHandle::from_owned(pidfd);
    assert!(!process.has_exited());
    h.io.kill();
    assert!(
        process
            .wait_exit(KILL_GRACE + Duration::from_secs(5))
            .expect("wait"),
        "the copy does not name the killed process"
    );
}

/// How long a pause test waits for something another thread or the program does before failing.
const PATIENCE: Duration = Duration::from_secs(10);

#[test]
fn a_paused_terminal_reads_nothing_until_resumed() {
    let dir = tempfile::tempdir().expect("a folder");
    let written = dir.path().join("written");
    // The file is made only after the output's write returned, so the output is in the PTY by then.
    let script = format!(
        "stty -echo; echo ready; read x; echo \"got-$x\"; : > '{}'; read y",
        written.display()
    );
    let h = start(&["sh", "-c", &script]);
    wait_until("the program to start", PATIENCE, || {
        screen(&*h.io).contains("ready")
    });
    pause(&*h.io).expect("the reader parks");
    // Input still reaches the program, and it answers while nothing reads.
    h.io.write(b"go\n".to_vec());
    wait_until("the program's answer", PATIENCE, || written.exists());
    let (master, _pidfd) = h.io.keeper_fds().expect("copies");
    assert!(
        witty_platform::wait_readable(&master, Some(Duration::ZERO)).expect("poll"),
        "the answer waits in the PTY"
    );
    assert!(!screen(&*h.io).contains("got-go"), "read while paused");

    h.io.resume();
    wait_until("the answer, read after the resume", PATIENCE, || {
        screen(&*h.io).contains("got-go")
    });
    assert_eq!(screen(&*h.io).matches("got-go").count(), 1, "read once");
    h.io.kill();
}

#[test]
fn a_dropped_paused_terminal_still_ends_and_reports_its_exit() {
    let h = start(&["sh", "-c", "echo ready; sleep 30"]);
    wait_until("the program to start", PATIENCE, || {
        screen(&*h.io).contains("ready")
    });
    pause(&*h.io).expect("the reader parks");
    pause(&*h.io).expect("a second pause returns at once");
    let exited = h.exited;
    drop(h.io);
    assert_eq!(exited.recv_timeout(PATIENCE).expect("exited"), None);
}

#[test]
fn a_terminal_whose_reader_ended_pauses_at_once() {
    let h = start(&["sh", "-c", "exit 0"]);
    h.exited.recv_timeout(PATIENCE).expect("exited");
    let asked = Instant::now();
    pause(&*h.io).expect("nothing reads");
    assert!(
        asked.elapsed() < Duration::from_secs(1),
        "{:?}",
        asked.elapsed()
    );
    h.io.resume();
}

/// A program that does not read its input leaves a paste waiting in the terminal's writer, and the terminal says so
/// (`input_waiting`) for as long as it waits; once the program reads, every byte reaches it and the writer is idle.
#[test]
fn input_waits_while_the_program_does_not_read_it() {
    const PASTE: usize = 256 * 1024;
    let dir = tempfile::tempdir().expect("a folder");
    let (go, out) = (dir.path().join("go"), dir.path().join("out"));
    // Raw mode: nothing is cut at a line's end, every byte is read as written. The program reads only once `go`
    // exists.
    let script = format!(
        "stty raw -echo; echo ready; while [ ! -e '{}' ]; do sleep 0.05; done; head -c {PASTE} > '{}'; echo finished",
        go.display(),
        out.display()
    );
    let h = start(&["sh", "-c", &script]);
    wait_until("the program to start", PATIENCE, || {
        screen(&*h.io).contains("ready")
    });
    assert!(!h.io.input_waiting(), "nothing was written yet");
    // Far more than the tty input queue (4 KiB) and the PTY buffer (64 KiB) hold.
    h.io.write(vec![b'p'; PASTE]);
    std::thread::sleep(Duration::from_millis(300));
    assert!(h.io.input_waiting(), "the paste waits in the writer");

    std::fs::write(&go, b"").expect("go");
    wait_until("the program to read the paste", PATIENCE, || {
        screen(&*h.io).contains("finished")
    });
    assert_eq!(
        std::fs::metadata(&out).expect("out").len(),
        PASTE as u64,
        "every byte reached the program"
    );
    assert!(!h.io.input_waiting(), "the writer is idle");
    h.io.kill();
}

/// The program reads its size from its input: no signal, and no output that would wake the reader.
#[test]
fn a_resize_reaches_an_idle_program_in_band() {
    // ESC is shown as E, and each report ends its line.
    let h = start(&[
        "sh",
        "-c",
        "trap '' WINCH; stty raw -echo; printf '\\033[?2048h'; exec tr '\\033t' 'E\\n'",
    ]);
    wait_until("the first report", Duration::from_secs(5), || {
        screen(&*h.io).contains("E[48;24;80;0;0")
    });
    let resize = |cols, rows, cell: (u16, u16)| {
        // The reader looks at the foreground job up to 200 ms after output. Past that only a wake brings it back.
        std::thread::sleep(Duration::from_millis(500));
        h.io.shared()
            .with(|s| {
                s.set_cell_pixels(cell.0, cell.1);
                h.io.resize(s, cols, rows)
            })
            .expect("resize");
    };
    resize(100, 30, (9, 18));
    wait_until("the resize", Duration::from_secs(5), || {
        screen(&*h.io).contains("E[48;30;100;540;900")
    });
    resize(100, 30, (10, 20));
    wait_until("the new cell size", Duration::from_secs(5), || {
        screen(&*h.io).contains("E[48;30;100;600;1000")
    });
    h.io.kill();
}

/// Scopes whose placement is a closure.
struct FakeScopes<F>(F);

impl<F> ProcessScopes for FakeScopes<F>
where
    F: Fn(u32, ScopeLabel, Instant) -> Result<(), ScopeError> + Send + Sync,
{
    fn place(&self, pid: u32, label: ScopeLabel, deadline: Instant) -> Result<(), ScopeError> {
        (self.0)(pid, label, deadline)
    }
}

/// A spawner whose programs `place` places.
fn scoped(
    place: impl Fn(u32, ScopeLabel, Instant) -> Result<(), ScopeError> + Send + Sync + 'static,
) -> ScopedPtySpawner {
    ScopedPtySpawner::new(Arc::new(FakeScopes(place)))
}

#[test]
fn a_scoped_terminal_is_placed_under_its_own_id() {
    let (placed_tx, placed) = unbounded();
    let spawner = scoped(move |pid, label, _| {
        placed_tx.send((pid, label)).expect("the test listens");
        Ok(())
    });
    let h = start_with(&spawner, spec_in(&["sh"], None));
    let label = ScopeLabel::Terminal(TerminalId::from(ID));
    assert_eq!(
        placed.try_iter().collect::<Vec<_>>(),
        [(h.io.shell_pid(), label)]
    );
}

#[test]
fn a_scoped_terminal_whose_placement_fails_still_answers() {
    let spawner = scoped(|_, _, _| Err(ScopeError::NoBus));
    let shell = ["sh", "-c", "stty -echo; read x; printf 'got:%s' \"$x\""];
    let h = start_with(&spawner, spec_in(&shell, None));
    h.io.write(b"ping\n".to_vec());
    wait_until("the program to answer", Duration::from_secs(5), || {
        screen(&*h.io).contains("got:ping")
    });
}

#[test]
fn cancelling_a_held_start_ends_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let ran = dir.path().join("ran");
    let cancel = Waker::new().expect("a waker");
    let cancelled = cancel.as_fd().try_clone_to_owned().expect("its copy");
    let (ended_tx, ended) = unbounded();
    let spawner = scoped(move |pid, _, deadline| {
        let program = ProcessHandle::open(pid).expect("the held program");
        cancel.wake();
        let left = deadline.saturating_duration_since(Instant::now());
        let gone = program.wait_exit(left).expect("wait for the program");
        ended_tx.send(gone).expect("the test listens");
        Ok(())
    });
    let spec = SpawnSpec {
        cancelled: Some(Arc::new(cancelled)),
        ..spec_in(
            &["sh", "-c", ": > \"$0\"", ran.to_str().expect("utf-8")],
            None,
        )
    };
    let (sink, exited, _events) = TestSink::new();
    let started = spawner.spawn(TerminalId::from(ID), spec, sink);
    assert_eq!(
        ended.try_iter().collect::<Vec<_>>(),
        [true],
        "ended while held"
    );
    assert!(started.is_err(), "a cancelled start gave a terminal");
    assert!(!ran.exists(), "the program ran");
    assert!(exited.is_empty(), "sink notified for a failed start");
}

#[test]
fn scoped_pty_terminal_contract() {
    witty_pty::testing::conformance::spawner(&scoped(|_, _, _| Ok(())), None);
}
