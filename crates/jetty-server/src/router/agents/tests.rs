//! #103: a consent question a window left open is asked again when that window goes without answering (a lost
//! connection, a `Detach`, a close, a drop mid-loop), of the next window that shows its terminal, once.

use jetty_core::{AdapterId, AgentEvent, GlobalIntegration, TerminalId, WindowId, WorkspaceId};
use jetty_protocol::{
    AttachTo, ClientMsg, ConsentChoice, ConsentView, ServerMsg, WireText, WorkspaceTarget,
};

use crate::router::test_support::{RouterHarness, config};
use crate::router::{Moment, RouterMsg};

const PATH: &str = "/home/me/.claude/settings.json";
const NEWER: &str = "/home/me/.claude/newer.json";

fn w(n: u64) -> WindowId {
    WindowId::from(n)
}

fn at(ms: u64) -> Moment {
    RouterHarness::at(ms)
}

/// The agent host asks to add Claude Code's integration at `path` for terminal `t`.
fn needed(t: TerminalId, path: &str) -> RouterMsg {
    RouterMsg::Agent(AgentEvent::ConsentNeeded {
        terminal: t,
        adapter: AdapterId::new("claude-code").expect("adapter id"),
        agent_name: "Claude Code".into(),
        integration: GlobalIntegration {
            path: path.into(),
            addition: "{\"hooks\":{}}".into(),
            summary: "summary".into(),
        },
    })
}

/// The consent requests in `sent`, in order.
fn consents(sent: &[ServerMsg]) -> Vec<ConsentView> {
    sent.iter()
        .filter_map(|m| match m {
            ServerMsg::ConsentRequest(v) => Some(v.clone()),
            _ => None,
        })
        .collect()
}

/// Window `n` answers for `adapter`.
fn answer(h: &mut RouterHarness, n: u64, adapter: &str, choice: ConsentChoice) {
    h.from(
        n,
        ClientMsg::Consent {
            adapter: WireText::cut(adapter),
            choice,
        },
        at(0),
    );
}

/// A harness whose status and busy polls stay out of these turns.
fn harness() -> RouterHarness {
    let mut h = RouterHarness::new(config());
    h.next_poll = at(3_600_000).at;
    h
}

/// Window 1 shows a new workspace `ws` with terminal `t`, and was asked about `PATH` for `t`; what it was sent so
/// far is taken.
struct Asked {
    h: RouterHarness,
    ws: WorkspaceId,
    t: TerminalId,
    view: ConsentView,
}

fn asked() -> Asked {
    let mut h = harness();
    h.attach(
        1,
        AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
    );
    let ws = h.r.connections.workspace_of(w(1)).expect("window 1's");
    let t = h.r.connections.terms_of(w(1))[0];
    h.msg(needed(t, PATH), at(0));
    let sent = consents(&h.sent(1));
    assert_eq!(sent.len(), 1, "window 1 is asked: {sent:?}");
    let view = sent[0].clone();
    Asked { h, ws, t, view }
}

/// Window `n` attaches workspace `ws`; the consent requests it was sent.
fn attach_and_take(h: &mut RouterHarness, n: u64, ws: WorkspaceId) -> Vec<ConsentView> {
    h.attach(n, AttachTo::Workspace(ws.into()));
    assert_eq!(h.r.connections.workspace_of(w(n)), Some(ws), "attached");
    consents(&h.sent(n))
}

#[test]
fn a_question_left_open_by_a_lost_window_is_asked_again() {
    let Asked {
        mut h, ws, view, ..
    } = asked();
    h.msg(RouterMsg::ClientGone(w(1)), at(0));
    assert_eq!(attach_and_take(&mut h, 2, ws), [view]);
}

#[test]
fn an_answered_question_is_not_asked_again() {
    let Asked { mut h, ws, .. } = asked();
    answer(&mut h, 1, "claude-code", ConsentChoice::NotNow);
    h.msg(RouterMsg::ClientGone(w(1)), at(0));
    assert_eq!(attach_and_take(&mut h, 2, ws), []);
}

#[test]
fn an_answer_naming_an_invalid_adapter_leaves_the_question_open() {
    let Asked {
        mut h, ws, view, ..
    } = asked();
    answer(&mut h, 1, "Not Valid", ConsentChoice::Add);
    h.msg(RouterMsg::ClientGone(w(1)), at(0));
    assert_eq!(attach_and_take(&mut h, 2, ws), [view]);
}

#[test]
fn a_question_left_open_by_a_detach_is_asked_again() {
    let Asked {
        mut h, ws, view, ..
    } = asked();
    h.from(1, ClientMsg::Detach, at(0));
    assert_eq!(attach_and_take(&mut h, 2, ws), [view]);
}

