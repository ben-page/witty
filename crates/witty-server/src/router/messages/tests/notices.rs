//! Notices: through an agent's waiter or the agent host, once, and never while the user types.

use super::rig::*;
use crate::router::RouterMsg;
use witty_agents::{AgentCmd, ControlReply, ControlRequest, ControlSink as _};
use witty_core::{AdapterId, AgentEvent, AgentSessionId, MESSAGE_NOTICE, WakeId};
use witty_protocol::{ClientMsg, KeyCode, KeyKind, KeyName, MessagesStateView, WireText};

fn is_notice(reply: &ControlReply) -> bool {
    matches!(reply, ControlReply::Notice { text } if text == MESSAGE_NOTICE)
}

#[test]
fn no_wake_within_five_seconds_of_a_key() {
    let mut rig = Rig::new();
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    assert_eq!(rig.h.r.messages_deadline(), None, "nothing is due");
    rig.key(b, KeyCode::Char('x'), 0, at(1000));
    assert_eq!(rig.sent(a, "Price API", at(2000)), "waiting");
    assert_eq!(rig.wakes(), []);
    // The loop wakes for it by itself.
    let due = rig.h.r.messages_deadline().expect("a deadline");
    assert_eq!(due, at(6000).at);
    // Once the layouts are saved, nothing else wakes it.
    rig.h.tick(at(5000));
    assert_eq!(rig.h.r.next_wake(at(3_600_000).at), due);
    rig.h.tick(at(5999));
    assert_eq!(rig.wakes(), []);
    rig.h.tick(at(6000));
    assert_eq!(rig.wakes(), [b.terminal]);
    assert_eq!(rig.h.r.messages_deadline(), None, "nothing more is due");
}

/// Text and a paste from the window hold a notice as a key does.
#[test]
fn text_and_pastes_hold_a_notice() {
    let mut rig = Rig::new();
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    let term = b.terminal.into();
    for msg in [
        ClientMsg::Text {
            term,
            text: WireText::cut("x"),
        },
        ClientMsg::Paste {
            term,
            text: WireText::cut("x"),
        },
    ] {
        rig.h.from(2, msg, at(0));
        assert_eq!(rig.sent(a, "Price API", at(1000)), "waiting");
        rig.read(b);
        rig.h.tick(at(10_000));
        rig.wakes();
    }
}

/// A key held down is still the user at the keyboard.
#[test]
fn a_held_key_holds_a_notice() {
    let mut rig = Rig::new();
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    let enter = KeyCode::Named(KeyName::Enter);
    rig.key_of(KeyKind::Repeat, b, enter, 0, at(1000));
    assert_eq!(rig.sent(a, "Price API", at(2000)), "waiting");
    assert_eq!(rig.wakes(), []);
}

/// Keys in a terminal without an agent, and in one with nothing to save, save nothing.
#[test]
fn a_key_saves_nothing() {
    let mut rig = Rig::new();
    let b = rig.agent(CODEX, 2, "Price API");
    let shell = rig.open(CLAUDE, 1);
    rig.saved();
    let before = rig.kept.0.lock().len();
    for who in [b, shell] {
        rig.key(who, KeyCode::Char('x'), 0, at(1000));
        rig.enter(who, at(1000));
    }
    rig.saved();
    assert_eq!(rig.kept.0.lock().len(), before);
}

/// Wake `n`, the first being 1, failed for `who` in its first session.
fn wake_failed(who: Who, n: u64) -> AgentEvent {
    AgentEvent::WakeFailed {
        terminal: who.terminal,
        session: who.session(),
        wake: WakeId::from(n),
        why: "it is gone".to_owned(),
    }
}

/// Wake `n` for `who` reached its program.
fn notice_taken(who: Who, n: u64) -> AgentEvent {
    AgentEvent::NoticeTaken {
        terminal: who.terminal,
        session: who.session(),
        wake: WakeId::from(n),
    }
}

/// The failure of a wake for the agent that was there before says nothing of the one there now.
#[test]
fn a_failed_wake_of_an_old_session_changes_nothing() {
    let mut rig = Rig::new();
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    let next = Who { pid: 555, ..b };
    rig.process(b, None);
    rig.detect(next, "Price API");
    rig.sent(a, "Price API", at(0));
    rig.event(wake_failed(b, 1));
    assert_eq!(rig.read(next).len(), 1);
    assert_eq!(rig.read(a), []);
}

