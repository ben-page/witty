//! The question at the limit: asked on the sender's connection, answered there, and withdrawn with it.

use std::time::{Duration, Instant};

use super::super::state::is_gone;
use super::rig::*;
use crate::router::Wake;
use crate::router::test_support::LIVENESS;
use witty_agents::{ControlClient, ControlReply, ControlRequest};
use witty_core::messaging::{Delivery, Pair, Sender, Undelivered};
use witty_core::{AgentEvent, TerminalId as CoreId};
use witty_protocol::{
    BroadcastChoice, BroadcastInput, ClientMsg, KeyCode, KeyEvent, KeyKind, KeyName, SplitDir,
    TerminalId, WireText,
};

/// Six messages between the two at `at(0)`.
fn six(rig: &mut Rig, a: Who, b: Who) {
    for _ in 0..3 {
        rig.sent(a, "Price API", at(0));
        rig.sent(b, "Dashboards", at(0));
    }
}

/// The seventh message, sent at `at(1000)`: its connection, with the question open.
fn seventh(rig: &mut Rig, a: Who, b: Who) -> ControlClient {
    six(rig, a, b);
    let mut c = rig.message(a, "Price API", at(1000));
    let ControlReply::Ask { question } = recv(&mut c) else {
        panic!("no question")
    };
    assert_eq!(
        question,
        "\"Dashboards\" and \"Price API\" have exchanged 6 messages without you. Let them continue?"
    );
    c
}

/// The answer `action`, which arrives `ms` after the question and is handled at once.
fn answer(rig: &mut Rig, c: &mut ControlClient, action: &str, ms: u64) -> ControlReply {
    answer_handled(rig, c, action, ms, ms)
}

/// The answer `action`, which arrives `ms` after the question and is handled `handled` after it.
fn answer_handled(
    rig: &mut Rig,
    c: &mut ControlClient,
    action: &str,
    ms: u64,
    handled: u64,
) -> ControlReply {
    rig.answer(c, action, Duration::from_millis(ms), at(1000 + handled))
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

/// The loop's wait, which the end of a question's connection ends. Another timer of the router may end it first, when
/// the tests run for longer than that takes.
fn wait_for_the_end(rig: &mut Rig) {
    let bound = Instant::now() + LIVENESS;
    while !rig.h.r.messages.question_ends().any(is_gone) {
        assert!(matches!(rig.h.r.next(bound), Wake::Timeout));
        assert!(Instant::now() < bound, "only the time ended the wait");
    }
}

const STOPPED: Delivery = Delivery::Failed(Undelivered::UserStopped);
const EXITED: Delivery = Delivery::Failed(Undelivered::AgentExited);
const UNANSWERED: Delivery = Delivery::Failed(Undelivered::Unanswered);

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
        for (from, to) in [(a, "Price API"), (b, "Dashboards")] {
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
        assert_eq!(newest(&rig), UNANSWERED);
        // The pair is not stopped: it asks again, until the user's Enter.
        let mut again = rig.message(a, "Price API", at(1000));
        assert!(matches!(recv(&mut again), ControlReply::Ask { .. }));
        assert_eq!(
            error(answer(&mut rig, &mut again, action, 0)).0,
            "not_shown"
        );
        rig.enter(a, at(2000));
        rig.sent(a, "Price API", at(2000));
        rig.enter(a, at(2000));
        rig.read(a);
        rig.read(b);
    }
}

/// A busy router does not turn a program's answer into the user's.
#[test]
fn a_fast_answer_that_is_handled_late_is_none() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    let mut c = seventh(&mut rig, a, b);
    let reply = answer_handled(&mut rig, &mut c, "accept", 13, 5000);
    assert_eq!(code(reply), "not_shown");
    assert_eq!(newest(&rig), UNANSWERED);
}

/// Enter held down on the No of the form goes on in the prompt under it.
#[test]
fn a_held_enter_does_not_lift_the_stop() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    let mut c = seventh(&mut rig, a, b);
    rig.enter(a, at(3000));
    assert_eq!(code(answer(&mut rig, &mut c, "decline", 2001)), "declined");
    let enter = KeyCode::Named(KeyName::Enter);
    rig.key_of(KeyKind::Repeat, a, enter, 0, at(3100));
    let refused = recv(&mut rig.message(a, "Price API", at(4000)));
    assert_eq!(code(refused), "stopped");
}

