//! Who calls, and what a call is told.

use super::rig::*;
use crate::router::RouterMsg;
use witty_agents::{Caller, ControlRequest, ControlSink as _, MessageRow};
use witty_core::messaging::{Delivery, MAX_MESSAGE_TEXT, MAX_UNREAD, MessageId, SendOutcome};
use witty_core::{AgentEvent, Status};
use witty_protocol::ClientMsg;

#[test]
fn a_claude_process_that_is_not_the_agent_is_refused() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    rig.sent(a, "Price API", at(0));
    // An agent started by the agent in the terminal: its nearest agent process is itself.
    let nested = Who { pid: 999, ..b };
    let caller = nested.caller();
    let refused = rig.ask(nested, &ControlRequest::Read { caller }, at(0));
    assert_eq!(code(refused), "not_the_agent");
    // The agent of another terminal that names this one.
    let caller = b.caller();
    let refused = rig.ask(a, &ControlRequest::Read { caller }, at(0));
    assert_eq!(code(refused), "not_the_agent");
    assert_eq!(rig.read(b).len(), 1, "it is still unread");
}

/// The id of an agent is looked up for each call: another agent in the same terminal is another one.
#[test]
fn a_new_agent_in_the_terminal_gets_none_of_the_old_ones_messages() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    rig.sent(a, "Price API", at(0));
    rig.process(b, None);
    let next = Who { pid: 555, ..b };
    rig.detect(next, "Price API");
    assert_eq!(rig.read(next), []);
}

/// An agent is a command of its shell, which has run for long. One that said it is done, and was looked at, is idle all
/// the same. Of one that says nothing, only the command is known.
#[test]
fn an_idle_agent_is_not_listed_as_working() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    let program = rig.h.terminal(b.terminal);
    let shell = rig.h.r.terminals.get(b.terminal).expect("its terminal");
    program.set_foreground(Some(shell.shell_pid() + 1));
    program.output(b"\x1b]133;C\x07");
    rig.h.tick(at(0));
    rig.h.r.poll_status();
    rig.h.tick(at(11_000));
    let listed = |rig: &mut Rig| rig.list(a)[0].status.clone();
    assert_eq!(listed(&mut rig), "working", "it has said nothing");

    for (says, unseen) in [("done", "done"), ("idle", "idle")] {
        program.output(format!("\x1b]7501;state={says}\x1b\\").as_bytes());
        rig.h.tick(at(11_000));
        assert_eq!(listed(&mut rig), unseen);
        let term = b.terminal.into();
        rig.h
            .from(b.window, ClientMsg::MarkSeen { term }, at(11_000));
        assert_eq!(listed(&mut rig), "idle", "{says}, and seen");
    }
    let shown = rig.h.r.status.board().status(b.terminal);
    assert_eq!(shown, Status::Working, "its tab shows the command");
    program.output(b"\x1b]7501;state=working\x1b\\");
    rig.h.tick(at(11_000));
    assert_eq!(listed(&mut rig), "working");
}

/// A peer that hung up before its request was handled saw nothing.
#[test]
fn a_reader_that_has_left_marks_nothing_read() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    rig.sent(a, "Price API", at(0));
    let caller = b.caller();
    let c = rig.request(b.process(), &ControlRequest::Read { caller });
    let call = rig.next_call();
    rig.hang_up(c, &call.reply, &call.gone);
    rig.h.msg(RouterMsg::Control(call), at(0));
    assert_eq!(rig.read(b).len(), 1);
}

/// A reply that was taken but not written: its messages come back, once, and are announced again.
#[test]
fn messages_whose_reply_was_lost_are_unread_again() {
    let mut rig = Rig::new();
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    rig.sent(a, "Price API", at(0));
    rig.sent(a, "Price API", at(0));
    let caller = b.caller();
    let mut c = rig.request(b.process(), &ControlRequest::Read { caller });
    let call = rig.next_call();
    let connection = call.connection;
    rig.h.msg(RouterMsg::Control(call), at(0));
    recv(&mut c);
    // A later one, read by another reader meanwhile, stays read.
    rig.sent(a, "Price API", at(0));
    assert_eq!(rig.read(b).len(), 1);
    rig.wakes();
    rig.sink.undelivered(connection);
    rig.arrives(at(0));
    assert_eq!(rig.wakes(), [b.terminal], "they are announced again");
    assert_eq!(rig.read(b).len(), 2);
    // Read by the second reader, they are no longer the first one's.
    rig.sink.undelivered(connection);
    rig.arrives(at(0));
    assert_eq!(rig.read(b), []);
}

/// Gives `to` `rounds` times 20 unread messages of the largest size from `from`, as after as many readings whose replies
/// were lost. Their text has `c` all through.
fn fill(rig: &mut Rig, from: Who, to: Who, rounds: u64, c: char) {
    let mailbox = &mut rig.h.r.messages.mailbox;
    let a = from.terminal;
    let [from, to] = [from, to].map(|w| mailbox.party_at(w.terminal).expect("an agent").id);
    let now = at(0).unix_ms;
    let text = c.to_string().repeat(MAX_MESSAGE_TEXT / c.len_utf8());
    let mut readings: Vec<MessageId> = Vec::new();
    for _ in 0..rounds {
        for _ in 0..MAX_UNREAD {
            mailbox.user_typed(a, true, now);
            let sent = mailbox.send(from, to, text.clone(), now).expect("sent");
            assert!(matches!(sent, SendOutcome::Sent(_)), "{sent:?}");
        }
        readings.extend(mailbox.read(to).iter().map(|m| m.id));
    }
    mailbox.read_lost(&readings, now);
}