/// The agent host could not wake it: the sender is told, by Witty.
#[test]
fn a_failed_wake_is_reported_to_the_sender() {
    let mut rig = Rig::new();
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    rig.sent(a, "Price API", at(0));
    assert_eq!(rig.wakes(), [b.terminal]);
    rig.event(wake_failed(b, 1));
    assert_eq!(rig.read(b), []);
    let told = rig.read(a);
    assert_eq!((told.len(), told[0].from.as_str()), (1, "Witty"));
    assert!(!told[0].from_user);
}

/// Each command answers for the messages it announced, not for those of another one.
#[test]
fn a_failed_wake_leaves_the_messages_of_another_wake_alone() {
    let mut rig = Rig::new();
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    rig.sent(a, "Price API", at(0));
    rig.sent(a, "Price API", at(0));
    rig.event(wake_failed(b, 1));
    let ids: Vec<String> = rig.read(b).into_iter().map(|m| m.id).collect();
    assert_eq!(ids, ["m2"], "the second wake is on its way");
    assert_eq!(rig.read(a).len(), 1, "the sender is told of the first");
}

/// Wakes that came while a command ran are one command, and what comes of it is said once.
#[test]
fn a_failed_wake_is_that_of_the_earlier_ones_nothing_was_said_of() {
    let mut rig = Rig::new();
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    for _ in 0..4 {
        rig.sent(a, "Price API", at(0));
    }
    rig.event(notice_taken(b, 1));
    rig.event(wake_failed(b, 3));
    let ids: Vec<String> = rig.read(b).into_iter().map(|m| m.id).collect();
    assert_eq!(ids, ["m1", "m4"]);
    let told = rig.read(a);
    assert_eq!(told.len(), 1, "once for both");
    assert!(told[0].text.contains("m2, m3"), "{}", told[0].text);
}

/// The reply that carried a message was lost, so it was announced once more: only that wake can fail it now.
#[test]
fn a_message_announced_again_does_not_fail_with_its_first_wake() {
    let mut rig = Rig::new();
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    rig.sent(a, "Price API", at(0));
    let caller = b.caller();
    let _c = rig.request(b.process(), &ControlRequest::Read { caller });
    let call = rig.next_call();
    let connection = call.connection;
    rig.h.msg(RouterMsg::Control(call), at(0));
    rig.h.msg(RouterMsg::ControlUndelivered(connection), at(0));
    assert_eq!(rig.wakes().len(), 2);
    rig.event(wake_failed(b, 1));
    assert_eq!(rig.read(a), []);
    rig.event(wake_failed(b, 2));
    assert_eq!(rig.read(a).len(), 1);
}

/// The agent host drops the wakes of a kind that is turned off and says nothing of them. What they announced waits, and
/// is announced once messages are on again.
#[test]
fn a_kind_turned_off_and_on_again_is_told_what_waits() {
    let mut rig = Rig::new();
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    rig.sent(a, "Price API", at(0));
    assert_eq!(rig.wakes(), [b.terminal]);
    rig.event(messaging(CODEX, false));
    assert_eq!(rig.h.r.messages.unsettled(b.terminal), 0, "none is awaited");
    rig.event(messaging(CODEX, true));
    assert_eq!(rig.wakes(), [b.terminal], "a new one");
    // A command that ran all the while says nothing of the new one.
    rig.event(wake_failed(b, 1));
    assert_eq!(rig.h.r.messages.unsettled(b.terminal), 1);
    assert_eq!(rig.read(b).len(), 1);
    assert_eq!(rig.read(a), []);
}

/// The Messages page says so, for no agent can list, read or send.
#[test]
fn agents_are_said_to_wait_for_a_socket_that_does_not_open() {
    let mut rig = Rig::new();
    let (a, _b) = rig.pair();
    assert_eq!(waits_for(&rig, a), None);
    rig.h.msg(RouterMsg::ControlSocket { open: false }, at(0));
    let why = waits_for(&rig, a).expect("a reason");
    assert!(why.contains("its socket for them did not open"), "{why}");
    assert!(why.ends_with("says why."), "not cut: {why}");
    rig.h.msg(RouterMsg::ControlSocket { open: true }, at(0));
    assert_eq!(waits_for(&rig, a), None);
}

