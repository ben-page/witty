//! The scripted spawner (`witty_pty::testing`): its terminals parse scripted output with the
//! production feed code and keep the sink's ordering contract, like a PTY terminal.
#![allow(clippy::expect_used)]

mod common;

use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use common::{Call, Harness, ID, TestSink, screen, spec_sized, start_with};
use crossbeam_channel::{Sender, unbounded};
use witty_core::{ForegroundCommand, TerminalId};
use witty_pty::PtySpawner;
use witty_pty::testing::{ScriptedSpawner, TerminalScript};
use witty_term::TermEvent;
use witty_term::ports::{EmulatorSettings, TerminalSink, TerminalSpawner};

/// How long a test waits for something another thread does before failing.
const PATIENCE: Duration = Duration::from_secs(10);
/// How long output pauses inside the sink once a kill has begun on another thread.
const RACE_PAUSE: Duration = Duration::from_millis(20);

/// A scripted terminal [`ID`] running `sh` at 80 x 24, and its script.
fn scripted() -> (Arc<ScriptedSpawner>, Harness, TerminalScript) {
    let spawner = ScriptedSpawner::new();
    let h = start_with(&*spawner, spec_sized(&["sh"], 80, 24));
    let script = spawner
        .terminal(TerminalId::from(ID))
        .expect("the spawned terminal has a script");
    (spawner, h, script)
}

#[test]
fn scripted_output_is_parsed_and_signalled_before_output_returns() {
    let (_spawner, h, script) = scripted();
    script.output(b"hello\x1b]2;the title\x07");
    // No waiting: `output` returned after the sink was called.
    assert!(screen(&*h.io).starts_with("hello"), "{}", screen(&*h.io));
    assert_eq!(
        h.sink.calls(),
        vec![
            Call::Events(vec![TermEvent::Title("the title".into())]),
            Call::Damaged,
        ]
    );
    // Events are bounded per batch: a hundred bells are one.
    script.output(&[0x07; 100]);
    assert_eq!(h.sink.calls().len(), 4);
    assert_eq!(h.sink.calls()[2], Call::Events(vec![TermEvent::Bell]));
}

#[test]
fn a_query_in_scripted_output_is_answered_into_replies_not_input() {
    let (_spawner, h, script) = scripted();
    script.output(b"ab\x1b[6n");
    h.io.write(b"ls\r".to_vec());
    assert_eq!(script.take_replies(), b"\x1b[1;3R");
    assert_eq!(script.take_written(), b"ls\r");
    // Taking empties them.
    assert_eq!(script.take_replies(), b"");
    assert_eq!(script.take_written(), b"");
}

/// The exits the sink saw, in order.
fn exits(sink: &TestSink) -> Vec<Option<i32>> {
    sink.calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::Exited(code) => Some(code),
            _ => None,
        })
        .collect()
}

/// Forwards to a [`TestSink`]; its first `events` call says so on `entered`, then waits until
/// the terminal has been killed, so a kill is known to run while `output` does.
struct KilledDuringOutput {
    inner: Arc<TestSink>,
    script: OnceLock<TerminalScript>,
    entered: Sender<()>,
}

impl TerminalSink for KilledDuringOutput {
    fn damaged(&self, t: TerminalId) {
        self.inner.damaged(t);
    }
    fn events(&self, t: TerminalId, ev: Vec<TermEvent>) {
        self.inner.events(t, ev);
        let _ = self.entered.send(());
        let script = self.script.get().expect("the script is set before output");
        let deadline = Instant::now() + PATIENCE;
        while script.kills() == 0 {
            assert!(Instant::now() < deadline, "the second thread never killed");
            thread::yield_now();
        }
        // The kill has begun. A kill that did not wait for this output would report its exit
        // in this pause, before the output's damage; the order the test asserts catches it.
        // The pause only gives that mistake time to show: a correct kill waits however long.
        thread::sleep(RACE_PAUSE);
    }
    fn exited(&self, t: TerminalId, code: Option<i32>) {
        self.inner.exited(t, code);
    }
}

