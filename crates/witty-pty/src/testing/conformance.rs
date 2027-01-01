//! Shared terminal port tests. A shell and a script answer the same two lines,
//! one before handoff and one after. Each spawner also runs the handle suite.

#![allow(clippy::expect_used, reason = "test helpers assert the port contracts")]

use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, unbounded};
use witty_core::{ForegroundCommand, TerminalId};
use witty_platform::{ProcessHandle, pty_size};
use witty_term::TermEvent;
use witty_term::ports::{
    AdoptSpec, EmulatorSettings, PtyError, SpawnSpec, TerminalIo, TerminalSink, TerminalSpawner,
};

use super::terminal::PID_BASE;
use super::{ScriptedSpawner, TerminalScript};

const WAIT: Duration = Duration::from_secs(20);
const INITIAL: (u16, u16) = (93, 27);
// The scripted adapter takes over at 80 x 24.
const RESIZED: (u16, u16) = (80, 24);

#[derive(Debug, PartialEq)]
enum Call {
    Changed,
    Exited(Option<i32>),
}

struct Sink(TerminalId, Sender<Call>);

impl TerminalSink for Sink {
    fn damaged(&self, id: TerminalId) {
        assert_eq!(id, self.0);
        let _ = self.1.send(Call::Changed);
    }

    fn events(&self, id: TerminalId, events: Vec<TermEvent>) {
        assert_eq!(id, self.0);
        assert!(!events.is_empty(), "empty terminal event batch");
        let _ = self.1.send(Call::Changed);
    }

    fn exited(&self, id: TerminalId, code: Option<i32>) {
        assert_eq!(id, self.0);
        let _ = self.1.send(Call::Exited(code));
    }
}

fn sink(id: TerminalId) -> (Arc<dyn TerminalSink>, Receiver<Call>) {
    let (tx, rx) = unbounded();
    (Arc::new(Sink(id, tx)), rx)
}

/// Checks a live shell's identity, its command, resize under the caller's lock and a pause cycle.
/// Supply its script for a terminal without a real PTY.
///
/// # Panics
/// On a disagreement with the emulator, the PTY or the keeper copy contract.
pub fn terminal_io<T: TerminalIo + ?Sized>(
    io: &T,
    size: (u16, u16),
    script: Option<&TerminalScript>,
) {
    assert_eq!(
        io.shared().with(|s| s.size()),
        size,
        "initial terminal size"
    );
    let pid = io.shell_pid();
    assert_ne!(pid, 0);
    assert_eq!(io.foreground_pid(), Some(pid));
    assert!(io.foreground_is_shell());
    if let Some(script) = script {
        script.set_foreground_command(Some(ForegroundCommand {
            name: "sh".into(),
            argv: vec!["sh".into()],
            stdin_is_terminal: true,
        }));
    }
    assert_eq!(io.foreground_command(pid, &|_| false), None, "not wanted");
    let front = io
        .foreground_command(pid, &|_| true)
        .expect("a program in front");
    assert!(!front.name.is_empty() && !front.argv.is_empty());
    assert!(front.stdin_is_terminal);
    if let Some(script) = script {
        assert!(pid > 1 << 22, "a scripted pid could name a Linux process");
        assert_eq!(
            io.keeper_fds().expect_err("no descriptors").kind(),
            io::ErrorKind::Unsupported
        );
        assert_eq!(script.shared().with(|s| s.size()), size);
    } else {
        let (master, _pidfd) = io.keeper_fds().expect("keeper copies");
        assert_eq!(pty_size(master.as_fd()).expect("initial PTY size"), size);
    }
    io.shared()
        .with(|s| io.resize(s, RESIZED.0, RESIZED.1))
        .expect("resize");
    assert_eq!(io.shared().with(|s| s.size()), RESIZED, "resized emulator");
    if let Some(script) = script {
        assert_eq!(script.shared().with(|s| s.size()), RESIZED);
    } else {
        let (master, _pidfd) = io.keeper_fds().expect("keeper copies");
        assert_eq!(pty_size(master.as_fd()).expect("PTY size"), RESIZED);
    }
    assert_eq!(io.shell_pid(), pid);
    io.begin_pause();
    io.await_pause(Instant::now() + WAIT).expect("park reader");
    if let Some(script) = script {
        assert!(script.is_paused(), "reader did not pause");
    }
    io.resume();
    if let Some(script) = script {
        assert!(!script.is_paused(), "reader did not resume");
    }
}

fn command() -> SpawnSpec {
    SpawnSpec {
        cols: INITIAL.0,
        rows: INITIAL.1,
        shell: vec![
            "sh".into(),
            "-c".into(),
            r#"read a; echo "first-$a-$$"; read b; echo "second-$b-$$"; exit 7"#.into(),
        ],
        ..SpawnSpec::default()
    }
}

fn exchange(
    io: &dyn TerminalIo,
    script: Option<&TerminalScript>,
    line: &str,
    step: &str,
) -> String {
    let input = format!("{line}\n").into_bytes();
    io.write(input.clone());
    let reply = format!("{step}-{line}-{}", io.shell_pid());
    if let Some(script) = script {
        assert_eq!(script.take_written(), input);
        script.output(format!("{reply}\r\n").as_bytes());
    }
    reply
}

fn screen(io: &dyn TerminalIo) -> String {
    io.shared().with(|s| s.viewport_text())
}

fn stand_ins() -> (OwnedFd, OwnedFd) {
    let (r, w) = io::pipe().expect("stand-in descriptors");
    (r.into(), w.into())
}

