//! Which process a terminal's agent is, as the server is told: it checks callers against it and follows an agent by it.

use std::sync::Arc;

use witty_agents::{AgentCmd, CLAUDE_CODE_ID, GenericAdapter, HostMessaging};
use witty_core::messaging::AgentProcess;
use witty_core::{
    AdapterId, AgentAdapter, AgentEvent, ConsentState, ForegroundProcess, MessagingAnswers,
};

use crate::support::*;

const SHELL: u32 = 500;

/// The test's own process as terminal 1's agent, started at `start_ticks`.
fn agent(start_ticks: u64) -> ForegroundProcess {
    let mut p = process(std::process::id(), "claude");
    p.start_ticks = start_ticks;
    p
}

fn is(start_ticks: u64) -> AgentEvent {
    AgentEvent::Process {
        terminal: t(1),
        process: Some(AgentProcess {
            pid: std::process::id(),
            start_ticks,
        }),
    }
}

fn gone(terminal: witty_core::TerminalId) -> AgentEvent {
    AgentEvent::Process {
        terminal,
        process: None,
    }
}

/// The parts of `seen` that say who the agent is.
fn who(mut seen: Vec<AgentEvent>) -> Vec<AgentEvent> {
    seen.retain(|e| {
        matches!(
            e,
            AgentEvent::Process { .. } | AgentEvent::Session { .. } | AgentEvent::Ended { .. }
        )
    });
    seen
}

fn shell_in_front(h: &Host) {
    h.send(AgentCmd::Foreground {
        terminal: t(1),
        pid: Some(SHELL),
        shell: true,
    });
}

fn agent_in_front(h: &Host) {
    h.send(AgentCmd::Foreground {
        terminal: t(1),
        pid: Some(std::process::id()),
        shell: false,
    });
}

/// A bash with claude as its child, and claude in front of terminal 1; its events so far are taken.
fn running(fx: &Fixture) -> (FakeProcs, Host) {
    running_with(fx, HostMessaging::off())
}

fn running_with(fx: &Fixture, messaging: HostMessaging) -> (FakeProcs, Host) {
    let p = procs("claude");
    p.put(process(SHELL, "bash"));
    p.spawn(SHELL, agent(1));
    let h = start_all(
        vec![Arc::new(fx.adapter()), Arc::new(GenericAdapter::new())],
        Box::new(MemStore::default()),
        None,
        Box::new(p.clone()),
        SHORT,
        messaging,
    );
    h.claude_in(1);
    let seen = h.collect_until("the session", |e| session(e, "s-1"));
    let seen = who(seen);
    assert_eq!(seen[0], is(1), "the process comes before its session");
    assert_eq!(seen.len(), 2);
    (p, h)
}

#[test]
fn an_agents_exit_ends_its_process_first() {
    let fx = fixture();
    let (p, mut h) = running(&fx);
    p.end(SHELL, std::process::id());
    shell_in_front(&h);
    assert_eq!(
        who(h.barrier()),
        [gone(t(1)), AgentEvent::Ended { terminal: t(1) }]
    );
}

#[test]
fn a_stopped_agent_keeps_its_process_until_it_is_gone() {
    let fx = fixture();
    let (p, mut h) = running(&fx);
    // Ctrl+Z.
    shell_in_front(&h);
    assert_eq!(who(h.barrier()), [AgentEvent::Ended { terminal: t(1) }]);
    // `fg`: a new monitor, and the process is named again before the session.
    agent_in_front(&h);
    let seen = who(h.collect_until("the session", |e| session(e, "s-1")));
    assert_eq!(seen[0], is(1));
    // Ctrl+Z, then `kill`.
    shell_in_front(&h);
    h.expect("Ended", |e| matches!(e, AgentEvent::Ended { .. }));
    p.end(SHELL, std::process::id());
    assert_eq!(h.expect("its end", is_process), gone(t(1)));
}

/// The monitor of a profile's agent stays while the shell is in front. A new claude with the session of the last one is
/// still named: the server never pairs a new process with a session it heard of before.
#[test]
fn a_resumed_session_is_named_again_for_its_new_process() {
    let fx = fixture();
    let p = procs("claude");
    p.put(process(SHELL, "bash"));
    let mut h = fx.start(&MemStore::default(), None, p.clone());
    h.send(AgentCmd::TerminalStarted {
        terminal: t(1),
        cwd: Some("/w/p".into()),
        profile_adapter: Some(AdapterId::new(CLAUDE_CODE_ID).unwrap()),
    });
    agent_in_front(&h);
    let seen = who(h.collect_until("the session", |e| session(e, "s-1")));
    assert_eq!(seen[0], is(1));

    p.put(agent(2));
    shell_in_front(&h);
    assert_eq!(
        who(h.barrier()),
        [gone(t(1))],
        "another process has its pid"
    );
    agent_in_front(&h);
    let seen = who(h.collect_until("the session again", |e| session(e, "s-1")));
    assert_eq!(seen[0], is(2));
    assert_eq!(seen.len(), 2);
}

/// Only what the terminal's own adapter recognises is its agent.
#[test]
fn a_status_app_names_no_process() {
    let fx = fixture();
    let mut h = fx.start(&MemStore::default(), None, procs("bash"));
    h.claude_in(1);
    h.send(AgentCmd::StatusApp {
        terminal: t(1),
        app: CLAUDE_CODE_ID.into(),
    });
    h.expect("Detected", is_detected);
    assert_eq!(who(h.barrier()), []);
}

#[test]
fn an_agent_with_no_way_to_be_woken_fails_a_wake() {
    let fx = fixture();
    let adapter = fx.adapter();
    let claude = adapter.messaging().unwrap();
    let settings = claude.settings().unwrap().add(None).unwrap();
    std::fs::write(fx.settings(), settings).unwrap();
    let mut yes = answer(CLAUDE_CODE_ID, ConsentState::Added);
    yes.set_up = Some(claude.setup(None).unwrap().entry);
    let answers = MemAnswers::default();
    answers.put(MessagingAnswers {
        items: vec![yes],
        ..MessagingAnswers::default()
    });
    let messaging = HostMessaging {
        consent: Box::new(answers),
        ..HostMessaging::off()
    };
    let (_p, h) = running_with(&fx, messaging);
    h.send(AgentCmd::Wake {
        terminal: t(1),
        session: witty_core::AgentSessionId::new("s-1").unwrap(),
        wake: witty_core::WakeId::from(4),
    });
    let failed = h.expect("WakeFailed", |e| matches!(e, AgentEvent::WakeFailed { .. }));
    let AgentEvent::WakeFailed {
        terminal,
        session,
        wake,
        why,
    } = failed
    else {
        unreachable!()
    };
    assert_eq!((terminal, why.is_empty()), (t(1), false));
    assert_eq!((session.as_str(), wake.get()), ("s-1", 4));
}
