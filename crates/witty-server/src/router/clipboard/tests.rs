use crate::router::{
    RouterMsg,
    test_support::{RouterHarness as Harness, config},
};
use witty_core::{TerminalId, WindowId};
use witty_protocol::{AttachTo, ClientMsg, ServerMsg};
use witty_term::TermEvent;

fn setup() -> (Harness, TerminalId) {
    let mut h = Harness::new(config());
    h.attach(1, AttachTo::Default);
    let t = h.r.connections.terms_of(WindowId::from(1))[0];
    h.sent(1);
    (h, t)
}
fn focus(h: &mut Harness, focused: bool, at: u64) {
    h.from(1, ClientMsg::WindowFocused { focused }, Harness::at(at));
}

fn ask(h: &mut Harness, t: TerminalId, text: &str, at: u64) -> Option<(u64, u32)> {
    h.r.terminals
        .pending()
        .merge(t, vec![TermEvent::ClipboardWrite(text.to_owned())]);
    h.msg(RouterMsg::TermEvents(t), Harness::at(at));
    h.sent(1).into_iter().find_map(|m| match m {
        ServerMsg::ClipboardQuestion { request, bytes, .. } => Some((request, bytes)),
        _ => None,
    })
}
fn reply(h: &mut Harness, w: u64, request: u64, allow: bool, at: u64) -> Option<String> {
    h.from(
        w,
        ClientMsg::ClipboardAnswer { request, allow },
        Harness::at(at),
    );
    h.sent(1).into_iter().find_map(|m| match m {
        ServerMsg::ClipboardWrite { text, .. } => Some(text.into_string()),
        _ => None,
    })
}
#[test]
fn only_the_original_focused_window_can_release_one_exact_payload() {
    let (mut h, t) = setup();
    assert_eq!(ask(&mut h, t, "hidden", 0), None);
    focus(&mut h, true, 1);
    let (id, n) = ask(&mut h, t, "λ", 2).unwrap();
    assert_eq!(n, 2);
    assert_eq!(ask(&mut h, t, "no swap", 3), None);
    h.attach(
        2,
        AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
    );
    assert_eq!(reply(&mut h, 2, id, true, 4), None);
    assert_eq!(reply(&mut h, 1, id + 1, true, 5), None);
    assert_eq!(reply(&mut h, 1, id, true, 6), Some("λ".into()));
    assert_eq!(reply(&mut h, 1, id, true, 7), None);
    let (id, n) = ask(&mut h, t, "", 8).unwrap();
    assert_eq!(n, 0);
    assert_eq!(reply(&mut h, 1, id, false, 9), None);
    assert_eq!(reply(&mut h, 1, id, true, 10), None);
}
#[test]
fn a_focus_change_or_deadline_revokes_consent_even_after_refocus() {
    let (mut h, t) = setup();
    focus(&mut h, true, 0);
    let (id, _) = ask(&mut h, t, "abc", 0).unwrap();
    focus(&mut h, false, 1);
    focus(&mut h, true, 2);
    assert_eq!(reply(&mut h, 1, id, true, 3), None);
    let (id, _) = ask(&mut h, t, "abc", 4).unwrap();
    assert_eq!(reply(&mut h, 1, id, true, 15_004), None);
    let (id, _) = ask(&mut h, t, "abc", 15_005).unwrap();
    h.from(
        1,
        ClientMsg::SubscribeOverview { on: true },
        Harness::at(15_006),
    );
    assert_eq!(reply(&mut h, 1, id, true, 15_007), None);
    assert_eq!(ask(&mut h, t, "xyz", 15_008), None);
}

#[test]
fn reset_and_replacement_terminal_revoke_outstanding_requests() {
    let (mut h, t) = setup();
    focus(&mut h, true, 0);
    let (id, _) = ask(&mut h, t, "abc", 0).unwrap();
    let mut terminal = witty_term::TermState::new(10, 2, 0);
    let mut events = witty_term::EventBatch::new();
    terminal.feed(b"\x1bc", Harness::at(1).at, &mut events);
    h.r.terminals
        .pending()
        .merge(t, events.drain_events().collect());
    h.msg(RouterMsg::TermEvents(t), Harness::at(1));
    assert_eq!(reply(&mut h, 1, id, true, 2), None);
    let (id, _) = ask(&mut h, t, "abc", 3).unwrap();
    h.from(1, ClientMsg::NewTab { cwd_from: None }, Harness::at(4));
    assert_eq!(reply(&mut h, 1, id, true, 5), None);
    assert_eq!(ask(&mut h, t, "old", 6), None);
}

#[test]
fn an_unanswered_request_never_follows_a_reattachment() {
    let (mut h, t) = setup();
    focus(&mut h, true, 0);
    let ws = h.r.connections.workspace_of(WindowId::from(1)).unwrap();
    let (id, _) = ask(&mut h, t, "abc", 0).unwrap();
    h.from(1, ClientMsg::Detach, Harness::at(1));
    assert_eq!(h.r.clipboard.deadline(), None);
    h.attach(2, AttachTo::Workspace(ws.into()));
    h.from(
        2,
        ClientMsg::WindowFocused { focused: true },
        Harness::at(2),
    );
    h.from(
        2,
        ClientMsg::ClipboardAnswer {
            request: id,
            allow: true,
        },
        Harness::at(3),
    );
    assert!(!h.sent(2).iter().any(|m| matches!(
        m,
        ServerMsg::ClipboardWrite { .. } | ServerMsg::ClipboardQuestion { .. }
    )));
}
