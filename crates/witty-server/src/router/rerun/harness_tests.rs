//! A reopened session at a fake `now`: it starts in the record's folder, whatever folder a launch names, and
//! without a re-run nothing is typed at the shell's first prompt, however long the re-run's waits would have
//! run (the timer half of `tests/shell_integration.rs`'s test of the same name, which keeps the real shell);
//! and a re-run is typed while another thread holds the terminal's lock.

use witty_core::{
    SessionId, SessionRecord, SessionStore, StoreError, TerminalId, UnixSeconds, WindowId,
};
use witty_protocol::{AttachTo, ClientMsg, LaunchCwd, LaunchSpec, ServerMsg, WirePath};

use crate::router::test_support::{RouterHarness, config, ends_while_locked};
use crate::{Intervals, ServerConfig};

/// The command the closed session last ran.
const LAST: &str = "echo RERUN-42";

/// Recently closed holding one session, closed in `cwd`, whose last command is `last`.
struct Preloaded {
    cwd: Option<String>,
    last: &'static str,
}

impl SessionStore for Preloaded {
    fn load(&self) -> Result<Vec<SessionRecord>, StoreError> {
        Ok(vec![SessionRecord {
            id: SessionId::from(1),
            cwd: self.cwd.clone(),
            title: "bash".into(),
            closed_at_unix: UnixSeconds(1),
            last_command: Some(self.last.to_owned()),
            agent: None,
            profile: None,
        }])
    }

    fn save(&self, _: &[SessionRecord]) -> Result<(), StoreError> {
        Ok(())
    }
}

/// A harness whose window 1 reopened the preloaded session at `at(0)`, `rerun`
/// or not, and the reopened terminal.
fn reopen(rerun: bool) -> (RouterHarness, TerminalId) {
    reopen_with(rerun, LAST, config())
}

/// [`reopen`] on a server configured as `cfg`, the session's last command `last`.
fn reopen_with(
    rerun: bool,
    last: &'static str,
    mut cfg: ServerConfig,
) -> (RouterHarness, TerminalId) {
    cfg.store = Box::new(Preloaded { cwd: None, last });
    let mut h = RouterHarness::new(cfg);
    // The status and busy polls stay out of these turns.
    h.next_poll = RouterHarness::at(3_600_000).at;
    h.attach(1, AttachTo::Default);
    let before = h.r.connections.terms_of(WindowId::from(1)).clone();
    h.from(
        1,
        ClientMsg::ReopenClosed {
            session: SessionId::from(1).into(),
            rerun,
            launch: None,
        },
        RouterHarness::at(0),
    );
    let t =
        *h.r.connections
            .terms_of(WindowId::from(1))
            .iter()
            .find(|t| !before.contains(t))
            .expect("the reopened terminal");
    (h, t)
}

/// Window 1 reopens the preloaded session, `rerun` or not; the new shell
/// shows its first prompt and turns bracketed paste on, and the turns run to
/// well past every re-run wait. Returns what the shell was typed and what
/// window 1 was sent after the reopen.
fn reopened(rerun: bool) -> (String, Vec<ServerMsg>) {
    let (mut h, t) = reopen(rerun);
    let _ = h.sent(1);

    let shell = h.terminal(t);
    shell.output(b"\x1b]133;A\x07$ \x1b[?2004h");
    let i = h.r.intervals;
    let past = i.rerun_prompt + i.editor_fallback + i.editor_poll;
    let past = u64::try_from(past.as_millis()).expect("an interval in range");
    h.tick(RouterHarness::at(1));
    h.tick(RouterHarness::at(past));
    h.tick(RouterHarness::at(10 * past));
    let typed = String::from_utf8(shell.take_written()).expect("utf-8 input");
    (typed, h.sent(1))
}

#[test]
fn reopen_without_rerun_runs_nothing() {
    // The control: with a re-run, the same prompt gets the command.
    let (typed, _) = reopened(true);
    assert!(typed.contains(LAST), "the re-run was not typed: {typed:?}");

    let (typed, sent) = reopened(false);
    assert_eq!(typed, "", "typed without a re-run");
    let notices: Vec<&ServerMsg> = sent
        .iter()
        .filter(|m| matches!(m, ServerMsg::Notice { .. }))
        .collect();
    assert!(notices.is_empty(), "{notices:?}");
}