#[test]
fn an_unknown_answer_sends_nothing() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    let mut c = seventh(&mut rig, a, b);
    assert_eq!(code(answer(&mut rig, &mut c, "yes", 5000)), "bad_request");
    assert_eq!((newest(&rig), open_questions(&rig)), (UNANSWERED, 0));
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
    assert_eq!((newest(&rig), open_questions(&rig)), (UNANSWERED, 0));
    let mut again = rig.message(a, "Price API", at(2000));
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
        let a = rig.agent(CODEX, 1, "Dashboards");
        let b = rig.agent(CODEX, 2, "Price API");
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
        assert_eq!(newest(&rig), EXITED, "closes: {closes}");
    }
}

/// One that the host knows by its hook alone, as Codex with a flag it does not know.
#[test]
fn an_agent_without_a_known_process_ends_its_question_too() {
    let mut rig = Rig::new();
    let a = rig.open(CODEX, 1);
    rig.detect_by_hook(a, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    let mut c = seventh(&mut rig, a, b);
    let terminal = a.terminal;
    rig.event(AgentEvent::Ended { terminal });
    assert_eq!(open_questions(&rig), 0);
    assert_eq!(code(recv(&mut c)), "exited");
    // The next one there is not held up by it: the user's Enter restarts its count.
    let next = Who { pid: 555, ..a };
    rig.detect_by_hook(next, "Dashboards");
    rig.sent(next, "Price API", at(2000));
    assert!(rig.count().contains(&1), "{:?}", rig.count());
    rig.enter(next, at(2000));
    assert!(!rig.count().contains(&1), "{:?}", rig.count());
}

/// Another kind of agent in its place, with nothing said of its end.
#[test]
fn an_agent_of_another_kind_ends_the_question_of_one_without_a_known_process() {
    let mut rig = Rig::new();
    let a = rig.open(CODEX, 1);
    rig.detect_by_hook(a, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    let mut c = seventh(&mut rig, a, b);
    let next = Who {
        adapter: CLAUDE,
        pid: 555,
        ..a
    };
    rig.detect_by_hook(next, "Dashboards");
    assert_eq!(open_questions(&rig), 0);
    assert_eq!(code(recv(&mut c)), "exited");
}

/// A new process in the terminal, with nothing said of the old one's end.
#[test]
fn an_agent_replaced_in_place_loses_its_question_and_its_waiter() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    let mut waiter = rig.wait(a, false, at(0));
    let mut c = seventh(&mut rig, a, b);
    recv(&mut waiter);
    rig.read(a);
    let mut waiter = rig.wait(a, false, at(1000));
    let next = Who { pid: 555, ..a };
    rig.process(a, Some(next.process()));
    assert_eq!(open_questions(&rig), 0);
    assert_eq!(code(recv(&mut c)), "exited");
    assert!(!rig.h.r.messages.has_waiter(a.terminal));
    assert_eq!(code(recv(&mut waiter)), "exited");
}

#[test]
fn turning_a_kind_off_ends_its_questions() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    let mut c = seventh(&mut rig, a, b);
    rig.event(messaging(CLAUDE, false));
    assert_eq!(open_questions(&rig), 0);
    assert_eq!(code(recv(&mut c)), "kind_off");
    assert_eq!(newest(&rig), STOPPED);
}

/// How the agent that a question is about can go.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Goes {
    TerminalCloses,
    Exits,
    IsReplaced,
}

/// The user can no longer let the two go on, and is not asked to. That is no answer of theirs.
#[test]
fn the_end_of_the_agent_that_a_question_is_about_ends_it() {
    for how in [Goes::TerminalCloses, Goes::Exits, Goes::IsReplaced] {
        let mut rig = Rig::new();
        let a = rig.agent(CLAUDE, 1, "Dashboards");
        let b = rig.agent(CODEX, 2, "Price API");
        let mut c = seventh(&mut rig, a, b);
        assert_eq!(rig.h.r.needs_you_count(), 1);
        match how {
            Goes::TerminalCloses => {
                let term = b.terminal.into();
                rig.h.from(2, ClientMsg::CloseTerminal { term }, at(2000));
            }
            Goes::Exits => rig.process(b, None),
            Goes::IsReplaced => {
                let next = Who { pid: 555, ..b };
                rig.process(b, Some(next.process()));
            }
        }
        assert_eq!(open_questions(&rig), 0, "{how:?}");
        assert_eq!(rig.h.r.needs_you_count(), 0, "{how:?}");
        let ControlReply::Error { code, text } = recv(&mut c) else {
            panic!("no refusal")
        };
        assert_eq!(code, "receiver_exited", "{how:?}");
        assert_eq!(text, "That agent has exited. The message was not sent.");
        assert_eq!(newest(&rig), EXITED, "{how:?}");
        let stopped = |p: &Pair| p.stopped.is_some();
        assert!(!rig.h.r.messages.mailbox.pairs().any(stopped), "{how:?}");
        // The same session again: the two are still at the limit.
        if how != Goes::TerminalCloses {
            rig.detect(Who { pid: b.pid, ..b }, "Price API");
            let mut again = rig.message(a, "Price API", at(3000));
            assert!(matches!(recv(&mut again), ControlReply::Ask { .. }));
        }
    }
}

