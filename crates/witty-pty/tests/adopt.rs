//! Taking over a terminal a crashed server left (ADR-0037): the program and its PTY were started by someone
//! else (here the test, standing in for the old server and the keeper), and the adopted terminal reads,
//! writes, resizes and ends it with the same machinery as a spawned one. Its exit code comes from the keeper.
#![allow(clippy::expect_used)]

mod common;

use std::io::Read;
use std::os::fd::{AsFd, OwnedFd};
use std::time::{Duration, Instant};

use common::{Call, ID, TestSink, screen, wait_until};
use crossbeam_channel::{Receiver, Sender, unbounded};
use portable_pty::{Child, CommandBuilder, PtySize, native_pty_system};
use witty_core::TerminalId;
use witty_platform::{ProcessHandle, dup_master_fd, pty_size, set_pty_size};
use witty_pty::{EXIT_CODE_WAIT, PtySpawner};
use witty_term::ports::{AdoptSpec, EmulatorSettings, TerminalIo, TerminalSpawner};
use witty_term::{EventBatch, TermState};

/// How long a test waits for something another thread does before failing.
const PATIENCE: Duration = Duration::from_secs(10);

/// A program on a PTY nobody reads, as a crashed server leaves it: the keeper's copies of the master and of a
/// pidfd, and its exit code channel.
struct Orphaned {
    spec: AdoptSpec,
    /// The keeper's own copy of the master.
    master: OwnedFd,
    /// The program; the test reaps it, as the keeper would.
    child: Box<dyn Child + Send + Sync>,
    /// Where the keeper sends the exit code.
    exit: Sender<Option<i32>>,
}

/// `argv` started on a new `cols` x `rows` PTY, left for a server to take over.
fn orphan(argv: &[&str], cols: u16, rows: u16) -> Orphaned {
    let pair = native_pty_system()
        .openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .expect("open a pty");
    let mut cmd = CommandBuilder::new(argv[0]);
    cmd.args(&argv[1..]);
    let child = pair.slave.spawn_command(cmd).expect("start the program");
    drop(pair.slave);
    let pid = child.process_id().expect("a pid");
    let pidfd = ProcessHandle::open(pid)
        .and_then(|p| p.try_clone())
        .expect("a pidfd");
    let master = dup_master_fd(&*pair.master).expect("the keeper's copy");
    let adopted = dup_master_fd(&*pair.master).expect("the copy handed over");
    let (exit, exit_rx) = unbounded();
    Orphaned {
        spec: AdoptSpec {
            master: adopted,
            pidfd,
            pid,
            emulator: EmulatorSettings {
                scrollback: 100,
                ..EmulatorSettings::default()
            },
            exit: exit_rx,
            paused: false,
            screen: None,
            now: std::time::Instant::now(),
        },
        master,
        child,
        exit,
    }
}

/// Reads the keeper's copy of the master (blocking) until `needle` has come, as the old server read it.
fn read_until(master: &OwnedFd, needle: &str) {
    let mut file = std::fs::File::from(master.try_clone().expect("dup"));
    let mut seen = Vec::new();
    let mut buf = [0u8; 256];
    while !String::from_utf8_lossy(&seen).contains(needle) {
        let n = file.read(&mut buf).expect("read the pty");
        assert!(n > 0, "the pty ended before {needle:?}");
        seen.extend_from_slice(&buf[..n]);
    }
}

/// Adopts `spec` as terminal [`ID`], reporting to a new sink.
fn adopt(
    spec: AdoptSpec,
) -> (
    Box<dyn TerminalIo>,
    std::sync::Arc<TestSink>,
    Receiver<Option<i32>>,
) {
    let (sink, exited, _events) = TestSink::new();
    let io = PtySpawner
        .adopt(TerminalId::from(ID), spec, sink.clone())
        .expect("adopt");
    (io, sink, exited)
}