/// The sessions that the agent host was asked to wake since the last call, or since [`Rig::wakes`].
fn woken(rig: &Rig) -> Vec<String> {
    let cmds = rig.cmds.take().into_iter();
    cmds.filter_map(|c| match c {
        AgentCmd::Wake { session, .. } => Some(session.to_string()),
        _ => None,
    })
    .collect()
}

/// The agent in `b`'s terminal goes on to `session`.
fn goes_on(b: Who, session: &AgentSessionId) -> AgentEvent {
    AgentEvent::Session {
        terminal: b.terminal,
        session: session.clone(),
    }
}

/// As [`Rig::read`], for the thread `session` in the process of `b`.
fn read_as(rig: &mut Rig, b: Who, session: &AgentSessionId) -> ControlReply {
    let mut caller = b.caller();
    caller.thread = Some(session.to_string());
    rig.ask(b, &ControlRequest::Read { caller }, at(0))
}

/// The agent goes on to another session (`/new` in Codex) while the wake for the old one runs. The message is for the
/// agent, so the new session is woken for it, and what comes of the old wake says nothing any more.
#[test]
fn a_message_announced_to_the_old_session_is_announced_to_the_new_one() {
    for typing in [false, true] {
        let mut rig = Rig::new();
        let a = rig.agent(CLAUDE, 1, "Dashboards");
        let b = rig.agent(CODEX, 2, "Price API");
        rig.sent(a, "Price API", at(0));
        assert_eq!(woken(&rig), [b.session().to_string()]);
        let new = AgentSessionId::new("s-new").expect("session id");
        rig.event(AgentEvent::SessionCleared {
            terminal: b.terminal,
        });
        if typing {
            rig.key(b, KeyCode::Char('x'), 0, at(0));
        }
        rig.event(goes_on(b, &new));
        rig.event(wake_failed(b, 1));
        rig.h.tick(at(5000));
        assert_eq!(woken(&rig), [new.to_string()], "typing: {typing}");
        rig.event(goes_on(b, &new));
        assert_eq!(woken(&rig), [] as [String; 0]);
        let old = read_as(&mut rig, b, &b.session());
        assert!(matches!(old, ControlReply::Error { .. }), "{old:?}");
        let ControlReply::Messages { messages, .. } = read_as(&mut rig, b, &new) else {
            panic!("no messages")
        };
        assert_eq!(messages.len(), 1);
        assert_eq!(rig.read(a), [], "it did not fail");
    }
}

/// The old session took the notice and read the message before the new one showed.
#[test]
fn a_message_that_the_old_session_read_is_not_announced_again() {
    let mut rig = Rig::new();
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    rig.sent(a, "Price API", at(0));
    rig.event(AgentEvent::SessionCleared {
        terminal: b.terminal,
    });
    assert_eq!(rig.read(b).len(), 1);
    rig.wakes();
    let new = AgentSessionId::new("s-new").expect("session id");
    rig.event(goes_on(b, &new));
    assert_eq!(rig.wakes(), []);
}

/// A rename shows no session for a moment.
#[test]
fn a_session_that_shows_again_is_not_told_twice() {
    let mut rig = Rig::new();
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    rig.sent(a, "Price API", at(0));
    assert_eq!(rig.wakes(), [b.terminal]);
    rig.event(AgentEvent::SessionCleared {
        terminal: b.terminal,
    });
    rig.event(goes_on(b, &b.session()));
    assert_eq!(rig.wakes(), []);
}

/// Its session turned out to be another terminal's, so the notice went there.
#[test]
fn a_message_announced_to_another_terminals_session_is_announced_again() {
    let mut rig = Rig::new();
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    let other = rig.agent(CODEX, 3, "Old API");
    rig.sent(a, "Price API", at(0));
    rig.wakes();
    rig.event(AgentEvent::SessionCleared {
        terminal: b.terminal,
    });
    rig.event(goes_on(other, &b.session()));
    assert_eq!(rig.wakes(), []);
    let new = AgentSessionId::new("s-new").expect("session id");
    rig.event(goes_on(b, &new));
    assert_eq!(rig.wakes(), [b.terminal]);
}

