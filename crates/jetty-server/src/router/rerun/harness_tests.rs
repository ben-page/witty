//! A reopened session at a fake `now`: without a re-run, nothing is typed
//! at the shell's first prompt, however long the re-run's waits would have
//! run. The timer half of `tests/shell_integration.rs`'s test of the same
//! name, which keeps the real shell.

use jetty_core::{SessionId, SessionRecord, SessionStore, StoreError, UnixSeconds, WindowId};
use jetty_protocol::{AttachTo, ClientMsg, ServerMsg};

use crate::router::test_support::{RouterHarness, config};

/// The command the closed session last ran.
const LAST: &str = "echo RERUN-42";

/// Recently closed holding one session whose last command is [`LAST`].
struct Preloaded;

impl SessionStore for Preloaded {
    fn load(&self) -> Result<Vec<SessionRecord>, StoreError> {
        Ok(vec![SessionRecord {
            id: SessionId::from(1),
            cwd: None,
            title: "bash".into(),
            closed_at_unix: UnixSeconds(1),
            last_command: Some(LAST.to_owned()),
            agent: None,
            profile: None,
        }])
    }

    fn save(&self, _: &[SessionRecord]) -> Result<(), StoreError> {
        Ok(())
    }
}

/// Window 1 reopens the preloaded session, `rerun` or not; the new shell
/// shows its first prompt and turns bracketed paste on, and the turns run to
/// well past every re-run wait. Returns what the shell was typed and what
/// window 1 was sent after the reopen.
fn reopened(rerun: bool) -> (String, Vec<ServerMsg>) {
    let mut cfg = config();
    cfg.store = Box::new(Preloaded);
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