/// Waits for the program to exit and returns its exit code, as the keeper reports it.
fn reap(child: &mut Box<dyn Child + Send + Sync>) -> Option<i32> {
    let status = child.wait().expect("wait");
    if status.signal().is_some() {
        None
    } else {
        i32::try_from(status.exit_code()).ok()
    }
}

#[test]
fn an_adopted_pty_reads_writes_and_resizes() {
    let Orphaned {
        spec,
        master,
        mut child,
        exit,
    } = orphan(&["cat"], 90, 20);
    let pid = spec.pid;
    let (io, _sink, exited) = adopt(spec);

    // Its size is the PTY's; its screen starts blank.
    assert_eq!(io.shared().with(|s| s.size()), (90, 20));
    assert_eq!(screen(&*io).trim(), "");
    assert_eq!(io.shell_pid(), pid);
    assert_eq!(io.foreground_pid(), Some(pid));
    assert!(io.foreground_is_shell());

    io.write(b"ping\n".to_vec());
    wait_until("cat's echo", PATIENCE, || {
        screen(&*io).matches("ping").count() == 2
    });

    io.shared().with(|s| io.resize(s, 100, 30)).expect("resize");
    assert_eq!(pty_size(master.as_fd()).expect("size"), (100, 30));
    assert_eq!(io.shared().with(|s| s.size()), (100, 30));

    // The kill hangs the program up through the pidfd, as a spawned terminal's does.
    io.kill();
    let code = reap(&mut child);
    exit.send(code).expect("the reader waits for the code");
    assert_eq!(exited.recv_timeout(PATIENCE).expect("exited"), code);
}

#[test]
fn an_adopted_terminal_tells_its_program_to_redraw() {
    // The trap is set before the program says it is ready, and the old server read that.
    let mut o = orphan(
        &[
            "sh",
            "-c",
            "trap 'echo redraw-$((1+1))' WINCH; echo ready; while :; do sleep 0.05; done",
        ],
        80,
        24,
    );
    read_until(&o.master, "ready");
    let (io, _sink, _exited) = adopt(o.spec);
    wait_until("the program's redraw", PATIENCE, || {
        screen(&*io).contains("redraw-2")
    });
    io.kill();
    reap(&mut o.child);
}

#[test]
fn an_adopted_terminal_reports_the_keepers_exit_code() {
    let Orphaned {
        spec,
        master: _master,
        mut child,
        exit,
    } = orphan(
        &["sh", "-c", "stty -echo; read x; echo bye; exit 7"],
        80,
        24,
    );
    let (io, sink, exited) = adopt(spec);
    io.write(b"go\n".to_vec());
    let code = reap(&mut child);
    assert_eq!(code, Some(7));
    exit.send(code).expect("the reader waits for the code");
    assert_eq!(exited.recv_timeout(PATIENCE).expect("exited"), Some(7));
    // Once, after the last output.
    assert!(screen(&*io).contains("bye"));
    let calls = sink.calls();
    assert_eq!(calls.last(), Some(&Call::Exited(Some(7))));
    assert_eq!(
        calls
            .iter()
            .filter(|c| matches!(c, Call::Exited(_)))
            .count(),
        1
    );
}

#[test]
fn an_adopted_terminal_without_a_code_reports_none_after_the_wait() {
    let Orphaned {
        spec,
        master: _master,
        mut child,
        exit,
    } = orphan(&["sh", "-c", "stty -echo; read x; exit 3"], 80, 24);
    let (io, sink, exited) = adopt(spec);
    io.write(b"go\n".to_vec());
    reap(&mut child);
    let ended = Instant::now();
    // The keeper says nothing, but is still there.
    let code = exited
        .recv_timeout(EXIT_CODE_WAIT + PATIENCE)
        .expect("exited");
    assert_eq!(code, None);
    let waited = ended.elapsed();
    assert!(
        waited + Duration::from_millis(100) >= EXIT_CODE_WAIT,
        "reported after {waited:?}, before the wait was up"
    );
    assert_eq!(sink.calls().last(), Some(&Call::Exited(None)));
    drop(exit);
}