/// A control character takes six bytes in a reply, so these are more than one reply holds.
#[test]
fn a_reading_too_large_for_one_reply_comes_in_parts() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    fill(&mut rig, a, b, 4, '\u{1}');
    let unread: Vec<String> = {
        let messages = rig.h.r.messages.mailbox.messages().iter();
        messages.map(|m| m.id.to_string()).collect()
    };
    assert_eq!(unread.len(), 80);

    let ids = |rows: &[MessageRow]| -> Vec<String> { rows.iter().map(|m| m.id.clone()).collect() };
    let (first, more) = rig.read_part(b);
    assert!(more && first.len() > MAX_UNREAD, "{}", first.len());
    let left = || {
        let mailbox = &rig.h.r.messages.mailbox;
        let left = mailbox
            .messages()
            .iter()
            .filter(|m| m.state != Delivery::Read);
        left.count()
    };
    assert_eq!(left(), 80 - first.len(), "only what was sent is read");
    let (second, more) = rig.read_part(b);
    assert!(!more);
    assert_eq!([ids(&first), ids(&second)].concat(), unread);
    assert_eq!(rig.read_part(b), (Vec::new(), false));
}

/// Each wake is a turn of the agent that nobody asked for, so replies that are always lost must not go on causing them.
#[test]
fn replies_that_are_always_lost_wake_the_reader_once_more() {
    let mut rig = Rig::new();
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    rig.sent(a, "Price API", at(0));
    let mut wakes = rig.wakes().len();
    for _ in 0..50 {
        let caller = b.caller();
        let mut c = rig.request(b.process(), &ControlRequest::Read { caller });
        let call = rig.next_call();
        let connection = call.connection;
        rig.h.msg(RouterMsg::Control(call), at(0));
        recv(&mut c);
        rig.sink.undelivered(connection);
        rig.arrives(at(0));
        wakes += rig.wakes().len();
    }
    assert_eq!(wakes, 2);
    assert_eq!(rig.read(b).len(), 1, "it can still be read");
    rig.sent(a, "Price API", at(0));
    assert_eq!(rig.wakes(), [b.terminal], "a new message wakes it");
}

/// After a start or an upgrade the agent host needs a moment to find the agents. A caller hears that it may try again,
/// which one that is not the agent never does.
#[test]
fn a_caller_whose_agent_was_not_seen_yet_may_try_again() {
    let mut rig = Rig::new();
    let a = rig.open(CLAUDE, 1);
    let b = rig.open(CODEX, 2);
    // Codex says where it runs too, though it is never taken for that terminal's agent.
    let in_terminal = Caller {
        terminal: Some(b.terminal.get()),
        ..b.caller()
    };
    for (who, caller) in [(a, a.caller()), (b, in_terminal.clone())] {
        let (code, text) = error(rig.ask(who, &ControlRequest::List { caller }, at(0)));
        assert_eq!(code, "not_seen");
        assert!(text.contains("in a few seconds"), "{text}");
    }
    let caller = b.caller();
    let refused = rig.ask(b, &ControlRequest::List { caller }, at(0));
    assert_eq!(code(refused), "unknown_session", "it named no terminal");
    let elsewhere = Caller {
        terminal: Some(99),
        ..a.caller()
    };
    let refused = rig.ask(a, &ControlRequest::List { caller: elsewhere }, at(0));
    assert_eq!(code(refused), "not_the_agent", "there is no such terminal");

    rig.detect(a, "Dashboards");
    rig.detect(b, "Price API");
    assert_eq!(rig.list(a).len(), 1);
    let other = Who { pid: 999, ..a };
    let caller = a.caller();
    let refused = rig.ask(other, &ControlRequest::List { caller }, at(0));
    assert_eq!(code(refused), "not_the_agent");
    let next = Caller {
        thread: Some("s-next".to_owned()),
        ..in_terminal
    };
    let refused = rig.ask(b, &ControlRequest::List { caller: next }, at(0));
    assert_eq!(code(refused), "unknown_session");
}

/// An agent can be known from its hook before its process is. Once that has ended, the caller is a new one that the host
/// has not found yet.
#[test]
fn a_caller_whose_agent_has_no_known_process_yet_may_try_again() {
    let mut rig = Rig::new();
    let a = rig.open(CLAUDE, 1);
    rig.detect_by_hook(a, "Dashboards");
    let list = ControlRequest::List { caller: a.caller() };
    assert_eq!(code(rig.ask(a, &list, at(0))), "not_seen");
    rig.process(a, Some(a.process()));
    assert_eq!(rig.list(a), []);
    let beside = Who { pid: 555, ..a };
    assert_eq!(code(rig.ask(beside, &list, at(0))), "not_the_agent");
    rig.process(a, None);
    assert_eq!(code(rig.ask(beside, &list, at(0))), "not_seen");
    rig.process(a, Some(beside.process()));
    assert_eq!(rig.list(beside), []);
}