/// After `/new` a Codex shows no session until its first prompt. The one before is on no screen any more.
#[test]
fn a_message_to_an_agent_that_shows_no_session_waits_for_its_next() {
    let mut rig = Rig::new();
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    rig.event(AgentEvent::SessionCleared {
        terminal: b.terminal,
    });
    let why = rig.list(a).remove(0).reason.expect("a reason");
    assert!(why.contains("Messages wait until"), "{why}");
    assert_eq!(rig.sent(a, "Price API", at(0)), "waiting");
    rig.h.tick(at(60_000));
    assert_eq!(woken(&rig), [] as [String; 0]);
    assert_eq!(rig.h.r.messages_deadline(), None, "nothing is due");
    let new = AgentSessionId::new("s-new").expect("session id");
    rig.event(goes_on(b, &new));
    assert_eq!(woken(&rig), [new.to_string()]);
}

/// The agent host found the agent again, as after an upgrade, and has not matched its title yet.
#[test]
fn an_agent_found_again_is_woken_once_its_session_shows() {
    let mut rig = Rig::new();
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    rig.event(AgentEvent::Detected {
        terminal: b.terminal,
        adapter: AdapterId::new(CODEX).expect("adapter id"),
        name: "Codex".to_owned(),
        icon: None,
    });
    rig.process(b, Some(b.process()));
    rig.event(AgentEvent::Title {
        terminal: b.terminal,
        title: "Price API".to_owned(),
    });
    assert_eq!(rig.sent(a, "Price API", at(0)), "waiting");
    rig.h.tick(at(60_000));
    assert_eq!(rig.wakes(), []);
    rig.event(goes_on(b, &b.session()));
    assert_eq!(rig.wakes(), [b.terminal]);
}

/// That other session can be one that Witty knew before, from another terminal.
#[test]
fn an_agent_that_went_back_to_a_known_session_is_told_there() {
    let mut rig = Rig::new();
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let before = rig.agent(CODEX, 2, "Old API");
    rig.process(before, None);
    let b = rig.agent(CODEX, 3, "Price API");
    rig.sent(a, "Price API", at(0));
    rig.wakes();
    rig.event(goes_on(b, &before.session()));
    assert_eq!(woken(&rig), [before.session().to_string()]);
    rig.event(wake_failed(b, 1));
    assert_eq!(rig.read(a), []);
    let there = Who {
        pid: before.pid,
        ..b
    };
    rig.event(wake_failed(there, 2));
    assert_eq!(rig.read(a).len(), 1, "the sender is told");
}

/// Another agent runs in the terminal by the time the wake fails. The sender heard of that already.
#[test]
fn a_failed_wake_of_a_replaced_agent_changes_nothing() {
    let mut rig = Rig::new();
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    rig.sent(a, "Price API", at(0));
    rig.process(b, None);
    let next = Who { pid: 555, ..b };
    rig.detect(next, "Price API");
    assert_eq!(rig.read(a).len(), 1, "another session started there");
    rig.sent(a, "Price API", at(0));
    assert_eq!(rig.h.r.messages.unsettled(b.terminal), 1, "the new one's");
    let before = rig.saved().expect("a save").messages;
    rig.event(wake_failed(b, 1));
    assert_eq!(rig.saved().expect("a save").messages, before);
    assert_eq!(rig.read(a), []);
}

/// As above, and the next agent has a waiter, so no wake was ever for it.
#[test]
fn a_failed_wake_leaves_the_next_agents_notice_alone() {
    let mut rig = Rig::new();
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    rig.sent(a, "Price API", at(0));
    rig.process(b, None);
    let next = Who {
        adapter: CLAUDE,
        pid: 555,
        ..b
    };
    rig.detect(next, "Price API");
    let _waiter = rig.wait(next, false, at(0));
    assert_eq!(rig.sent(a, "Price API", at(0)), "notified");
    rig.event(wake_failed(b, 1));
    assert_eq!(rig.read(next).len(), 1);
}