#[test]
fn exited_is_reported_once_after_the_last_event() {
    // Kill twice: one exit, and the kills are counted.
    let (_s, h, script) = scripted();
    script.output(b"x");
    h.io.kill();
    h.io.kill();
    assert_eq!(h.sink.calls(), vec![Call::Damaged, Call::Exited(None)]);
    assert_eq!(script.kills(), 2);

    // An exit after a kill is not reported again.
    let (_s, h, script) = scripted();
    h.io.kill();
    script.exit(Some(0));
    assert_eq!(exits(&h.sink), vec![None]);

    // Output after the exit is dropped: no sink call, nothing parsed, and writes are dropped too.
    let (_s, h, script) = scripted();
    script.exit(Some(2));
    script.output(b"late\x1b[6n");
    h.io.write(b"input".to_vec());
    assert_eq!(h.sink.calls(), vec![Call::Exited(Some(2))]);
    assert!(!screen(&*h.io).contains("late"), "{}", screen(&*h.io));
    assert_eq!(script.take_replies(), b"");
    assert_eq!(script.take_written(), b"");

    // A kill from a second thread while output runs: the exit follows the output's calls.
    let spawner = ScriptedSpawner::new();
    let (inner, _exited, _events) = TestSink::new();
    let (entered, in_output) = unbounded();
    let sink = Arc::new(KilledDuringOutput {
        inner: Arc::clone(&inner),
        script: OnceLock::new(),
        entered,
    });
    let io = spawner
        .spawn(
            TerminalId::from(ID),
            spec_sized(&["sh"], 80, 24),
            Arc::clone(&sink) as Arc<dyn TerminalSink>,
        )
        .expect("spawn");
    let script = spawner.terminal(TerminalId::from(ID)).expect("script");
    let _ = sink.script.set(script.clone());
    thread::scope(|s| {
        s.spawn(|| {
            in_output
                .recv_timeout(PATIENCE)
                .expect("output reached the sink");
            io.kill();
        });
        script.output(b"\x07x");
    });
    assert_eq!(
        inner.calls(),
        vec![
            Call::Events(vec![TermEvent::Bell]),
            Call::Damaged,
            Call::Exited(None),
        ]
    );

    // A held kill only counts; the program goes on until its exit, which is reported once.
    let (_s, h, script) = scripted();
    script.hold_kill();
    h.io.kill();
    assert_eq!(script.kills(), 1);
    script.output(b"still here");
    script.exit(Some(3));
    h.io.kill();
    assert_eq!(h.sink.calls(), vec![Call::Damaged, Call::Exited(Some(3))]);
    assert_eq!(script.kills(), 2);
}

#[test]
fn resize_changes_the_state_and_later_output_is_parsed_at_the_new_size() {
    let (_spawner, h, script) = scripted();
    h.io.shared()
        .with(|s| h.io.resize(s, 10, 3))
        .expect("resize");
    assert_eq!(script.shared().with(|s| s.size()), (10, 3));
    // Four lines on three rows: the first scrolls off.
    script.output(b"one\r\ntwo\r\nthree\r\nfour");
    assert_eq!(screen(&*h.io).trim_end(), "two\nthree\nfour");
}