/// The terminals close with this server only, and what is saved for the next one no longer changes.
#[test]
fn before_a_restart_a_question_about_a_closed_terminal_stays() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    let _c = seventh(&mut rig, a, b);
    rig.h.r.messages.freeze();
    let term = b.terminal.into();
    rig.h.from(2, ClientMsg::CloseTerminal { term }, at(2000));
    assert_eq!(open_questions(&rig), 1);
    assert_eq!(newest(&rig), Delivery::NotSent);
}

/// One that the host knows by its hook alone.
#[test]
fn a_question_about_an_agent_without_a_known_process_ends_with_it() {
    let mut rig = Rig::new();
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let b = rig.open(CODEX, 2);
    rig.detect_by_hook(b, "Price API");
    let mut c = seventh(&mut rig, a, b);
    let terminal = b.terminal;
    rig.event(AgentEvent::Ended { terminal });
    assert_eq!(open_questions(&rig), 0);
    assert_eq!(code(recv(&mut c)), "receiver_exited");
}

/// The terminal's own switch does the same as its kind's.
#[test]
fn turning_messages_off_in_the_receivers_terminal_ends_the_question() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    let mut c = seventh(&mut rig, a, b);
    let term = b.terminal.into();
    rig.h.from(
        2,
        ClientMsg::SetTerminalMessages { term, on: false },
        at(2000),
    );
    assert_eq!(open_questions(&rig), 0);
    assert_eq!(rig.h.r.needs_you_count(), 0);
    let ControlReply::Error { code, text } = recv(&mut c) else {
        panic!("no refusal")
    };
    assert_eq!(code, "receiver_off");
    assert_eq!(
        text,
        "Messages between agents are turned off for that agent. The user can turn them on in Witty."
    );
    assert_eq!(newest(&rig), STOPPED, "the user did that");
    let stopped = |p: &Pair| p.stopped.is_some();
    assert!(!rig.h.r.messages.mailbox.pairs().any(stopped));
}

/// The agent that asks hears what ended its question, and not that the user said no.
#[test]
fn turning_the_receivers_kind_off_ends_the_question() {
    let mut rig = Rig::new();
    let a = rig.agent(CODEX, 1, "Dashboards");
    let b = rig.agent(CLAUDE, 2, "Price API");
    let mut c = seventh(&mut rig, a, b);
    rig.event(messaging(CLAUDE, false));
    assert_eq!(open_questions(&rig), 0);
    let ControlReply::Error { code, text } = recv(&mut c) else {
        panic!("no refusal")
    };
    assert_eq!(code, "receiver_off");
    assert_eq!(
        text,
        "Messages between agents are turned off for that agent. The user can turn them on in Witty."
    );
    assert_eq!(newest(&rig), STOPPED);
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
        &b"\x1b]0;Dashboards\x07"[..],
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
    rig.detect(a, "Dashboards");
    rig.enter(a, at(0));
    assert_eq!(rig.count(), Vec::<u32>::new());
}

/// The question is the sender's: its terminal needs the user, not the receiver's.
#[test]
fn a_terminal_that_asks_needs_the_user() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    assert!(!rig.h.r.messages.asks_in(a.terminal));
    let _c = seventh(&mut rig, a, b);
    assert!(rig.h.r.messages.asks_in(a.terminal));
    assert!(!rig.h.r.messages.asks_in(b.terminal), "only the sender's");
}