/// The session goes on in another process, which is woken by itself: the old one's failure says nothing of that.
#[test]
fn a_failed_wake_of_the_same_session_in_an_old_process_changes_nothing() {
    let mut rig = Rig::new();
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    rig.sent(a, "Price API", at(0));
    rig.wakes();
    rig.process(b, Some(Who { pid: 777, ..b }.process()));
    rig.event(wake_failed(b, 1));
    rig.event(AgentEvent::Session {
        terminal: b.terminal,
        session: b.session(),
    });
    assert_eq!(rig.wakes(), [b.terminal]);
    assert_eq!(rig.read(a), []);
}

const NO_WAITER: &str = "It isn't waiting for messages: its last turn may have ended with an error. It gets them \
                         after its next turn.";

fn idle(who: Who, idle: bool) -> AgentEvent {
    AgentEvent::Idle {
        terminal: who.terminal,
        idle,
    }
}

/// What the view of `who`'s terminal says keeps messages from it.
fn waits_for(rig: &Rig, who: Who) -> Option<String> {
    match rig.h.r.messages.views.of(who.terminal).state {
        MessagesStateView::NotYet { why } => Some(why.into_string()),
        _ => None,
    }
}

/// `who` has a turn.
fn turn(rig: &mut Rig, who: Who) {
    rig.event(idle(who, false));
    rig.event(idle(who, true));
}

/// Claude Code "Dashboards", and Codex "Price API", which has had a turn.
fn sender_and_codex(rig: &mut Rig) -> (Who, Who) {
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    turn(rig, b);
    (a, b)
}

/// Codex runs each notice as a turn of its own, and its first turn reads everything.
#[test]
fn messages_sent_close_together_wake_a_codex_once() {
    let mut rig = Rig::new();
    let (a, b) = sender_and_codex(&mut rig);
    assert_eq!(rig.sent(a, "Price API", at(0)), "notified");
    rig.event(idle(b, false));
    for _ in 0..3 {
        assert_eq!(rig.sent(a, "Price API", at(1000)), "waiting");
    }
    assert_eq!(rig.wakes(), [b.terminal]);
    assert_eq!(rig.h.r.messages_deadline(), None, "the loop may sleep");
    assert_eq!(rig.read(b).len(), 4);
    rig.event(idle(b, true));
    assert_eq!(rig.wakes(), [], "nothing is left to read");

    // One that comes after the reading gets a notice at once, also in that turn.
    assert_eq!(rig.sent(a, "Price API", at(2000)), "notified");
    assert_eq!(rig.wakes(), [b.terminal]);
}

/// It is not woken again for the message that it ignored.
#[test]
fn a_codex_that_ignored_a_notice_is_told_of_later_messages_after_its_turn() {
    let mut rig = Rig::new();
    let (a, b) = sender_and_codex(&mut rig);
    rig.sent(a, "Price API", at(0));
    rig.event(idle(b, false));
    rig.sent(a, "Price API", at(0));
    rig.wakes();
    rig.event(idle(b, true));
    assert_eq!(rig.wakes(), [b.terminal]);
    turn(&mut rig, b);
    assert_eq!(rig.wakes(), [], "both were announced");
    assert_eq!(rig.sent(a, "Price API", at(0)), "notified");
    assert_eq!(rig.wakes(), [b.terminal]);
    assert_eq!(rig.read(b).len(), 3);
}

/// Codex takes the notice after the turn that runs, so the end of that one says nothing of it.
#[test]
fn a_turn_that_ran_before_the_notice_is_not_the_one_for_it() {
    let mut rig = Rig::new();
    let (a, b) = sender_and_codex(&mut rig);
    rig.event(idle(b, false));
    rig.sent(a, "Price API", at(0));
    rig.sent(a, "Price API", at(0));
    rig.event(idle(b, true));
    assert_eq!(rig.wakes(), [b.terminal]);
    turn(&mut rig, b);
    assert_eq!(rig.wakes(), [b.terminal]);
}