#[test]
fn a_refused_program_fails_to_spawn_and_its_spec_is_recorded() {
    let spawner = ScriptedSpawner::new();
    spawner.refuse("fish");
    let (sink, _exited, _events) = TestSink::new();
    let refused = spawner.spawn(
        TerminalId::from(1),
        spec_sized(&["fish", "-l"], 80, 24),
        Arc::clone(&sink) as Arc<dyn TerminalSink>,
    );
    assert!(refused.is_err());
    assert!(spawner.terminal(TerminalId::from(1)).is_none());
    // Another program still starts.
    let started = spawner.spawn(
        TerminalId::from(2),
        spec_sized(&["bash"], 80, 24),
        Arc::clone(&sink) as Arc<dyn TerminalSink>,
    );
    assert!(started.is_ok());
    assert!(spawner.terminal(TerminalId::from(2)).is_some());
    let specs: Vec<(u64, Vec<String>)> = spawner
        .specs()
        .into_iter()
        .map(|(id, spec)| (id.get(), spec.shell))
        .collect();
    assert_eq!(
        specs,
        vec![
            (1, vec!["fish".to_string(), "-l".to_string()]),
            (2, vec!["bash".to_string()]),
        ]
    );
    assert_eq!(sink.calls(), Vec::new());
}

#[test]
fn the_working_folder_and_foreground_are_what_the_script_says() {
    let (_spawner, h, script) = scripted();
    assert_eq!(h.io.foreground_pid(), Some(h.io.shell_pid()));
    assert!(h.io.foreground_is_shell());
    script.set_foreground(Some(h.io.shell_pid() + 1));
    let reads = script.foreground_reads();
    assert!(!h.io.foreground_is_shell());
    assert_eq!(script.foreground_reads(), reads + 1);
    assert!(!h.io.shell_replaced());
    script.set_replaced(true);
    assert!(h.io.shell_replaced());
    let front = h.io.shell_pid() + 1;
    assert_eq!(h.io.foreground_command(front, &|_| true), None);
    let command = ForegroundCommand {
        name: "ssh".into(),
        argv: vec!["ssh".into(), "build-box".into()],
        stdin_is_terminal: true,
    };
    script.set_foreground_command(Some(command.clone()));
    assert_eq!(h.io.foreground_command(front, &|_| false), None);
    let shell = h.io.shell_pid();
    assert_eq!(h.io.foreground_command(shell, &|_| true), None);
    assert_eq!((script.name_reads(), script.argument_reads()), (3, 0));
    let read = h.io.foreground_command(front, &|name| name == "ssh");
    assert_eq!(read, Some(command));
    assert_eq!((script.name_reads(), script.argument_reads()), (4, 1));
    script.set_cwd(Some("/somewhere".into()));
    assert_eq!(h.io.cwd().as_deref(), Some("/somewhere"));
    assert!(h.io.cwd_is_canonical());
    script.set_cwd_canonical(false);
    assert!(!h.io.cwd_is_canonical());
    script.set_cwd_canonical(true);
    // Once the terminal has ended the OS says nothing, as for a PTY terminal.
    script.exit(Some(0));
    assert_eq!((h.io.cwd(), h.io.foreground_pid()), (None, None));
    assert!(!h.io.cwd_is_canonical());
    assert!(!h.io.shell_replaced());
    assert_eq!(h.io.foreground_command(front, &|_| true), None);
}

/// A scripted terminal has no PTY or process of its own: the keeper holds nothing for it.
#[test]
fn a_scripted_terminal_has_nothing_for_the_keeper() {
    let (_spawner, h, _script) = scripted();
    let err = h.io.keeper_fds().expect_err("no copies");
    assert_eq!(err.kind(), std::io::ErrorKind::Unsupported);
}

/// The sink's ordering contract (standards §1.3: one suite for every implementation): a terminal
/// that prints `hi` and exits reports `exited` once, after its last `damaged` or `events`.
fn the_sinks_ordering_contract_holds(spawner: &dyn TerminalSpawner, run: impl FnOnce()) {
    let h = start_with(spawner, spec_sized(&["sh", "-c", "printf hi"], 80, 24));
    run();
    let code = h
        .exited
        .recv_timeout(PATIENCE)
        .expect("the terminal exited");
    assert_eq!(code, Some(0));
    assert!(screen(&*h.io).starts_with("hi"), "{}", screen(&*h.io));
    // Killing an ended terminal reports nothing more.
    h.io.kill();
    let calls = h.sink.calls();
    assert!(calls.contains(&Call::Damaged), "{calls:?}");
    assert_eq!(calls.last(), Some(&Call::Exited(Some(0))), "{calls:?}");
    assert_eq!(exits(&h.sink), vec![Some(0)], "{calls:?}");
}

