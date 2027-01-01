//! What is saved, and what a server that ends or takes over does with it.

use super::rig::*;
use witty_agents::{ControlReply, ControlRequest};
use witty_core::AgentEvent;
use witty_core::messaging::{Delivery, Undelivered};
use witty_protocol::ClientMsg;

fn waiting(kept: &Kept) -> usize {
    let kept = kept.0.lock();
    let messages = &kept.last().expect("a save").messages;
    let waits = |s: &Delivery| matches!(s, Delivery::Waiting | Delivery::Notified);
    messages.iter().filter(|m| waits(&m.state)).count()
}

/// Every call that changed something is on disk without a later turn.
#[test]
fn a_message_is_saved_with_the_call() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    rig.sent(a, "Price API", at(0));
    rig.saved();
    assert_eq!(waiting(&rig.kept), 1);
    rig.read(b);
    rig.saved();
    assert_eq!(waiting(&rig.kept), 0);
}

/// Agents put a mark before their title that changes while they work. The name without it is what is kept.
#[test]
fn a_changed_activity_mark_saves_nothing() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    rig.list(b);
    rig.saved();
    let before = rig.kept.0.lock().len();
    for mark in ["✳", "✶", "⠋"] {
        rig.event(AgentEvent::Title {
            terminal: a.terminal,
            title: format!("{mark} Dashboards"),
        });
        assert_eq!(rig.list(b)[0].name, "Dashboards");
    }
    rig.saved();
    assert_eq!(rig.kept.0.lock().len(), before);
}

/// A server whose user never turned messages on writes no file for them.
#[test]
fn nothing_is_saved_while_messages_are_off() {
    let mut rig = Rig::new();
    rig.event(messaging(CLAUDE, false));
    rig.event(messaging(CODEX, false));
    rig.saved();
    let before = rig.kept.0.lock().len();
    rig.pair();
    rig.saved();
    assert_eq!(rig.kept.0.lock().len(), before);
}

/// The agent host took it from one terminal, whose title or hook did not mean it, for the one that shows it.
#[test]
fn a_session_that_turns_out_to_be_another_terminals_is_that_ones() {
    for taken_first in [true, false] {
        let mut rig = Rig::new();
        let a = rig.agent(CODEX, 1, "Dashboards");
        let b = rig.open(CODEX, 2);
        let thread = Who { pid: a.pid, ..b };
        let cleared = AgentEvent::SessionCleared {
            terminal: a.terminal,
        };
        if taken_first {
            rig.event(cleared.clone());
        }
        rig.detect(b, "Price API");
        rig.event(AgentEvent::Session {
            terminal: b.terminal,
            session: thread.session(),
        });
        if !taken_first {
            rig.event(cleared);
        }
        let caller = thread.caller();
        let mut sent = rig.send(
            b.process(),
            &ControlRequest::Send {
                caller: caller.clone(),
                to: "Dashboards".to_owned(),
                text: "hello".to_owned(),
            },
            at(0),
        );
        let sent = recv(&mut sent);
        assert!(matches!(sent, ControlReply::Sent { .. }), "{sent:?}");
        // The other one reads its mail once its own session is known.
        let ControlReply::Messages { messages, .. } =
            rig.ask(b, &ControlRequest::Read { caller }, at(0))
        else {
            panic!("no messages")
        };
        assert!(messages.is_empty(), "{messages:?}");
        rig.h.tick(at(60_000));
        assert_eq!(rig.wakes(), [], "nobody knows whom to wake there");
        let own = Who { pid: 700, ..a };
        rig.event(AgentEvent::Session {
            terminal: a.terminal,
            session: own.session(),
        });
        let caller = own.caller();
        let ControlReply::Messages { messages, .. } =
            rig.ask(a, &ControlRequest::Read { caller }, at(60_000))
        else {
            panic!("no messages")
        };
        assert_eq!(messages.len(), 1);
    }
}

/// After `/new` and Ctrl+Z a Codex is behind its shell, and its earlier session goes on in another terminal. One that
/// was stopped while it showed that session still has it.
#[test]
fn a_stopped_codex_keeps_only_the_session_it_showed() {
    for after_new in [true, false] {
        let mut rig = Rig::new();
        let a = rig.agent(CODEX, 1, "Dashboards");
        let c = rig.agent(CLAUDE, 3, "Gallery");
        rig.sent(c, "Dashboards", at(0));
        if after_new {
            rig.event(AgentEvent::SessionCleared {
                terminal: a.terminal,
            });
        }
        rig.event(AgentEvent::Ended {
            terminal: a.terminal,
        });
        let b = rig.open(CODEX, 2);
        rig.detect(b, "Price API");
        rig.event(AgentEvent::Session {
            terminal: b.terminal,
            session: a.session(),
        });

        let caller = a.caller();
        let read = ControlRequest::Read { caller };
        let reply = rig.ask(b, &read, at(0));
        if !after_new {
            assert_eq!(code(reply), "repeated_session");
            continue;
        }
        // What was sent to the stopped agent stays its own.
        assert_eq!(reply, ControlReply::messages([]));
        rig.sent(c, "Price API", at(0));
        let ControlReply::Messages { messages, .. } = rig.ask(b, &read, at(0)) else {
            panic!("no messages")
        };
        assert_eq!(messages.len(), 1);

        // Back in front, it reads its mail in the session it shows then. If that is the one of the other terminal, neither
        // reads any.
        rig.detect(a, "Dashboards");
        assert_eq!(code(rig.ask(a, &read, at(0))), "repeated_session");
        let own = Who { pid: 700, ..a };
        rig.event(AgentEvent::Session {
            terminal: a.terminal,
            session: own.session(),
        });
        let read = ControlRequest::Read {
            caller: own.caller(),
        };
        let ControlReply::Messages { messages, .. } = rig.ask(a, &read, at(0)) else {
            panic!("no messages")
        };
        assert_eq!(messages.len(), 1);
    }
}