/// A process that takes the place of another has a session of its own, though it is not known yet.
#[test]
fn a_new_process_does_not_keep_the_old_session() {
    let mut rig = Rig::new();
    let a = rig.agent(CODEX, 1, "Dashboards");
    let next = Who { pid: 555, ..a };
    rig.process(a, Some(next.process()));
    let caller = a.caller();
    let refused = rig.ask(next, &ControlRequest::List { caller }, at(0));
    assert_eq!(code(refused), "unknown_session");
}

/// An agent whose kind is off is not followed. The one it took the place of has gone all the same.
#[test]
fn an_agent_replaced_by_one_that_is_off_is_not_listed() {
    let mut rig = Rig::new();
    let a = rig.agent(CODEX, 1, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    rig.event(messaging(CLAUDE, false));
    let next = Who {
        adapter: CLAUDE,
        pid: 555,
        ..a
    };
    rig.detect(next, "Dashboards");
    assert_eq!(rig.list(b), []);
}

/// Two terminals on one session are not told apart, so neither may read for the other.
#[test]
fn a_session_in_two_terminals_is_refused() {
    let mut rig = Rig::new();
    let a = rig.agent(CODEX, 1, "Dashboards");
    let twin = rig.agent(CODEX, 2, "Dashboards again");
    rig.event(AgentEvent::Session {
        terminal: twin.terminal,
        session: a.session(),
    });
    let caller = a.caller();
    let refused = rig.ask(a, &ControlRequest::List { caller }, at(0));
    assert_eq!(code(refused), "repeated_session");
}

/// A tab the user named answers to that name and to the agent's own title.
#[test]
fn a_renamed_tab_has_two_names() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    let tab = {
        let ws = rig.h.r.model.workspace_of(b.terminal).expect("workspace");
        rig.h.r.model.workspace(ws).expect("workspace").tabs[0].id
    };
    let rename = witty_protocol::ClientMsg::RenameTab {
        tab: tab.into(),
        title: Some(witty_protocol::WireName::cut("Maps")),
    };
    rig.h.from(2, rename, at(0));
    rig.sent(a, "Maps", at(0));
    rig.sent(a, "Price API", at(0));
    assert_eq!(rig.read(b).len(), 2);
}

/// A bad reply id, a missing receiver and an empty text are told apart, and none quotes the text.
#[test]
fn a_refused_message_says_why() {
    let mut rig = Rig::new();
    let (a, _b) = rig.pair();
    let secret = "the launch code";
    let send = |to: &str, text: &str| ControlRequest::Send {
        caller: a.caller(),
        to: to.to_owned(),
        text: text.to_owned(),
    };
    let reply = |id: &str| ControlRequest::Reply {
        caller: a.caller(),
        message_id: id.to_owned(),
        text: secret.to_owned(),
    };
    for (request, expected) in [
        (send("Nobody", secret), "unknown_agent"),
        (send("Dashboards", secret), "to_self"),
        (send("Price API", " "), "empty"),
        (reply("nonsense"), "unknown_message"),
        (reply("m99"), "unknown_message"),
    ] {
        let (code, text) = error(rig.ask(a, &request, at(0)));
        assert_eq!(code, expected);
        assert!(!text.is_empty() && !text.contains(secret), "{text}");
    }
}

/// Turned off while agents run: their calls are refused and they leave the list; turned on again, they are back with
/// what waited for them.
#[test]
fn turning_messages_off_and_on_keeps_what_waits() {
    let mut rig = Rig::new();
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    let mut waiter = rig.wait(a, false, at(0));
    rig.sent(b, "Dashboards", at(0));
    recv(&mut waiter);
    let mut waiter = rig.wait(a, false, at(0));
    rig.event(messaging(CLAUDE, false));
    assert_eq!(code(recv(&mut waiter)), "kind_off");
    assert_eq!(rig.list(b), []);
    let caller = a.caller();
    let refused = rig.ask(a, &ControlRequest::Read { caller }, at(0));
    assert_eq!(code(refused), "kind_off");
    rig.event(messaging(CLAUDE, true));
    assert_eq!(rig.list(b).len(), 1);
    assert_eq!(rig.read(a).len(), 1);
}

/// Stopped with Ctrl+Z the agent has not left: what is sent to it waits, and it reads it after `fg`.
#[test]
fn a_suspended_agent_keeps_its_messages() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    let terminal = b.terminal;
    rig.event(AgentEvent::Ended { terminal });
    let running = true;
    rig.event(AgentEvent::Background { terminal, running });
    assert_eq!(rig.list(a).len(), 1, "it still runs");
    rig.sent(a, "Price API", at(0));
    rig.detect(b, "Price API");
    assert_eq!(rig.read(b).len(), 1);
    // Killed while stopped, it has left.
    rig.event(AgentEvent::Ended { terminal });
    rig.process(b, None);
    assert_eq!(rig.list(a), []);
}
