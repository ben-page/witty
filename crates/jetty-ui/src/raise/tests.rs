use std::time::Duration;

use super::*;
use crate::token_wait::TOKEN_WAIT;

/// Nothing to send now.
const NONE: Vec<ClientMsg> = Vec::new();

fn t(n: u64) -> Bring {
    Bring::Terminal(TerminalId::from(n))
}

/// An answer of `text` to a token request, as a token source's arrives.
fn answer(text: &str) -> Answer {
    Answer::Token(jetty_platform::ActivationToken::new(text).expect("a valid token"))
}

fn reveal(target: Bring, activation_token: Option<&str>) -> ClientMsg {
    target.msg(activation_token.map(|t| WireToken::try_new(t).expect("a valid token")))
}

#[test]
fn raise_without_token_asks_for_attention() {
    assert_eq!(raise_plan(None, true), RaisePlan::Attention);
    assert_eq!(raise_plan(None, false), RaisePlan::Attention);
    // A token but no session: attention.
    assert_eq!(raise_plan(Some("tok".into()), false), RaisePlan::Attention);
    // A token breaking the wire rule, or empty: as none.
    for bad in ["", "a b", "a\u{a0}b", &"a".repeat(257)] {
        assert_eq!(
            raise_plan(Some(bad.to_owned()), true),
            RaisePlan::Attention,
            "{bad:?}"
        );
    }
    assert_eq!(
        raise_plan(Some("tok-1".into()), true),
        RaisePlan::Activate("tok-1".into())
    );
}

#[test]
fn token_request_waits_then_sends() {
    let t0 = Instant::now();
    let ms = Duration::from_millis;
    let mut w = RevealWait::default();
    // With activation: nothing goes until the token arrives.
    assert_eq!(w.start(t(3)), NONE);
    assert!(w.waiting());
    assert_eq!(
        w.poll(Answer::NotYet, t0 + TOKEN_WAIT),
        None,
        "has not asked yet"
    );
    assert!(w.token_request(t0), "asks once");
    assert!(!w.token_request(t0 + ms(10)), "one request per reveal");
    assert_eq!(w.poll(Answer::NotYet, t0 + ms(100)), None, "still waiting");
    assert_eq!(
        w.poll(answer("tok"), t0 + ms(120)),
        Some(reveal(t(3), Some("tok")))
    );
    assert!(!w.waiting());
    assert_eq!(w.poll(answer("late"), t0 + ms(130)), None, "dropped");

    // No token in time: sent without one after TOKEN_WAIT.
    assert_eq!(w.start(t(4)), NONE);
    assert!(w.token_request(t0));
    assert_eq!(
        w.poll(Answer::NotYet, t0 + TOKEN_WAIT.saturating_sub(ms(1))),
        None
    );
    assert_eq!(
        w.poll(Answer::NotYet, t0 + TOKEN_WAIT),
        Some(reveal(t(4), None))
    );

    // A second reveal replaces the first, which goes without its token.
    assert_eq!(w.start(t(6)), NONE);
    assert!(w.token_request(t0));
    assert_eq!(w.start(t(7)), vec![reveal(t(6), None)]);
    assert!(w.token_request(t0), "the new reveal asks again");
    assert_eq!(
        w.poll(answer("tok-7"), t0 + ms(5)),
        Some(reveal(t(7), Some("tok-7")))
    );
}

#[test]
fn a_workspace_is_raised_with_its_token() {
    let t0 = Instant::now();
    let mut w = RevealWait::default();
    let ws = Bring::Workspace(WorkspaceId::from(4));
    assert_eq!(w.start(ws), NONE);
    assert!(w.token_request(t0));
    assert_eq!(
        w.poll(answer("tok"), t0),
        Some(ClientMsg::RaiseWorkspace {
            workspace: WorkspaceId::from(4),
            activation_token: Some(
                jetty_protocol::WireToken::try_new("tok").expect("a valid token")
            ),
        })
    );
}

#[test]
fn open_elsewhere_closes_an_empty_window() {
    let t0 = Instant::now();
    let mut w = RevealWait::default();
    // The Overview's Open on a terminal shown in another window, from a
    // window with no workspace: RevealWithToken, then CloseWindow.
    assert_eq!(w.start(t(3)), NONE);
    assert!(!w.close_window(), "waits for the Reveal");
    assert!(!w.take_close());
    assert!(w.token_request(t0));
    assert!(!w.take_close(), "the token has not arrived");
    assert_eq!(w.poll(answer("tok"), t0), Some(reveal(t(3), Some("tok"))));
    assert!(w.take_close(), "closes once the Reveal is sent");
    assert!(!w.take_close(), "once");

    // Timed out: still closes after the Reveal.
    assert_eq!(w.start(t(4)), NONE);
    assert!(!w.close_window());
    assert!(w.token_request(t0));
    assert_eq!(
        w.poll(Answer::NotYet, t0 + TOKEN_WAIT),
        Some(reveal(t(4), None))
    );
    assert!(w.take_close());
}

#[test]
fn a_focus_wait_says_how_long_it_has_waited() {
    let t0 = Instant::now();
    let mut w = FocusWait::default();
    assert_eq!(w.waited(t0), None, "no wait");
    w.start(t0, true);
    assert_eq!(w.waited(t0), None, "a focused window does not wait");
    w.start(t0, false);
    let ms = Duration::from_millis(37);
    assert_eq!(w.waited(t0 + ms), Some(ms));
    assert!(!w.attention_due(t0 + ms, true));
    assert_eq!(w.waited(t0 + ms), None, "focus ended the wait");
}

#[test]
fn overview_request_opens_the_overlay() {
    for request in [OverviewRequest::Show, OverviewRequest::ConfirmQuitAll] {
        assert_eq!(
            summons(ServerMsg::OverviewRequest(request)),
            Some(Summons::OpenOverlay(request))
        );
    }
    assert_eq!(
        summons(ServerMsg::Raise {
            activation_token: Some(
                jetty_protocol::WireToken::try_new("tok").expect("a valid token")
            )
        }),
        Some(Summons::Raise(Some("tok".into())))
    );
    assert_eq!(summons(ServerMsg::WindowClosed), None);
}
