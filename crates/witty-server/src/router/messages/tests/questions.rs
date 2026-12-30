//! The question at the limit: asked on the sender's connection, answered there, and withdrawn with it.

use std::time::Instant;

use super::rig::*;
use crate::router::Wake;
use crate::router::test_support::LIVENESS;
use witty_agents::{ControlClient, ControlReply, ControlRequest};
use witty_core::AgentEvent;
use witty_core::messaging::{Delivery, Sender, Undelivered};
use witty_protocol::{
    BroadcastChoice, BroadcastInput, ClientMsg, KeyCode, KeyName, SplitDir, TerminalId, WireText,
};

/// Six messages between the two at `at(0)`.
fn six(rig: &mut Rig, a: Who, b: Who) {
    for _ in 0..3 {
        rig.sent(a, "Level map", at(0));
        rig.sent(b, "Encounters", at(0));
    }
}

/// The seventh message, sent at `at(1000)`: its connection, with the question open.
fn seventh(rig: &mut Rig, a: Who, b: Who) -> ControlClient {
    six(rig, a, b);
    let mut c = rig.message(a, "Level map", at(1000));
    let ControlReply::Ask { question } = recv(&mut c) else {
        panic!("no question")
    };
    assert_eq!(
        question,
        "Encounters and Level map have exchanged 6 messages without you. Let them continue?"
    );
    c
}

/// The answer `action`, which arrives `ms` after the question.
fn answer(rig: &mut Rig, c: &mut ControlClient, action: &str, ms: u64) -> ControlReply {
    let action = action.to_owned();
    c.send(&ControlRequest::Answer { action }).expect("send");
    rig.arrives(at(1000 + ms));
    recv(c)
}

fn open_questions(rig: &Rig) -> usize {
    rig.h.r.messages.question_ends().count()
}

/// How the newest message of an agent ended.
fn newest(rig: &Rig) -> Delivery {
    let messages = rig.h.r.messages.mailbox.messages();
    let mut newest = messages.iter().rev().filter(|m| m.from != Sender::Witty);
    newest.next().expect("a message").state.clone()
}

/// The loop's wait, which the end of a question's connection ends.
fn wait_for_the_end(rig: &mut Rig) {
    let bound = Instant::now() + LIVENESS;
    assert!(matches!(rig.h.r.next(bound), Wake::Timeout));
    assert!(Instant::now() < bound, "only the time ended the wait");
}

const STOPPED: Delivery = Delivery::Failed(Undelivered::UserStopped);

#[test]
fn the_seventh_send_asks_on_its_connection() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    let mut c = seventh(&mut rig, a, b);
    assert_eq!(rig.read(b).len(), 3, "the held one is not among them");
    let reply = answer(&mut rig, &mut c, "accept", 5000);
    assert!(matches!(reply, ControlReply::Sent { .. }), "{reply:?}");
    assert_eq!(rig.read(b).len(), 1, "it is sent now");
    assert_eq!(open_questions(&rig), 0);
    assert_eq!(rig.count(), [1], "the count starts again with it");
}

/// The keys that answer the form reach the server before the answer does.
#[test]
fn enter_then_decline_leaves_the_pair_stopped() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    for action in ["decline", "cancel"] {
        let mut c = seventh(&mut rig, a, b);
        rig.enter(a, at(3000));
        assert_eq!(code(answer(&mut rig, &mut c, action, 2001)), "declined");
        assert_eq!(newest(&rig), STOPPED, "nothing was sent");
        for (from, to) in [(a, "Level map"), (b, "Encounters")] {
            let refused = recv(&mut rig.message(from, to, at(4000)));
            assert_eq!(code(refused), "stopped", "later sends do not ask");
        }
        // The user's Enter once the form is gone lifts it.
        rig.enter(a, at(5000));
        rig.read(a);
        rig.read(b);
    }
}

/// An agent that cannot show a form answers within milliseconds.
#[test]
fn an_answer_faster_than_a_person_is_none() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    for action in ["accept", "decline", "cancel"] {
        let mut c = seventh(&mut rig, a, b);
        let (code, text) = error(answer(&mut rig, &mut c, action, 100));
        assert_eq!(code, "not_shown", "{action}");
        assert!(text.contains("Enter"), "{text}");
        assert_eq!(newest(&rig), STOPPED);
        // The pair is not stopped: it asks again, until the user's Enter.
        let mut again = rig.message(a, "Level map", at(1000));
        assert!(matches!(recv(&mut again), ControlReply::Ask { .. }));
        assert_eq!(
            error(answer(&mut rig, &mut again, action, 0)).0,
            "not_shown"
        );
        rig.enter(a, at(2000));
        rig.sent(a, "Level map", at(2000));
        rig.enter(a, at(2000));
        rig.read(a);
        rig.read(b);
    }
}

#[test]
fn an_unknown_answer_sends_nothing() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    let mut c = seventh(&mut rig, a, b);
    assert_eq!(code(answer(&mut rig, &mut c, "yes", 5000)), "bad_request");
    assert_eq!((newest(&rig), open_questions(&rig)), (STOPPED, 0));
}

/// The loop wakes for the end of a connection that a question is open on, and for its other events meanwhile.
#[test]
fn a_dropped_connection_withdraws_the_question() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    let c = seventh(&mut rig, a, b);
    drop(c);
    wait_for_the_end(&mut rig);
    rig.h.tick(at(2000));
    assert_eq!((newest(&rig), open_questions(&rig)), (STOPPED, 0));
    let mut again = rig.message(a, "Level map", at(2000));
    assert!(matches!(recv(&mut again), ControlReply::Ask { .. }));

    // A message while the question is open, and a timer.
    assert!(rig.h.r.rx.is_empty(), "nothing else waits");
    assert!(matches!(rig.h.r.next(Instant::now()), Wake::Timeout));
    assert_eq!(open_questions(&rig), 1);
}