#[test]
fn the_sinks_ordering_contract_holds_for_both_spawners() {
    the_sinks_ordering_contract_holds(&PtySpawner, || {});
    let scripted = ScriptedSpawner::new();
    the_sinks_ordering_contract_holds(&*scripted, || {
        let script = scripted
            .terminal(TerminalId::from(ID))
            .expect("the spawned terminal has a script");
        script.output(b"hi");
        script.exit(Some(0));
    });
}

/// What a takeover hands a scripted spawner: stand-in descriptors (it opens no PTY) and the exit code channel.
fn adopt_spec(exit: crossbeam_channel::Receiver<Option<i32>>) -> witty_term::ports::AdoptSpec {
    let null = || std::os::fd::OwnedFd::from(std::fs::File::open("/dev/null").expect("/dev/null"));
    witty_term::ports::AdoptSpec {
        master: null(),
        pidfd: null(),
        pid: 4242,
        emulator: EmulatorSettings {
            scrollback: 10,
            ..EmulatorSettings::default()
        },
        exit,
        paused: false,
        screen: None,
        now: std::time::Instant::now(),
    }
}

/// A scripted spawner takes terminals over too, so a router's takeover can be tested in process: the terminal is
/// scripted like a spawned one, and its exit code is the one the keeper sends.
#[test]
fn a_scripted_spawner_adopts_and_reports_the_keepers_exit_code() {
    let spawner = ScriptedSpawner::new();
    let (sink, exited, _events) = TestSink::new();
    let (exit, exit_rx) = unbounded();
    let id = TerminalId::from(ID);
    let io = spawner.adopt(id, adopt_spec(exit_rx), sink).expect("adopt");
    assert_eq!(spawner.adopted(), [id]);
    assert!(spawner.specs().is_empty(), "nothing was spawned");
    let script = spawner.terminal(id).expect("a script");
    script.output(b"hi");
    assert!(screen(&*io).starts_with("hi"));
    exit.send(Some(4)).expect("send");
    assert_eq!(exited.recv_timeout(PATIENCE), Ok(Some(4)));
}

#[test]
fn a_scripted_spawner_can_refuse_an_adoption() {
    let spawner = ScriptedSpawner::new();
    let (sink, _exited, _events) = TestSink::new();
    let id = TerminalId::from(ID);
    spawner.refuse_adoption(id);
    let (_exit, exit_rx) = unbounded();
    assert!(spawner.adopt(id, adopt_spec(exit_rx), sink).is_err());
    assert_eq!(spawner.adopted(), [id], "recorded, refused or not");
    assert!(spawner.terminal(id).is_none());
}

/// A scripted terminal taken over with a screen starts with it, as a PTY one does.
#[test]
fn a_scripted_spawner_adopts_with_the_screen_handed_over() {
    let spawner = ScriptedSpawner::new();
    let (sink, _exited, _events) = TestSink::new();
    let (_exit, exit_rx) = unbounded();
    let mut old = witty_term::TermState::with_kitty_keyboard(80, 24, 10, true);
    old.feed(
        b"old screen\r\n$ ",
        std::time::Instant::now(),
        &mut witty_term::EventBatch::new(),
    );
    let spec = witty_term::ports::AdoptSpec {
        screen: Some(old.state_as_vt()),
        ..adopt_spec(exit_rx)
    };
    let io = spawner
        .adopt(TerminalId::from(ID), spec, sink)
        .expect("adopt");
    assert_eq!(screen(&*io), old.viewport_text());
    assert_eq!(io.shared().with(|s| s.cursor()), old.cursor());
}