#[test]
fn an_adopted_terminal_whose_keeper_is_gone_reports_none_at_once() {
    let Orphaned {
        spec,
        master: _master,
        mut child,
        exit,
    } = orphan(&["sh", "-c", "stty -echo; read x; exit 3"], 80, 24);
    let (io, _sink, exited) = adopt(spec);
    drop(exit);
    io.write(b"go\n".to_vec());
    reap(&mut child);
    let ended = Instant::now();
    assert_eq!(exited.recv_timeout(PATIENCE).expect("exited"), None);
    assert!(ended.elapsed() < EXIT_CODE_WAIT, "{:?}", ended.elapsed());
}

#[test]
fn an_adopted_terminal_starts_with_its_screen() {
    // The old server's screen: some history, colour, and a prompt with the cursor after it.
    let mut old = TermState::with_kitty_keyboard(80, 24, 100, true);
    let mut events = EventBatch::new();
    for i in 0..30 {
        old.feed(
            format!("line {i}\r\n").as_bytes(),
            Instant::now(),
            &mut events,
        );
    }
    old.feed(
        b"\x1b[1;32mbuilt in 3s\x1b[0m\r\n$ ",
        Instant::now(),
        &mut events,
    );
    let mut o = orphan(&["cat"], 80, 24);
    o.spec.screen = Some(old.state_as_vt());
    o.spec.paused = true;
    let (io, _sink, _exited) = adopt(o.spec);

    // Already there when the adoption returns, its reader still paused.
    assert_eq!(screen(&*io), old.viewport_text());
    assert_eq!(io.shared().with(|s| s.cursor()), old.cursor());
    assert_eq!(io.shared().with(|s| s.state_as_vt()), old.state_as_vt());

    // Resumed, it runs on from there.
    io.resume();
    io.write(b"ping\n".to_vec());
    wait_until("cat's echo after the prompt", PATIENCE, || {
        screen(&*io).contains("$ ping")
    });
    io.kill();
    reap(&mut o.child);
}

/// A screen that begins a synchronized update holds the frame from the `now` the caller handed over, not from a
/// reading of the clock made on the way: an hour ahead of the real clock, the deadline is that `now` plus a second.
#[test]
fn an_adopted_terminal_parses_its_screen_at_the_now_handed_over() {
    let now = Instant::now() + Duration::from_secs(3600);
    let mut o = orphan(&["cat"], 80, 24);
    o.spec.screen = Some(b"\x1b[?2026h".to_vec());
    o.spec.paused = true;
    o.spec.now = now;
    let (io, _sink, _exited) = adopt(o.spec);
    assert_eq!(
        io.shared().with(|s| s.sync_deadline()),
        Some(now + Duration::from_secs(1))
    );
    io.kill();
    reap(&mut o.child);
}

#[test]
fn real_pty_terminal_contract() {
    witty_pty::testing::conformance::spawner(&PtySpawner, None);
}

/// The old server may have stopped between a resize and its report, so the new one sends the size, with the pixels
/// the PTY kept, once it reads the terminal.
#[test]
fn an_adopted_subscriber_is_told_its_size_when_the_reader_resumes() {
    let mut old = TermState::with_kitty_keyboard(80, 24, 100, true);
    old.feed(b"\x1b[?2048h", Instant::now(), &mut EventBatch::new());
    let mut o = orphan(
        &[
            "sh",
            "-c",
            "stty raw -echo; echo ready; exec tr '\\033t' 'E\\n'",
        ],
        80,
        24,
    );
    read_until(&o.master, "ready");
    set_pty_size(o.master.as_fd(), 80, 24, Some((720, 408))).expect("pixels");
    o.spec.screen = Some(old.state_as_vt());
    o.spec.paused = true;
    let (io, _sink, _exited) = adopt(o.spec);
    assert_eq!(io.shared().with(|s| s.text_pixels()), Some((720, 408)));
    io.resume();
    wait_until("the size report", PATIENCE, || {
        screen(&*io).contains("E[48;24;80;408;720")
    });
    io.kill();
    reap(&mut o.child);
}