/// Codex's server process outlives its terminals, so the connection of one that exits stays.
#[test]
fn an_agent_that_exits_ends_its_question() {
    for closes in [false, true] {
        let mut rig = Rig::new();
        let a = rig.agent(CODEX, 1, "Encounters");
        let b = rig.agent(CODEX, 2, "Level map");
        let mut c = seventh(&mut rig, a, b);
        // The user's answer crosses the exit.
        let action = "accept".to_owned();
        c.send(&ControlRequest::Answer { action }).expect("send");
        let late = rig.h.r.rx.recv_timeout(LIVENESS).expect("the answer");
        if closes {
            let term = a.terminal.into();
            rig.h.from(1, ClientMsg::CloseTerminal { term }, at(2000));
        } else {
            rig.process(a, None);
        }
        rig.h.msg(late, at(3000));
        assert_eq!(code(recv(&mut c)), "exited");
        assert_eq!(open_questions(&rig), 0);
        assert!(!matches!(
            newest(&rig),
            Delivery::Waiting | Delivery::Notified
        ));
    }
}

/// Only a key of a window is the user.
#[test]
fn an_agent_cannot_reset_the_count() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    six(&mut rig, a, b);
    let script = rig.h.terminal(a.terminal);
    // A title, a notification, a clipboard write, an echoed Enter and a bracketed paste, as a program prints them.
    for bytes in [
        &b"\x1b]0;Encounters\x07"[..],
        b"\x1b]9;done\x07",
        b"\x1b]52;c;aGk=\x07",
        b"\r\n",
        b"\x1b[200~yes\r\x1b[201~",
    ] {
        script.output(bytes);
        rig.h.tick(at(0));
    }
    // Text and a paste from the window are no Enter either, whatever they hold.
    let term = a.terminal.into();
    let text = WireText::cut("yes\r\n");
    rig.h.from(1, ClientMsg::Paste { term, text }, at(0));
    assert_eq!(rig.count(), [6]);
    // Shift+Enter is a new line in the agent's prompt.
    rig.key(a, KeyCode::Named(KeyName::Enter), 1, at(0));
    assert_eq!(rig.count(), [6]);
    // With Num Lock on, Enter is Enter.
    rig.key(a, KeyCode::Named(KeyName::Enter), 128, at(0));
    assert_eq!(rig.count(), Vec::<u32>::new());
}

/// The Enter of a shell that a stopped agent is behind is not for the agent.
#[test]
fn enter_while_the_agent_is_suspended_is_the_shells() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    six(&mut rig, a, b);
    let terminal = a.terminal;
    // Ctrl+Z.
    rig.event(AgentEvent::Ended { terminal });
    let running = true;
    rig.event(AgentEvent::Background { terminal, running });
    rig.enter(a, at(0));
    assert_eq!(rig.count(), [6]);
    // `fg`.
    let running = false;
    rig.event(AgentEvent::Background { terminal, running });
    rig.detect(a, "Encounters");
    rig.enter(a, at(0));
    assert_eq!(rig.count(), Vec::<u32>::new());
}

/// A key pressed in every selected terminal of a tab counts in each, and an open question keeps its terminal out of it.
#[test]
fn a_terminal_that_asks_needs_the_user() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    assert!(!rig.h.r.messages.asks_in(a.terminal));
    let _c = seventh(&mut rig, a, b);
    assert!(rig.h.r.messages.asks_in(a.terminal));
    assert!(!rig.h.r.messages.asks_in(b.terminal), "only the sender's");
}

/// A key for every selected pane of a tab would answer the question of one of them.
#[test]
fn a_broadcast_key_does_not_reach_a_question() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    let (term, dir) = (a.terminal.into(), SplitDir::Down);
    rig.h.from(1, ClientMsg::Split { term, dir }, at(0));
    let focused = true;
    rig.h.from(1, ClientMsg::WindowFocused { focused }, at(0));
    let ws = rig.h.r.model.workspace_of(a.terminal).expect("workspace");
    let tab = &rig.h.r.model.workspace(ws).expect("workspace").tabs[0];
    let (tab, focused, panes) = (tab.id, tab.focused().expect("a pane"), tab.terminals());
    assert_eq!(panes.len(), 2);
    let panes = [panes[0], panes[1]].map(|t| (TerminalId::from(t), BroadcastChoice::Selected));
    let broadcast = ClientMsg::Broadcast {
        tab: tab.into(),
        focused: focused.into(),
        members: panes.into(),
        input: BroadcastInput::Text(WireText::cut("x")),
    };
    let script = rig.h.terminal(a.terminal);
    rig.h.from(1, broadcast.clone(), at(0));
    assert_eq!(script.take_written(), b"x");
    let _c = seventh(&mut rig, a, b);
    rig.h.from(1, broadcast, at(2000));
    assert_eq!(script.take_written(), b"");
}

/// `pause_after` applies from the start and from a reload on.
#[test]
fn a_changed_limit_applies_at_once() {
    let mut rig = Rig::with(Kept::default(), |cfg| cfg.settings.pause_after = 2);
    let (a, _b) = rig.pair();
    rig.sent(a, "Level map", at(0));
    rig.sent(a, "Level map", at(0));
    let mut c = rig.message(a, "Level map", at(0));
    assert!(matches!(recv(&mut c), ControlReply::Ask { .. }));
    drop(c);
    wait_for_the_end(&mut rig);
    let mut settings = crate::router::test_support::config().settings;
    settings.pause_after = 3;
    rig.h.reload(settings, at(0));
    rig.sent(a, "Level map", at(0));
}
