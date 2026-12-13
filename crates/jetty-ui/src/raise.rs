//! The pure decisions of raising windows ([`app::raise`](crate::app)): what a
//! server message summons this window to do ([`summons`]), how a `Raise` is
//! carried out ([`raise_plan`]), and a `Reveal` or `RaiseWorkspace` waiting for
//! its activation token ([`Bring`], [`RevealWait`]). No egui, no window, no I/O:
//! the window's side (the activator, the key tap) stays in `app/raise.rs`.
// A match on a wire enum names every variant, so a new variant is a compile error here (#198).
#![deny(clippy::wildcard_enum_match_arm)]

use std::time::Instant;

use jetty_protocol::{
    ClientMsg, OverviewRequest, ServerMsg, TerminalId, WireToken, WorkspaceId,
    valid_activation_token,
};

use crate::WindowTarget;
use crate::token_wait::{Answer, TokenWait, TokenWaiter};

/// What the server summons this window to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Summons {
    /// Come to the front (`Raise`), with this activation token.
    Raise(Option<String>),
    /// Open the Overview here (`OverviewRequest`: the tray's Open Overview
    /// or Close All… reached this window).
    OpenOverlay(OverviewRequest),
    /// Open a window showing only the Overview (`OpenOverview`: there is no
    /// window to show it in).
    Launch(WindowTarget),
}

/// What `msg` summons this window to do, if it is a raise or an Overview
/// request.
// Picks out its own messages: the window passes it only `Raise`, `OverviewRequest` and `OpenOverview`, from the
// exhaustive dispatch in `app/session.rs` (`ClientApp::handle`).
#[allow(clippy::wildcard_enum_match_arm)]
pub(crate) fn summons(msg: ServerMsg) -> Option<Summons> {
    match msg {
        ServerMsg::Raise { activation_token } => {
            Some(Summons::Raise(activation_token.map(String::from)))
        }
        ServerMsg::OverviewRequest(request) => Some(Summons::OpenOverlay(request)),
        ServerMsg::OpenOverview { request } => {
            Some(Summons::Launch(WindowTarget::Overview { request }))
        }
        _ => None,
    }
}

/// How this window is raised for a `Raise`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RaisePlan {
    /// Activate this window with the token, then wait for focus (asking for attention if it does not come).
    Activate(String),
    /// Ask for the user's attention; the desktop decides (no token, or no
    /// activation to use one).
    Attention,
}

/// How to carry out `Raise { activation_token: token }`: activation with a
/// valid token when this window can activate, else a request for
/// attention.
pub(crate) fn raise_plan(token: Option<String>, can_activate: bool) -> RaisePlan {
    match token {
        // The protocol's rule refuses an empty token too: an empty token is no token.
        Some(t) if can_activate && valid_activation_token(&t) => RaisePlan::Activate(t),
        _ => RaisePlan::Attention,
    }
}

/// What the Overview brings to the front in another window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Bring {
    /// A terminal (`Reveal`): its tab is selected and it is focused.
    Terminal(TerminalId),
    /// A workspace's window as it is (`RaiseWorkspace`).
    Workspace(WorkspaceId),
}

impl Bring {
    /// The message that brings it, with `activation_token`.
    pub(crate) fn msg(self, activation_token: Option<WireToken>) -> ClientMsg {
        match self {
            Self::Terminal(term) => ClientMsg::Reveal {
                term,
                activation_token,
            },
            Self::Workspace(workspace) => ClientMsg::RaiseWorkspace {
                workspace,
                activation_token,
            },
        }
    }
}

/// A `Reveal` or `RaiseWorkspace` waiting for its activation token ([`TokenWait`]): asked for at
/// the click or key, sent with the token when it arrives or without one after
/// [`TOKEN_WAIT`](crate::token_wait::TOKEN_WAIT). One at a time: a new one replaces it. A window
/// with no workspace closes only after its message is sent (`CloseWindow` follows the reveal).
#[derive(Default)]
pub(crate) struct RevealWait {
    /// What to bring, waiting for its token.
    pending: Option<TokenWait<Bring>>,
    /// The window closes once nothing is pending.
    close: bool,
}

impl RevealWait {
    /// Brings `target`. With `can_wait` (a session can ask for a token)
    /// it waits for one; without, its message goes now with none. Returns
    /// what to send now: also a pending one this replaces, without its
    /// token (the session keeps one request in flight).
    pub(crate) fn start(&mut self, target: Bring, can_wait: bool) -> Vec<ClientMsg> {
        let mut now: Vec<ClientMsg> = self
            .pending
            .take()
            .map(|w| w.into_item().msg(None))
            .into_iter()
            .collect();
        if can_wait {
            self.pending = Some(TokenWait::new(target));
        } else {
            now.push(target.msg(None));
        }
        now
    }

    /// Whether a `Reveal` or `RaiseWorkspace` is pending and has not asked
    /// for its token yet.
    pub(crate) fn to_ask(&self) -> bool {
        self.pending.as_ref().is_some_and(TokenWait::to_ask)
    }

    /// Whether a `Reveal` or `RaiseWorkspace` waits for its token.
    pub(crate) fn waiting(&self) -> bool {
        self.pending.is_some()
    }

    /// The window (with no workspace) is to close: `true` when it may close
    /// now; else it closes once the pending `Reveal` or `RaiseWorkspace` is
    /// sent ([`take_close`](Self::take_close)).
    pub(crate) fn close_window(&mut self) -> bool {
        if self.pending.is_some() {
            self.close = true;
            false
        } else {
            true
        }
    }