/// A later message does not wait for a turn that will not come, or that nobody would see.
#[test]
fn later_messages_wait_only_for_a_turn_that_is_still_to_come() {
    type End = fn(&mut Rig, Who);
    let cases: [(&str, End); 5] = [
        ("the notice failed", |rig, b| rig.event(wake_failed(b, 1))),
        ("the user discarded what it announced", |rig, b| {
            rig.h
                .from(b.window, ClientMsg::DiscardMessage { id: 1 }, at(0));
        }),
        ("another session, whose turns are unknown", |rig, b| {
            let new = AgentSessionId::new("s-new").expect("session id");
            rig.event(goes_on(b, &new));
        }),
        ("the same session, read from its start again", |rig, b| {
            rig.event(AgentEvent::SessionCleared {
                terminal: b.terminal,
            });
            rig.event(goes_on(b, &b.session()));
        }),
        ("another process", |rig, b| {
            rig.process(b, Some(Who { pid: 777, ..b }.process()));
            rig.event(goes_on(b, &b.session()));
        }),
    ];
    for (why, end) in cases {
        let mut rig = Rig::new();
        let (a, b) = sender_and_codex(&mut rig);
        rig.sent(a, "Price API", at(0));
        rig.sent(a, "Price API", at(0));
        assert_eq!(rig.wakes().len(), 1, "{why}");
        end(&mut rig, b);
        assert_eq!(rig.wakes().len(), 1, "{why}");
    }
}

/// Without its turns nothing would say that it ignored a notice.
#[test]
fn a_codex_whose_turns_are_not_seen_gets_a_notice_for_every_message() {
    let mut rig = Rig::new();
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    for said in [None, Some(true), Some(false)] {
        if let Some(said) = said {
            rig.event(idle(b, said));
        }
        for _ in 0..2 {
            assert_eq!(rig.sent(a, "Price API", at(0)), "notified", "{said:?}");
        }
        assert_eq!(rig.wakes().len(), 2, "{said:?}");
        rig.read(b);
        rig.enter(a, at(0));
    }
}

/// Claude Code runs no hook after a turn that ended with an error, so nothing waits for it then.
#[test]
fn an_idle_agent_without_a_waiter_says_why_after_ten_seconds() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    let mut waiter = rig.wait(b, false, at(0));
    rig.event(idle(b, true));
    rig.h.tick(at(60_000));
    assert_eq!(waits_for(&rig, b), None, "it waits");
    assert_eq!(rig.sent(a, "Price API", at(60_000)), "notified");
    assert!(is_notice(&recv(&mut waiter)));
    // The loop wakes for it by itself.
    assert_eq!(rig.h.r.messages_deadline(), Some(at(70_000).at));
    rig.h.tick(at(69_999));
    assert_eq!(waits_for(&rig, b), None);
    assert_eq!(rig.list(a)[0].reason, None);
    rig.h.tick(at(70_000));
    assert_eq!(waits_for(&rig, b).as_deref(), Some(NO_WAITER));
    assert_eq!(rig.h.r.messages_deadline(), None, "nothing more is due");
    let row = &rig.list(a)[0];
    assert!(row.can_receive);
    assert_eq!(row.reason.as_deref(), Some(NO_WAITER));
    assert_eq!(rig.sent(a, "Price API", at(70_000)), "waiting");

    // A needed restart is the stronger reason.
    let restart = |needed| AgentEvent::NeedsRestart {
        terminal: b.terminal,
        needed,
    };
    rig.event(restart(true));
    let reason = rig.list(a)[0].reason.clone().expect("a reason");
    assert!(reason.contains("again s-102"), "{reason}");
    rig.event(restart(false));

    let mut waiter = rig.wait(b, false, at(80_000));
    assert!(is_notice(&recv(&mut waiter)));
    rig.h.tick(at(80_000));
    assert_eq!(waits_for(&rig, b), None);
    assert_eq!(rig.list(a)[0].reason, None);
}

