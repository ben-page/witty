//! Who calls, and what a call is told.

use super::rig::*;
use crate::router::RouterMsg;
use crate::router::test_support::LIVENESS;
use crossbeam_channel::RecvTimeoutError;
use witty_agents::ControlRequest;
use witty_core::AgentEvent;

#[test]
fn a_claude_process_that_is_not_the_agent_is_refused() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    rig.sent(a, "Level map", at(0));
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
    rig.sent(a, "Level map", at(0));
    rig.process(b, None);
    let next = Who { pid: 555, ..b };
    rig.detect(next, "Level map");
    assert_eq!(rig.read(next), []);
}

/// A peer that hung up before its request was handled saw nothing.
#[test]
fn a_reader_that_has_left_marks_nothing_read() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    rig.sent(a, "Level map", at(0));
    let caller = b.caller();
    let c = rig.request(b.process(), &ControlRequest::Read { caller });
    let call = rig.h.r.rx.recv_timeout(LIVENESS).expect("the call");
    drop(c);
    let RouterMsg::Control(call) = call else {
        panic!("not a call")
    };
    let ended = call.gone.recv_timeout(LIVENESS);
    assert_eq!(ended, Err(RecvTimeoutError::Disconnected));
    rig.h.msg(RouterMsg::Control(call), at(0));
    assert_eq!(rig.read(b).len(), 1);
}

/// Two terminals on one session are not told apart, so neither may read for the other.
#[test]
fn a_session_in_two_terminals_is_refused() {
    let mut rig = Rig::new();
    let a = rig.agent(CODEX, 1, "Encounters");
    let twin = rig.agent(CODEX, 2, "Encounters again");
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
    rig.sent(a, "Level map", at(0));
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
        (send("Encounters", secret), "to_self"),
        (send("Level map", " "), "empty"),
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
    let a = rig.agent(CLAUDE, 1, "Encounters");
    let b = rig.agent(CODEX, 2, "Level map");
    let mut waiter = rig.wait(a, false, at(0));
    rig.sent(b, "Encounters", at(0));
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
    rig.sent(a, "Level map", at(0));
    rig.detect(b, "Level map");
    assert_eq!(rig.read(b).len(), 1);
    // Killed while stopped, it has left.
    rig.event(AgentEvent::Ended { terminal });
    rig.process(b, None);
    assert_eq!(rig.list(a), []);
}
