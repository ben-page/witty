//! An agent behind the terminal's shell: started with `&`, or stopped with Ctrl+Z.

use std::time::Duration;

use jetty_agents::{AgentCmd, AgentHostConfig};
use jetty_core::AgentEvent;

use crate::support::*;

/// The terminal's shell, and the first of the pids its children get.
const SHELL: u32 = 500;
const CHILD: u32 = 501;

/// Looks at an unrecognised child, at most.
const LOOKS: usize = 3;

/// [`SHORT`], but no tick comes while a test runs.
const NO_TICKS: AgentHostConfig = AgentHostConfig::new(
    Duration::from_millis(10),
    Duration::from_secs(3600),
    Duration::from_millis(300),
);

fn background(running: bool) -> AgentEvent {
    AgentEvent::Background {
        terminal: t(1),
        running,
    }
}

fn is_background(ev: &AgentEvent) -> bool {
    matches!(ev, AgentEvent::Background { .. })
}

/// Process `pid` is terminal 1's foreground.
fn in_front(h: &Host, pid: u32, shell: bool) {
    h.send(AgentCmd::Foreground {
        terminal: t(1),
        pid: Some(pid),
        shell,
    });
}

/// The processes of a bash with no children, and a host with terminal 1, its shell in front.
fn at_the_prompt(fx: &Fixture) -> (FakeProcs, Host) {
    let p = procs("cargo");
    p.put(process(SHELL, "bash"));
    let h = fx.start(&MemStore::default(), None, p.clone());
    h.send(AgentCmd::TerminalStarted {
        terminal: t(1),
        cwd: None,
        profile_adapter: None,
    });
    in_front(&h, SHELL, true);
    (p, h)
}

/// The events of `ticks` whole ticks from now that say whether an agent runs behind the shell.
fn background_events_over(h: &mut Host, p: &FakeProcs, ticks: usize) -> Vec<AgentEvent> {
    // One more: the tick that makes the last look counted may not be over.
    p.wait_for(Lookup::Children(SHELL), ticks + 1);
    let mut seen = h.barrier();
    seen.retain(is_background);
    seen
}

/// Ctrl+Z: the look is at the shell's return, not at the next tick.
#[test]
fn a_stopped_agent_is_in_the_background() {
    let fx = fixture();
    let p = procs("claude");
    p.put(process(SHELL, "bash"));
    p.spawn(SHELL, process(std::process::id(), "claude"));
    let mut h = fx.start_with(&MemStore::default(), None, p, NO_TICKS);
    h.claude_in(1);
    h.expect("Detected", is_detected);

    in_front(&h, SHELL, true);
    let mut seen = h.barrier();
    seen.retain(|e| is_background(e) || matches!(e, AgentEvent::Ended { .. }));
    assert_eq!(
        seen,
        [AgentEvent::Ended { terminal: t(1) }, background(true)]
    );
}

#[test]
fn a_background_agent_that_is_gone_is_not_running() {
    let fx = fixture();
    let (p, h) = at_the_prompt(&fx);
    p.spawn(SHELL, process(CHILD, "claude"));
    assert_eq!(h.expect("a change", is_background), background(true));
    p.end(SHELL, CHILD);
    assert_eq!(h.expect("a change", is_background), background(false));
}

/// Two agents: one ending leaves the other running, so nothing changes until both are gone.
#[test]
fn a_second_background_agent_keeps_it_running() {
    let fx = fixture();
    let (p, mut h) = at_the_prompt(&fx);
    p.spawn(SHELL, process(CHILD, "claude"));
    assert_eq!(h.expect("a change", is_background), background(true));
    p.spawn(SHELL, process(CHILD + 1, "claude"));
    p.end(SHELL, CHILD);
    p.wait_for(Lookup::Process(CHILD + 1), 2);
    let mut seen = h.barrier();
    seen.retain(is_background);
    assert_eq!(seen, []);
    p.end(SHELL, CHILD + 1);
    assert_eq!(h.expect("a change", is_background), background(false));
}

#[test]
fn an_agent_started_behind_the_prompt_is_found() {
    let fx = fixture();
    // `claude &`.
    let (p, h) = at_the_prompt(&fx);
    p.spawn(SHELL, process(CHILD, "claude"));
    assert_eq!(h.expect("claude", is_background), background(true));

    // `npx claude &`: npm leads the job's group, and claude is not the shell's child.
    let (p, h) = at_the_prompt(&fx);
    p.add_to(CHILD, process(CHILD + 1, "claude"));
    p.spawn(SHELL, process(CHILD, "npm"));
    assert_eq!(
        h.expect("claude under npm", is_background),
        background(true)
    );

    // Not yet recognisable at the first look.
    let (p, h) = at_the_prompt(&fx);
    p.exec_at(CHILD, 2, "claude");
    p.spawn(SHELL, process(CHILD, "bash"));
    assert_eq!(h.expect("a late claude", is_background), background(true));
    assert!(p.count(Lookup::Process(CHILD)) >= 2);
}

/// What a prompt leaves behind its shell costs three looks each, then one read of the shell's
/// children per tick.
#[test]
fn a_prompt_helper_is_not_an_agent() {
    let fx = fixture();
    let (p, mut h) = at_the_prompt(&fx);
    p.spawn(SHELL, process(CHILD, "gitstatusd"));
    p.spawn(SHELL, process(CHILD + 1, "sleep"));
    assert_eq!(background_events_over(&mut h, &p, 5), []);
    for pid in [CHILD, CHILD + 1] {
        assert_eq!(p.count(Lookup::Process(pid)), LOOKS, "process {pid}");
    }
}

#[test]
fn a_reused_pid_is_not_the_agent() {
    let fx = fixture();
    let (p, h) = at_the_prompt(&fx);
    p.spawn(SHELL, process(CHILD, "claude"));
    assert_eq!(h.expect("a change", is_background), background(true));
    let mut later = process(CHILD, "sleep");
    later.start_ticks = 2;
    p.spawn(SHELL, later);
    assert_eq!(h.expect("a change", is_background), background(false));
}

/// A program in front ends it, whatever runs behind; the shell's return looks again.
#[test]
fn a_program_in_front_clears_it() {
    let fx = fixture();
    let p = procs("vim");
    p.put(process(SHELL, "bash"));
    p.spawn(SHELL, process(CHILD, "claude"));
    let mut h = fx.start_with(&MemStore::default(), None, p, NO_TICKS);
    h.send(AgentCmd::TerminalStarted {
        terminal: t(1),
        cwd: None,
        profile_adapter: None,
    });
    for (pid, shell) in [(SHELL, true), (std::process::id(), false), (SHELL, true)] {
        in_front(&h, pid, shell);
        let mut seen = h.barrier();
        seen.retain(is_background);
        assert_eq!(seen, [background(shell)]);
    }
}