/// A scripted terminal parses the screen handed over at the `now` handed over, as a PTY one does.
#[test]
fn a_scripted_spawner_parses_the_screen_at_the_now_handed_over() {
    let spawner = ScriptedSpawner::new();
    let (sink, _exited, _events) = TestSink::new();
    let (_exit, exit_rx) = unbounded();
    let now = Instant::now() + Duration::from_secs(3600);
    let spec = witty_term::ports::AdoptSpec {
        screen: Some(b"\x1b[?2026h".to_vec()),
        now,
        ..adopt_spec(exit_rx)
    };
    let io = spawner
        .adopt(TerminalId::from(ID), spec, sink)
        .expect("adopt");
    assert_eq!(
        io.shared().with(|s| s.sync_deadline()),
        Some(now + Duration::from_secs(1))
    );
}

/// A scripted terminal pauses as a PTY one does: what the program writes, and its exit, wait until it resumes,
/// then come once and in order; a refused pause fails and leaves it running.
#[test]
fn a_paused_scripted_terminal_holds_its_output_and_exit_until_resumed() {
    let (_spawner, h, script) = scripted();
    h.io.begin_pause();
    h.io.await_pause(Instant::now()).expect("pause");
    assert!(script.is_paused());
    script.output(b"while paused");
    script.exit(Some(3));
    assert!(
        h.sink.calls().is_empty(),
        "read while paused: {:?}",
        h.sink.calls()
    );
    assert!(!screen(&*h.io).contains("while paused"));
    h.io.resume();
    assert!(!script.is_paused());
    assert!(
        screen(&*h.io).starts_with("while paused"),
        "{}",
        screen(&*h.io)
    );
    assert_eq!(h.sink.calls(), [Call::Damaged, Call::Exited(Some(3))]);

    let (_spawner, h, script) = scripted();
    script.refuse_pause();
    h.io.begin_pause();
    assert!(h.io.await_pause(Instant::now()).is_err());
    assert!(!script.is_paused());
    script.output(b"running");
    assert!(screen(&*h.io).starts_with("running"));
}

/// Taken over paused, as the new server of an upgrade takes terminals over, it reads nothing until resumed; a
/// paused terminal dropped resumes and ends, as a PTY one does.
#[test]
fn a_scripted_terminal_taken_over_paused_reads_nothing_until_resumed() {
    let spawner = ScriptedSpawner::new();
    let (sink, exited, _events) = TestSink::new();
    let (_exit, exit_rx) = unbounded();
    let spec = witty_term::ports::AdoptSpec {
        paused: true,
        ..adopt_spec(exit_rx)
    };
    let io = spawner
        .adopt(TerminalId::from(ID), spec, sink)
        .expect("adopt");
    let script = spawner.terminal(TerminalId::from(ID)).expect("a script");
    assert!(script.is_paused());
    script.output(b"early");
    assert!(!screen(&*io).contains("early"));
    drop(io);
    assert_eq!(exited.recv_timeout(PATIENCE), Ok(None));
}

#[test]
fn scripted_terminal_contract() {
    let scripts = ScriptedSpawner::new();
    witty_pty::testing::conformance::spawner(&*scripts, Some(&scripts));
}

#[test]
fn a_resize_is_reported_in_band_to_a_subscriber() {
    let (_spawner, h, script) = scripted();
    let resize = |cols, rows| {
        h.io.shared()
            .with(|s| h.io.resize(s, cols, rows))
            .expect("resize");
    };
    resize(10, 3);
    assert_eq!(script.take_replies(), b"");
    script.output(b"\x1b[?2048h");
    assert_eq!(script.take_replies(), b"\x1b[48;3;10;0;0t");
    resize(20, 4);
    assert_eq!(script.take_replies(), b"\x1b[48;4;20;0;0t");
    resize(20, 4);
    assert_eq!(script.take_replies(), b"");
}