/// A turn can take long, and the next waiter starts a moment after its end.
#[test]
fn an_agent_at_work_and_one_between_two_waiters_are_not_said_to_miss_one() {
    let mut rig = Rig::new();
    let (_, b) = rig.pair();
    rig.h.tick(at(60_000));
    assert_eq!(waits_for(&rig, b), None, "nobody said that it is idle");
    for turn in 1..5 {
        let start = turn * 100_000;
        rig.h.tick(at(start));
        rig.event(idle(b, true));
        rig.h.tick(at(start));
        rig.h.tick(at(start + 9_000));
        rig.event(idle(b, false));
        rig.h.tick(at(start + 9_000));
        rig.h.tick(at(start + 60_000));
        assert_eq!(waits_for(&rig, b), None);
        assert_eq!(rig.h.r.messages_deadline(), None);
    }
    // Another process says for itself what it does.
    rig.event(idle(b, true));
    rig.process(b, None);
    rig.process(b, Some(b.process()));
    rig.h.tick(at(600_000));
    rig.h.tick(at(700_000));
    assert_eq!(waits_for(&rig, b), None);
}

/// Codex is woken through its session, and nothing is due where messages are off.
#[test]
fn only_an_agent_that_has_to_wait_can_miss_a_waiter() {
    let mut rig = Rig::new();
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    rig.event(idle(b, true));
    rig.h.tick(at(0));
    rig.h.tick(at(60_000));
    assert_eq!(waits_for(&rig, b), None);
    rig.event(messaging(CLAUDE, false));
    rig.event(idle(a, true));
    rig.h.tick(at(60_000));
    assert_eq!(rig.h.r.messages_deadline(), None);
    rig.h.tick(at(90_000));
    assert_eq!(waits_for(&rig, a), None);
}

/// Without its session's id there is no way to reach the agent: the list says so, and the notice waits for the id.
#[test]
fn an_agent_without_its_session_id_is_not_woken_and_the_list_says_why() {
    let mut rig = Rig::new();
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let b = rig.open(CODEX, 2);
    rig.event(AgentEvent::Detected {
        terminal: b.terminal,
        adapter: AdapterId::new(CODEX).expect("adapter id"),
        name: "Codex".to_owned(),
        icon: None,
    });
    rig.process(b, Some(b.process()));
    let title = "Price API".to_owned();
    rig.event(AgentEvent::Title {
        terminal: b.terminal,
        title,
    });
    let why = rig.list(a).remove(0).reason.expect("a reason");
    assert!(why.contains("session"), "{why}");
    assert_eq!(rig.sent(a, "Price API", at(0)), "waiting");
    rig.h.tick(at(60_000));
    assert_eq!(rig.wakes(), []);
    rig.event(AgentEvent::Session {
        terminal: b.terminal,
        session: b.session(),
    });
    assert_eq!(rig.wakes(), [b.terminal]);
}

/// However many messages wait, the receiver is woken once for them.
#[test]
fn a_message_wakes_the_receiver_once() {
    let mut rig = Rig::new();
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    rig.key(b, KeyCode::Char('x'), 0, at(0));
    rig.sent(a, "Price API", at(1000));
    rig.sent(a, "Price API", at(2000));
    rig.h.tick(at(5000));
    assert_eq!(rig.wakes(), [b.terminal]);
    rig.h.tick(at(60_000));
    assert_eq!(rig.wakes(), [], "not again while it leaves them unread");
    assert_eq!(rig.read(b).len(), 2);
    assert_eq!(rig.sent(a, "Price API", at(61_000)), "notified");
    assert_eq!(rig.wakes(), [b.terminal]);
}

#[test]
fn a_waiter_gets_one_notice_and_no_more() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    let mut waiter = rig.wait(b, false, at(0));
    assert_eq!(rig.sent(a, "Price API", at(0)), "notified");
    assert!(is_notice(&recv(&mut waiter)));
    // A new waiter, after the agent's turn, is not told again of what it was told of.
    let mut next = rig.wait(b, false, at(0));
    rig.h.tick(at(60_000));
    assert!(rig.h.r.messages.has_waiter(b.terminal), "it still waits");
    assert_eq!(rig.sent(a, "Price API", at(60_000)), "notified");
    assert!(is_notice(&recv(&mut next)));
    assert_eq!(rig.read(b).len(), 2);
}

/// Without a waiter there is no way to tell it, so the notice waits for the next one.
#[test]
fn a_waiter_that_connects_later_gets_the_notice_at_once() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    assert_eq!(rig.sent(a, "Price API", at(0)), "waiting");
    assert_eq!(rig.h.r.messages_deadline(), None, "no timer for it");
    let mut waiter = rig.wait(b, false, at(0));
    assert!(is_notice(&recv(&mut waiter)));
}