/// What was sent to a Codex after `/new` is its own for as long as it may still run, also while Witty does not follow it.
/// Once it has exited, its mail goes to the session it showed last.
#[test]
fn mail_sent_after_new_goes_to_the_earlier_session_only_once_the_codex_exited() {
    type Step = fn(&mut Rig, Who);
    let off_and_on: Step = |rig, a| {
        rig.event(AgentEvent::Ended {
            terminal: a.terminal,
        });
        rig.event(messaging(CODEX, false));
        rig.event(messaging(CODEX, true));
    };
    let behind_another_kind: Step = |rig, a| {
        rig.event(AgentEvent::Ended {
            terminal: a.terminal,
        });
        rig.event(messaging(CLAUDE, false));
        let claude = Who {
            adapter: CLAUDE,
            pid: 800,
            ..a
        };
        rig.detect(claude, "Gallery");
    };
    let exited: Step = |rig, a| rig.process(a, None);
    let exited_while_off: Step = |rig, a| {
        rig.event(messaging(CODEX, false));
        rig.process(a, None);
        rig.event(messaging(CODEX, true));
    };
    let started_again: Step = |rig, a| {
        let again = Who { pid: 900, ..a };
        rig.process(again, Some(again.process()));
    };
    for (label, step, moves) in [
        ("turned off and on", off_and_on, 0),
        ("behind another kind", behind_another_kind, 0),
        ("exited", exited, 1),
        ("exited while off", exited_while_off, 1),
        ("started again", started_again, 1),
    ] {
        let mut rig = Rig::new();
        let a = rig.agent(CODEX, 1, "Dashboards");
        let c = rig.agent(CLAUDE, 3, "Gallery");
        rig.event(AgentEvent::SessionCleared {
            terminal: a.terminal,
        });
        rig.sent(c, "Dashboards", at(0));
        step(&mut rig, a);
        let b = rig.open(CODEX, 2);
        rig.detect(b, "Price API");
        rig.event(AgentEvent::Session {
            terminal: b.terminal,
            session: a.session(),
        });
        let read = ControlRequest::Read { caller: a.caller() };
        let ControlReply::Messages { messages, .. } = rig.ask(b, &read, at(0)) else {
            panic!("no messages: {label}")
        };
        assert_eq!(messages.len(), moves, "{label}");
    }
}

/// The terminals that end for a restart come back, so what waits for their agents is kept.
#[test]
fn a_restart_keeps_what_waits() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    rig.sent(a, "Price API", at(0));
    rig.h.r.end_for_restart();
    for who in [a, b] {
        rig.h.r.agent_terminal_gone(who.terminal);
    }
    rig.h.r.save_messages();
    rig.saved();
    assert_eq!(waiting(&rig.kept), 1);
}

/// While an upgrade hands the terminals over, a change here would be lost: the new server reads what was saved before.
#[test]
fn an_upgrade_refuses_calls_until_it_ends() {
    let mut rig = Rig::new();
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    rig.key(b, witty_protocol::KeyCode::Char('x'), 0, at(0));
    rig.sent(a, "Price API", at(0));
    rig.saved();
    let before = rig.kept.0.lock().len();
    let peer = rig.h.handoff();
    let caller = b.caller();
    let refused = rig.ask(b, &ControlRequest::Read { caller }, at(0));
    assert_eq!(code(refused), "restarting");
    rig.h.tick(at(6000));
    assert_eq!(rig.wakes(), [], "the new server wakes it");
    assert_eq!(rig.h.r.messages_deadline(), None);
    rig.saved();
    assert_eq!(rig.kept.0.lock().len(), before, "nothing is written");
    rig.h.fail_handoff();
    drop(peer);
    rig.h.tick(at(6000));
    assert_eq!(rig.wakes(), [b.terminal]);
    assert_eq!(rig.read(b).len(), 1);
}

/// A terminal the user closes does not come back.
#[test]
fn a_closed_terminal_fails_what_waits() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    rig.sent(a, "Price API", at(0));
    let term = b.terminal.into();
    rig.h.from(2, ClientMsg::CloseTerminal { term }, at(0));
    let saved = rig.saved().expect("a save");
    let closed = Delivery::Failed(Undelivered::Closed);
    assert_eq!(saved.messages[0].state, closed);
    assert_eq!(rig.read(a)[0].from, "Witty", "its sender is told");
}

/// After a panic the state is not trusted: the last good save stays.
#[test]
fn a_frozen_router_saves_nothing() {
    let mut rig = Rig::new();
    let (a, _b) = rig.pair();
    rig.saved();
    let before = rig.kept.0.lock().len();
    rig.h.r.messages.freeze();
    rig.sent(a, "Price API", at(0));
    rig.saved();
    assert_eq!(rig.kept.0.lock().len(), before);
}