fn handoff(io: &dyn TerminalIo, exit: Receiver<Option<i32>>) -> AdoptSpec {
    io.begin_pause();
    io.await_pause(Instant::now() + WAIT).expect("park reader");
    let (master, pidfd) = match io.keeper_fds() {
        Err(e) if e.kind() == io::ErrorKind::Unsupported => stand_ins(),
        result => result.expect("keeper copies"),
    };
    AdoptSpec {
        master,
        pidfd,
        pid: io.shell_pid(),
        emulator: EmulatorSettings::default(),
        exit,
        screen: Some(io.shared().with(|s| s.state_as_vt())),
        paused: true,
        now: Instant::now(),
    }
}

fn exited(calls: &Receiver<Call>) {
    let deadline = Instant::now() + WAIT;
    loop {
        if let Call::Exited(code) = calls.recv_deadline(deadline).expect("terminal exit") {
            assert_eq!(code, Some(7));
            return;
        }
    }
}

fn rejected(
    result: Result<Box<dyn TerminalIo>, PtyError>,
    calls: &Receiver<Call>,
    id: TerminalId,
) -> PtyError {
    let Err(err) = result else {
        panic!("expected a refusal");
    };
    let (PtyError::Io { id: failed, .. }
    | PtyError::Pty { id: failed, .. }
    | PtyError::EmptyShell { id: failed }) = &err
    else {
        panic!("unexpected refusal: {err}");
    };
    assert_eq!(*failed, id, "wrong terminal in refusal");
    assert!(calls.is_empty(), "sink notified for a failed start");
    err
}

/// Checks refusal with inert descriptors. A scripted spawner must first
/// be set to refuse adoption of `id`.
///
/// # Panics
/// If the spawner accepts the terminal, names another ID or reports an event.
pub fn rejected_adoption<T: TerminalSpawner + ?Sized>(spawner: &T, id: TerminalId) -> PtyError {
    let (master, pidfd) = stand_ins();
    let spec = AdoptSpec {
        master,
        pidfd,
        pid: PID_BASE,
        emulator: EmulatorSettings::default(),
        exit: unbounded().1,
        screen: None,
        paused: false,
        now: Instant::now(),
    };
    let (sink, calls) = sink(id);
    rejected(spawner.adopt(id, spec, sink), &calls, id)
}

fn refusals<T: TerminalSpawner + ?Sized>(spawner: &T, scripts: Option<&ScriptedSpawner>) {
    let id = TerminalId::from(32);
    let bad_program = "/dev/null";
    if let Some(s) = scripts {
        s.refuse(bad_program);
        s.refuse_adoption(id);
    }
    let (sink, calls) = sink(id);
    let spec = SpawnSpec {
        shell: vec![bad_program.into()],
        ..command()
    };
    rejected(spawner.spawn(id, spec, sink), &calls, id);
    rejected_adoption(spawner, id);
}

/// Exercises a fresh spawner and the handles it returns. Supply the
/// underlying scripted spawner for a fake, or None for a PTY.
///
/// # Panics
/// On a failed start, lost input or state, incorrect takeover or exit report.
pub fn spawner<T: TerminalSpawner + ?Sized>(spawner: &T, scripts: Option<&ScriptedSpawner>) {
    let id = TerminalId::from(31);
    let script = || scripts.map(|s| s.terminal(id).expect("script for this terminal"));
    let (old_sink, old_calls) = sink(id);
    let old = spawner.spawn(id, command(), old_sink).expect("spawn");
    let before = script();
    let first = exchange(&*old, before.as_ref(), "one", "first");
    let deadline = Instant::now() + WAIT;
    loop {
        assert_eq!(
            old_calls.recv_deadline(deadline),
            Ok(Call::Changed),
            "first reply"
        );
        if screen(&*old).contains(&first) {
            break;
        }
    }
    terminal_io(&*old, INITIAL, before.as_ref());

    let (code, exit) = unbounded();
    let spec = handoff(&*old, exit);
    let (new_sink, calls) = sink(id);
    let new = spawner.adopt(id, spec, new_sink).expect("adopt");
    let after = script();
    assert_eq!(new.shell_pid(), old.shell_pid(), "adopted process");
    assert_eq!(new.shared().with(|s| s.size()), RESIZED, "adopted size");
    assert!(screen(&*new).contains(&first), "inherited screen");
    new.await_pause(Instant::now() + WAIT)
        .expect("adopted reader parked");
    let second = exchange(&*new, after.as_ref(), "two", "second");
    if let Some(script) = &after {
        assert!(script.is_paused());
    } else {
        // The child has written its last reply while both readers are parked.
        let (_, pidfd) = new.keeper_fds().expect("adopted copies");
        let child = ProcessHandle::from_owned(pidfd);
        assert!(child.wait_exit(WAIT).expect("wait for child"));
    }
    assert!(!screen(&*new).contains(&second), "read before resume");
    if let Some(script) = &after {
        script.set_foreground_command(Some(ForegroundCommand::default()));
    }
    code.send(Some(7)).expect("keeper exit receiver");
    new.resume();
    exited(&calls);
    assert!(screen(&*new).contains(&second), "last output before exit");
    new.write(b"late".to_vec());
    new.kill();
    new.kill();
    assert!(calls.is_empty(), "a call after exit");
    if let Some(script) = after {
        assert!(script.take_written().is_empty(), "wrote after exit");
    }
    // Only the original PTY reader owns the child and can reap it.
    old.resume();
    if scripts.is_none() {
        exited(&old_calls);
    }
    assert_eq!(new.foreground_pid(), None);
    assert!(!new.foreground_is_shell());
    assert_eq!(new.foreground_command(new.shell_pid(), &|_| true), None);
    refusals(spawner, scripts);
}