/// Splits `a`'s tab. Gives the new pane, and a broadcast of `input` to both that the user reviewed in window 1.
fn broadcast(rig: &mut Rig, a: Who, input: BroadcastInput) -> (CoreId, ClientMsg) {
    let (term, dir) = (a.terminal.into(), SplitDir::Down);
    rig.h.from(1, ClientMsg::Split { term, dir }, at(0));
    let focused = true;
    rig.h.from(1, ClientMsg::WindowFocused { focused }, at(0));
    let ws = rig.h.r.model.workspace_of(a.terminal).expect("workspace");
    let tab = &rig.h.r.model.workspace(ws).expect("workspace").tabs[0];
    let (tab, focused, panes) = (tab.id, tab.focused().expect("a pane"), tab.terminals());
    assert_eq!(panes.len(), 2);
    let members = [panes[0], panes[1]].map(|t| (TerminalId::from(t), BroadcastChoice::Selected));
    let msg = ClientMsg::Broadcast {
        tab: tab.into(),
        focused: focused.into(),
        members: members.into(),
        input,
    };
    (panes[1], msg)
}

/// A key for every selected pane of a tab would answer the question of one of them.
#[test]
fn a_broadcast_key_does_not_reach_a_question() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    let (_, x) = broadcast(&mut rig, a, BroadcastInput::Text(WireText::cut("x")));
    let script = rig.h.terminal(a.terminal);
    rig.h.from(1, x.clone(), at(0));
    assert_eq!(script.take_written(), b"x");
    let _c = seventh(&mut rig, a, b);
    rig.h.from(1, x, at(2000));
    assert_eq!(script.take_written(), b"");
}

/// The user's Enter in every selected pane is theirs in each.
#[test]
fn a_broadcast_enter_restarts_the_counts_of_every_pane() {
    let mut rig = Rig::new();
    let (a, _b) = rig.pair();
    let key = KeyEvent::new(KeyCode::Named(KeyName::Enter), KeyKind::Press);
    let (terminal, enter) = broadcast(&mut rig, a, BroadcastInput::Key(key));
    let c = Who {
        terminal,
        pid: 301,
        ..a
    };
    rig.detect(c, "Tags");
    rig.sent(a, "Price API", at(0));
    rig.sent(c, "Price API", at(0));
    assert_eq!(rig.count(), [1, 1]);
    rig.h.from(1, enter, at(1000));
    assert_eq!(rig.count(), Vec::<u32>::new());
}

/// `pause_after` applies from the start and from a reload on.
#[test]
fn a_changed_limit_applies_at_once() {
    let mut rig = Rig::with(Kept::default(), |cfg| cfg.settings.pause_after = 2);
    let (a, _b) = rig.pair();
    rig.sent(a, "Price API", at(0));
    rig.sent(a, "Price API", at(0));
    let mut c = rig.message(a, "Price API", at(0));
    assert!(matches!(recv(&mut c), ControlReply::Ask { .. }));
    drop(c);
    wait_for_the_end(&mut rig);
    let mut settings = crate::router::test_support::config().settings;
    settings.pause_after = 3;
    rig.h.reload(settings, at(0));
    rig.sent(a, "Price API", at(0));
}

/// After an upgrade that lost the last save the question says why it is asked, and no number of messages.
#[test]
fn a_question_after_a_lost_answer_says_so() {
    let mut rig = Rig::new();
    rig.h.r.messages.ask_every_pair();
    let (a, b) = rig.pair();
    let mut settings = crate::router::test_support::config().settings;
    settings.pause_after = 50;
    rig.h.reload(settings, at(0));
    let mut c = rig.message(a, "Price API", at(1000));
    let ControlReply::Ask { question } = recv(&mut c) else {
        panic!("no question")
    };
    assert_eq!(
        question,
        "Witty may have lost your last answer about messages between \"Dashboards\" and \"Price API\". Let them continue?"
    );
    let pairs = rig.h.r.messages.pair_views();
    let told: Vec<_> = pairs.iter().map(|p| (p.asking, p.without_user)).collect();
    assert_eq!(
        told,
        [(Some(a.terminal.into()), None)],
        "nor do the windows"
    );
    let reply = answer(&mut rig, &mut c, "accept", 5000);
    assert!(matches!(reply, ControlReply::Sent { .. }), "{reply:?}");
    rig.sent(b, "Dashboards", at(7000));
    assert_eq!(rig.count(), [2], "the count is one of messages again");
}