/// The terminal's tab moved to window 2's workspace while window 1 had the question open: window 2 is not asked
/// while window 1 may still answer, and is asked in the turn window 1 goes.
#[test]
fn a_moved_terminals_question_goes_to_its_new_window_when_the_old_one_goes() {
    let Asked { mut h, ws, t, view } = asked();
    // A second tab keeps window 1's workspace once `t`'s tab leaves.
    h.from(1, ClientMsg::NewTab { cwd_from: None }, at(0));
    h.attach(
        2,
        AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
    );
    let other = h.r.connections.workspace_of(w(2)).expect("window 2's");
    let tab = h.r.model.workspace(ws).expect("ws").tabs[0].id;
    h.from(
        1,
        ClientMsg::MoveTabToWorkspace {
            tab: tab.into(),
            to: WorkspaceTarget::Existing(other.into()),
        },
        at(0),
    );
    assert_eq!(h.r.connections.holder_of(t), Some(w(2)), "the tab moved");
    let sent = consents(&h.sent(2));
    assert_eq!(sent, [], "window 1 still has it open");

    h.msg(RouterMsg::ClientGone(w(1)), at(0));
    assert_eq!(consents(&h.sent(2)), [view], "asked in that same turn");
}

#[test]
fn an_exited_terminals_open_question_is_not_held() {
    let Asked { mut h, ws, t, .. } = asked();
    // A second tab keeps the workspace once `t` exits.
    h.from(1, ClientMsg::NewTab { cwd_from: None }, at(0));
    h.terminal(t).exit(Some(0));
    h.tick(at(1));
    assert!(h.r.model.terminal(t).is_none(), "t exited");
    h.msg(RouterMsg::ClientGone(w(1)), at(1));
    let held = h.r.agents.take_held(t);
    assert!(held.is_empty(), "{held:?}");
    assert_eq!(attach_and_take(&mut h, 2, ws), []);
}

#[test]
fn a_newer_question_for_the_same_adapter_replaces_the_open_one() {
    let Asked { mut h, ws, t, .. } = asked();
    h.msg(needed(t, NEWER), at(0));
    let sent = consents(&h.sent(1));
    assert_eq!(sent.len(), 1, "{sent:?}");
    let newer = sent[0].clone();
    assert_eq!(newer.path.as_str(), NEWER);
    h.msg(RouterMsg::ClientGone(w(1)), at(0));
    assert_eq!(attach_and_take(&mut h, 2, ws), [newer]);
}

/// A window closed by the server (its workspace ended, Quit all) with the question open: it is held again.
#[test]
fn a_question_left_open_by_a_closed_window_is_held_again() {
    let Asked { mut h, t, view, .. } = asked();
    h.r.close_window(w(1));
    assert!(h.r.connections.get(w(1)).is_none(), "window 1 closed");
    let claude = AdapterId::new("claude-code").expect("adapter id");
    assert_eq!(h.r.agents.take_held(t), [(claude, view)]);
}

/// The issue's comment: a held question taken for a window that is marked overflowed in the same turn (its queue
/// refuses the request) goes back to held when that window is let go, and the next window is asked.
#[test]
fn a_window_dropped_mid_loop_loses_no_held_question() {
    let mut h = harness();
    // Window 2 makes workspace `ws` and leaves it detached: the question for `t` is held.
    h.attach(
        2,
        AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
    );
    let ws = h.r.connections.workspace_of(w(2)).expect("window 2's");
    let t = h.r.connections.terms_of(w(2))[0];
    h.from(2, ClientMsg::Detach, at(0));
    h.attach(
        1,
        AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
    );
    h.msg(needed(t, PATH), at(0));
    assert_eq!(consents(&h.sent(1)), [], "no window holds t: held");

    h.r.connections.mark_overflowed(w(1));
    h.r.terminals_entered(w(1), &[t]);
    h.r.drop_overflowed();
    assert!(h.r.connections.any(w(1)).is_none(), "window 1 was let go");

    let sent = attach_and_take(&mut h, 3, ws);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].path.as_str(), PATH);
}

/// A held question taken for a window the router no longer has is held again, never noted as asked of nobody.
#[test]
fn a_question_taken_for_a_window_already_gone_is_held_again() {
    let mut h = harness();
    h.attach(
        1,
        AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
    );
    let ws = h.r.connections.workspace_of(w(1)).expect("window 1's");
    let t = h.r.connections.terms_of(w(1))[0];
    h.from(1, ClientMsg::Detach, at(0));
    h.msg(needed(t, PATH), at(0));

    h.r.terminals_entered(w(1), &[t]);

    let sent = attach_and_take(&mut h, 2, ws);
    assert_eq!(sent.len(), 1, "{sent:?}");
}