#[test]
fn the_newest_waiter_replaces_the_older() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    let mut old = rig.wait(b, false, at(0));
    let mut new = rig.wait(b, false, at(0));
    assert!(matches!(recv(&mut old), ControlReply::Replaced));
    rig.sent(a, "Price API", at(0));
    assert!(is_notice(&recv(&mut new)));
}

/// A waiter that connects again never saw the last notice.
#[test]
fn a_reconnecting_waiter_is_told_again() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    let mut waiter = rig.wait(b, false, at(0));
    rig.sent(a, "Price API", at(0));
    recv(&mut waiter);
    let mut again = rig.wait(b, true, at(0));
    assert!(is_notice(&recv(&mut again)));
}

/// A notice that was not written is given to the next waiter.
#[test]
fn an_undelivered_notice_is_given_again() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    let mut waiter = rig.wait(b, false, at(0));
    rig.sent(a, "Price API", at(0));
    recv(&mut waiter);
    let connection = rig.h.r.messages.last_noticed(b.terminal).expect("a notice");
    rig.sink.undelivered(connection);
    rig.arrives(at(0));
    let mut next = rig.wait(b, false, at(0));
    assert!(is_notice(&recv(&mut next)));
}

/// A waiter that left as its notice was given never got it: the next one does.
#[test]
fn a_notice_for_a_waiter_that_has_left_is_given_again() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    let caller = b.caller();
    let reconnecting = false;
    let wait = ControlRequest::Wait {
        caller,
        reconnecting,
    };
    let c = rig.request(b.process(), &wait);
    let call = rig.next_call();
    let (reply, gone) = (call.reply.clone(), call.gone.clone());
    rig.h.msg(RouterMsg::Control(call), at(0));
    rig.hang_up(c, &reply, &gone);
    assert_eq!(rig.sent(a, "Price API", at(0)), "waiting");
    let mut next = rig.wait(b, false, at(0));
    assert!(is_notice(&recv(&mut next)));
}

/// A restarted server hears from the waiters before it has looked at the terminals. The message was announced by the
/// server before, on a connection that broke.
#[test]
fn a_waiter_that_is_back_before_its_agent_is_told_again() {
    let kept = Kept::default();
    let saved = {
        let mut rig = Rig::with(kept.clone(), |_| {});
        let (a, b) = rig.pair();
        let mut waiter = rig.wait(b, false, at(0));
        rig.sent(a, "Price API", at(0));
        recv(&mut waiter);
        rig.saved().expect("a save")
    };
    let kept = Kept::default();
    kept.0.lock().push(saved);
    let mut rig = Rig::with(kept, |_| {});
    let _a = rig.open(CLAUDE, 1);
    // The same session as before, in a new process.
    let b = rig.open(CLAUDE, 2);
    let mut waiter = rig.wait(b, true, at(0));
    rig.detect(b, "Price API");
    assert!(is_notice(&recv(&mut waiter)));
    assert_eq!(rig.read(b).len(), 1);
}

/// An agent's first waiter can come before the host has seen that the agent took another's place.
#[test]
fn a_waiter_that_is_there_before_its_agent_replaces_another_is_kept() {
    let mut rig = Rig::new();
    let old = rig.open(CODEX, 1);
    rig.detect_by_hook(old, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    let new = Who {
        adapter: CLAUDE,
        pid: 555,
        ..old
    };
    let mut waiter = rig.wait(new, false, at(0));
    rig.detect(new, "Dashboards");
    rig.sent(b, "Dashboards", at(0));
    assert!(is_notice(&recv(&mut waiter)));
}

/// A waiter of a process that turns out not to be the agent is let go.
#[test]
fn a_waiter_of_another_process_is_refused() {
    let mut rig = Rig::new();
    let b = rig.open(CLAUDE, 2);
    let nested = Who { pid: 999, ..b };
    let mut early = rig.wait(nested, false, at(0));
    rig.detect(b, "Price API");
    assert_eq!(code(recv(&mut early)), "not_the_agent");
    let mut late = rig.wait(nested, false, at(0));
    assert_eq!(code(recv(&mut late)), "not_the_agent");
}