#[test]
fn a_rerun_does_not_wait_for_a_locked_terminal() {
    let (mut h, t) = reopen(true);
    let shell = h.terminal(t);
    // The prompt comes, and its line editor never turns bracketed paste on.
    shell.output(b"\x1b]133;A\x07$ ");
    h.tick(RouterHarness::at(1));
    assert_eq!(shell.take_written(), b"", "typed before the fallback");
    let fallback = h.r.intervals.editor_fallback.as_millis();
    let fallback = u64::try_from(fallback).expect("an interval in range");

    let ended = ends_while_locked(&shell, || h.tick(RouterHarness::at(1 + fallback)));

    assert!(ended, "the router waited for the terminal's lock");
    let typed = String::from_utf8(shell.take_written()).expect("utf-8 input");
    assert_eq!(typed, format!("{LAST}\r"));
}

/// With production's limits, a multi-line command waits for a line editor that a busy machine makes slow, and is then
/// typed whole, as one paste, at the first look after bracketed paste turned on (#835).
#[test]
fn a_multi_line_rerun_waits_for_a_slow_line_editor_and_is_typed_whole() {
    const LOOP: &str = "for i in 1 2\ndo echo $i\ndone";
    // The first is just past the 150 ms that proved too short, the second just within the limit.
    for slow in [160, 1_900] {
        let mut cfg = config();
        // A start still gets the tests' limit, which is on the real clock.
        cfg.intervals = Intervals {
            start_wait: cfg.intervals.start_wait,
            ..Intervals::default()
        };
        let poll = u64::try_from(cfg.intervals.editor_poll.as_millis()).expect("in range");
        let (mut h, t) = reopen_with(true, LOOP, cfg);
        let shell = h.terminal(t);
        shell.output(b"\x1b]133;A\x07$ ");
        h.tick(RouterHarness::at(1));
        h.tick(RouterHarness::at(1 + slow));
        assert_eq!(
            shell.take_written(),
            b"",
            "typed {slow} ms after the prompt, before the line editor was up"
        );

        shell.output(b"\x1b[?2004h");
        h.tick(RouterHarness::at(1 + slow + poll));
        let typed = String::from_utf8(shell.take_written()).expect("utf-8 input");
        assert_eq!(typed, format!("\x1b[200~{LOOP}\x1b[201~\r"));
    }
}

/// The record is closed in `temp_dir`; the launch names a different, existing folder: the reopened
/// terminal starts in the record's, however the launch names its own.
#[test]
fn reopen_with_a_launch_starts_in_the_records_folder() {
    let record = std::env::temp_dir().to_string_lossy().into_owned();
    let other = env!("CARGO_MANIFEST_DIR").to_owned();
    assert_ne!(record, other);
    for from_terminal in [false, true] {
        let mut cfg = config();
        cfg.store = Box::new(Preloaded {
            cwd: Some(record.clone()),
            last: LAST,
        });
        let mut h = RouterHarness::new(cfg);
        h.next_poll = RouterHarness::at(3_600_000).at;
        h.attach(1, AttachTo::Default);
        let t0 = h.r.connections.terms_of(WindowId::from(1))[0];
        let cwd = if from_terminal {
            LaunchCwd::FromTerminal(t0.into())
        } else {
            LaunchCwd::Path(WirePath::new(other.as_str()).expect("a short path"))
        };
        let started = h.specs().len();
        h.from(
            1,
            ClientMsg::ReopenClosed {
                session: SessionId::from(1).into(),
                rerun: false,
                launch: Some(LaunchSpec {
                    cwd,
                    ..LaunchSpec::default()
                }),
            },
            RouterHarness::at(0),
        );
        let specs = h.specs();
        assert_eq!(specs.len(), started + 1, "one terminal started");
        let (_, spec) = specs.last().expect("the reopened terminal's spec");
        assert_eq!(
            spec.cwd.as_deref(),
            Some(record.as_str()),
            "from_terminal: {from_terminal}"
        );
    }
}
