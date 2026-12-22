use crate::ClipboardWrites;
use crate::router::{
    RouterMsg,
    test_support::{RouterHarness as Harness, config},
};
use witty_core::{TerminalId, WindowId};
use witty_protocol::{AttachTo, ClientMsg, ServerMsg};
use witty_term::TermEvent;

/// A server that asks before each write.
fn setup() -> (Harness, TerminalId) {
    setup_with(ClipboardWrites::Ask)
}
fn setup_with(writes: ClipboardWrites) -> (Harness, TerminalId) {
    let mut cfg = config();
    cfg.settings.clipboard_writes = writes;
    let mut h = Harness::new(cfg);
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

/// What the window is sent when `t`'s program writes `text`.
fn write(h: &mut Harness, t: TerminalId, text: &str, at: u64) -> Vec<ServerMsg> {
    h.r.terminals
        .pending()
        .merge(t, vec![TermEvent::ClipboardWrite(text.to_owned())]);
    h.msg(RouterMsg::TermEvents(t), Harness::at(at));
    h.sent(1)
        .into_iter()
        .filter(|m| {
            matches!(
                m,
                ServerMsg::ClipboardQuestion { .. } | ServerMsg::ClipboardWrite { .. }
            )
        })
        .collect()
}
fn unasked(t: TerminalId, text: &str) -> ServerMsg {
    ServerMsg::ClipboardWrite {
        term: t.into(),
        request: None,
        text: witty_protocol::WireText::cut(text),
    }
}

#[test]
fn an_allowed_write_reaches_the_focused_window_without_a_question() {
    let (mut h, t) = setup_with(ClipboardWrites::default());
    assert_eq!(write(&mut h, t, "unfocused", 0), []);
    focus(&mut h, true, 1);
    // An empty write clears.
    for (at, text) in [(100, "one"), (200, "two"), (300, "")] {
        assert_eq!(write(&mut h, t, text, at), [unasked(t, text)]);
    }
    focus(&mut h, false, 400);
    assert_eq!(write(&mut h, t, "unfocused", 401), []);
}

#[test]
fn a_denied_write_is_dropped_and_a_reload_changes_the_choice() {
    let (mut h, t) = setup_with(ClipboardWrites::Deny);
    focus(&mut h, true, 1);
    assert_eq!(write(&mut h, t, "no", 2), []);
    let mut settings = config().settings;
    settings.clipboard_writes = ClipboardWrites::Allow;
    h.reload(settings.clone(), Harness::at(3));
    assert_eq!(write(&mut h, t, "yes", 4), [unasked(t, "yes")]);
    settings.clipboard_writes = ClipboardWrites::Ask;
    h.reload(settings, Harness::at(5));
    assert!(ask(&mut h, t, "maybe", 6).is_some());
}

/// The clipboard messages of a turn that only the clock woke.
fn tick(h: &mut Harness, at: u64) -> Vec<ServerMsg> {
    h.tick(Harness::at(at));
    h.sent(1)
        .into_iter()
        .filter(|m| matches!(m, ServerMsg::ClipboardWrite { .. }))
        .collect()
}

#[test]
fn a_flood_of_allowed_writes_sends_the_first_and_then_the_newest() {
    let (mut h, t) = setup_with(ClipboardWrites::Allow);
    focus(&mut h, true, 0);
    assert_eq!(write(&mut h, t, "first", 0), [unasked(t, "first")]);
    for at in 1..100 {
        assert_eq!(write(&mut h, t, &format!("{at}"), at), []);
    }
    // The router wakes for the held write by itself.
    let far = Harness::at(60_000).at;
    assert_eq!(h.r.next_wake(far), Harness::at(100).at);
    assert_eq!(tick(&mut h, 99), []);
    assert_eq!(tick(&mut h, 100), [unasked(t, "99")]);
    assert_eq!(tick(&mut h, 200), []);
    // Idle again, so the next write goes at once.
    assert_eq!(write(&mut h, t, "later", 201), [unasked(t, "later")]);
}

#[test]
fn a_held_write_is_dropped_on_focus_loss_and_when_no_longer_allowed() {
    let (mut h, t) = setup_with(ClipboardWrites::Allow);
    focus(&mut h, true, 0);
    write(&mut h, t, "sent", 0);
    assert_eq!(write(&mut h, t, "held", 1), []);
    focus(&mut h, false, 2);
    focus(&mut h, true, 3);
    assert_eq!(tick(&mut h, 100), []);

    write(&mut h, t, "sent", 200);
    assert_eq!(write(&mut h, t, "held", 201), []);
    let mut settings = config().settings;
    settings.clipboard_writes = ClipboardWrites::Deny;
    h.reload(settings, Harness::at(202));
    assert_eq!(tick(&mut h, 300), []);
}
