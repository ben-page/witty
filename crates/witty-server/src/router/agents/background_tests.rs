//! An agent behind a terminal's shell counts as running: in the window's busy flag, in the Overview's, and when asked
//! for now.

use witty_core::{AgentEvent, TerminalId};
use witty_protocol::{AttachTo, ClientMsg};

use crate::router::RouterMsg;
use crate::router::status::running_tests::{busy, one_shell, overview_busy, poll};
use crate::router::test_support::RouterHarness;

/// The agent host says whether an agent runs behind `terminal`'s shell.
fn background(h: &mut RouterHarness, terminal: TerminalId, running: bool) {
    let now = h.r.now;
    let ev = AgentEvent::Background { terminal, running };
    h.msg(RouterMsg::Agent(ev), now);
}

/// [`one_shell`] after a poll, and window 2 subscribed to the Overview; what they were sent so far is taken.
fn watched_shell() -> (RouterHarness, TerminalId) {
    let (mut h, t) = one_shell();
    h.attach(2, AttachTo::Default);
    let now = h.r.now;
    h.from(2, ClientMsg::SubscribeOverview { on: true }, now);
    poll(&mut h);
    assert_eq!(busy(&h.sent(1), t), Some(false), "a shell at its prompt");
    assert_eq!(overview_busy(&h.sent(2), t), Some(false));
    (h, t)
}

#[test]
fn a_background_agent_is_running() {
    let (mut h, t) = watched_shell();

    background(&mut h, t, true);
    assert_eq!(busy(&h.sent(1), t), Some(true), "in the event's turn");
    assert_eq!(overview_busy(&h.sent(2), t), Some(true));
    assert!(h.r.running_now(t));

    // The poll finds the shell in front, as before.
    poll(&mut h);
    assert_eq!(busy(&h.sent(1), t), None, "unchanged");
    assert_ne!(overview_busy(&h.sent(2), t), Some(false));
    assert!(h.r.running_now(t));

    background(&mut h, t, false);
    assert_eq!(busy(&h.sent(1), t), Some(false));
    assert_eq!(overview_busy(&h.sent(2), t), Some(false));
    assert!(!h.r.running_now(t));
}

/// `fg`, then the agent's exit: the host looks again at the shell's return, and nothing is kept from before.
#[test]
fn a_program_in_front_clears_a_background_agent() {
    let (mut h, t) = watched_shell();
    background(&mut h, t, true);
    let shell = h.r.terminals.get(t).expect("its terminal").shell_pid();
    h.terminal(t).set_foreground(Some(shell + 1));
    poll(&mut h);
    assert!(h.r.running_now(t), "the program in front");
    h.terminal(t).set_foreground(Some(shell));
    poll(&mut h);
    assert_eq!(busy(&h.sent(1), t), Some(false));
    assert_eq!(overview_busy(&h.sent(2), t), Some(false));
    assert!(!h.r.running_now(t));
}

/// A closed terminal's agent is forgotten, and one the host reports as the terminal goes is not kept.
#[test]
fn a_closed_terminal_forgets_its_background_agent() {
    let (mut h, t) = watched_shell();
    background(&mut h, t, true);
    let now = h.r.now;
    h.from(1, ClientMsg::CloseTerminal { term: t.into() }, now);
    assert!(!h.r.agents.background(t));
    background(&mut h, t, true);
    assert!(!h.r.agents.background(t), "reported late");
}