    /// Whether the window closes now: it was to close and its `Reveal` or
    /// `RaiseWorkspace` has gone.
    pub(crate) fn take_close(&mut self) -> bool {
        self.pending.is_none() && std::mem::take(&mut self.close)
    }
}

impl TokenWaiter for RevealWait {
    type Out = ClientMsg;

    /// The message to send: with the token once it arrives (an answer breaking the rule counts as
    /// none, sent at once), without one once [`TOKEN_WAIT`](crate::token_wait::TOKEN_WAIT) has
    /// passed since asking. A token with nothing pending is dropped.
    fn poll(&mut self, answer: Answer, now: Instant) -> Option<ClientMsg> {
        if !self.pending.as_ref()?.due(&answer, now) {
            return None;
        }
        let (target, token) = self.pending.take()?.go(answer);
        // The platform's token rule and the protocol's are one rule (their caps are tied by a test below).
        Some(target.msg(token.and_then(|t| WireToken::try_new(t.as_str()).ok())))
    }

    /// Whether to ask for a token now: a `Reveal` or `RaiseWorkspace` is
    /// pending and has not asked yet (marked asked at `now`).
    fn token_request(&mut self, now: Instant) -> bool {
        self.pending.as_mut().is_some_and(|w| w.ask(now))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::token_wait::TOKEN_WAIT;

    /// Nothing to send now.
    const NONE: Vec<ClientMsg> = Vec::new();

    fn t(n: u64) -> Bring {
        Bring::Terminal(TerminalId::from(n))
    }

    /// An answer of `text` to a token request, as eframe's arrives.
    fn answer(text: &str) -> Answer {
        Answer::from_text(Some(text))
    }

    fn reveal(target: Bring, activation_token: Option<&str>) -> ClientMsg {
        target.msg(activation_token.map(|t| WireToken::try_new(t).expect("a valid token")))
    }

    #[test]
    fn raise_without_token_asks_for_attention() {
        assert_eq!(raise_plan(None, true), RaisePlan::Attention);
        assert_eq!(raise_plan(None, false), RaisePlan::Attention);
        // A token but no session (X11): attention.
        assert_eq!(raise_plan(Some("tok".into()), false), RaisePlan::Attention);
        // A token breaking the protocol's rule, or empty: as none.
        for bad in ["", "a b", "é", &"a".repeat(257)] {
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
        assert_eq!(w.start(t(3), true), NONE);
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
        assert_eq!(w.start(t(4), true), NONE);
        assert!(w.token_request(t0));
        assert_eq!(
            w.poll(Answer::NotYet, t0 + TOKEN_WAIT.saturating_sub(ms(1))),
            None
        );
        assert_eq!(
            w.poll(Answer::NotYet, t0 + TOKEN_WAIT),
            Some(reveal(t(4), None))
        );

        // A token breaking the rule is no token, sent at once.
        assert_eq!(w.start(t(5), true), NONE);
        assert!(w.token_request(t0));
        assert_eq!(
            w.poll(answer("bad token"), t0 + ms(5)),
            Some(reveal(t(5), None))
        );

        // A second reveal replaces the first, which goes without its token.
        assert_eq!(w.start(t(6), true), NONE);
        assert!(w.token_request(t0));
        assert_eq!(w.start(t(7), true), vec![reveal(t(6), None)]);
        assert!(w.token_request(t0), "the new reveal asks again");
        assert_eq!(
            w.poll(answer("tok-7"), t0 + ms(5)),
            Some(reveal(t(7), Some("tok-7")))
        );

        // No session (X11): at once, without a token.
        assert_eq!(w.start(t(8), false), vec![reveal(t(8), None)]);
        assert!(!w.waiting());
        assert!(!w.token_request(t0));
    }

    #[test]
    fn a_workspace_is_raised_with_its_token() {
        let t0 = Instant::now();
        let mut w = RevealWait::default();
        let ws = Bring::Workspace(WorkspaceId::from(4));
        assert_eq!(w.start(ws, true), NONE);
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
        // No session: at once, without a token.
        assert_eq!(
            w.start(ws, false),
            vec![ClientMsg::RaiseWorkspace {
                workspace: WorkspaceId::from(4),
                activation_token: None,
            }]
        );
    }

    #[test]
    fn open_elsewhere_closes_an_empty_window() {
        let t0 = Instant::now();
        let mut w = RevealWait::default();
        // The Overview's Open on a terminal shown in another window, from a
        // window with no workspace: RevealWithToken, then CloseWindow.
        assert_eq!(w.start(t(3), true), NONE);
        assert!(!w.close_window(), "waits for the Reveal");
        assert!(!w.take_close());
        assert!(w.token_request(t0));
        assert!(!w.take_close(), "the token has not arrived");
        assert_eq!(w.poll(answer("tok"), t0), Some(reveal(t(3), Some("tok"))));
        assert!(w.take_close(), "closes once the Reveal is sent");
        assert!(!w.take_close(), "once");

        // Timed out: still closes after the Reveal.
        assert_eq!(w.start(t(4), true), NONE);
        assert!(!w.close_window());
        assert!(w.token_request(t0));
        assert_eq!(
            w.poll(Answer::NotYet, t0 + TOKEN_WAIT),
            Some(reveal(t(4), None))
        );
        assert!(w.take_close());

        // No session: the Reveal has gone, so it closes at once.
        assert_eq!(w.start(t(5), false), vec![reveal(t(5), None)]);
        assert!(w.close_window());
        assert!(!w.take_close());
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
}
