//! The pure decisions of raising windows ([`app::raise`](crate::app)): what a
//! server message summons this window to do ([`summons`]), how a `Raise` is
//! carried out ([`raise_plan`]), and a `Reveal` or `RaiseWorkspace` waiting for
//! its activation token ([`Bring`], [`RevealWait`]), this window's own raise after it claims a dropped tab waiting for
//! its token ([`SelfRaiseWait`]), and an activated window waiting for window focus ([`FocusWait`]). No egui, no
//! window, no I/O: the window's side (the activator, the key tap) stays in `app/raise.rs`.
// A match on a wire enum names every variant, so a new variant is a compile error here (#198).
#![deny(clippy::wildcard_enum_match_arm)]

use std::time::{Duration, Instant};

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
    /// Brings `target`: it waits for a token. Returns what to send now: a
    /// pending one this replaces, without its token (the token source keeps
    /// one request in flight).
    pub(crate) fn start(&mut self, target: Bring) -> Vec<ClientMsg> {
        let now: Vec<ClientMsg> = self
            .pending
            .take()
            .map(|w| w.into_item().msg(None))
            .into_iter()
            .collect();
        self.pending = Some(TokenWait::new(target));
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

/// This window's own raise (when it claims a tab another window dropped) waiting for its activation token
/// ([`TokenWait`]): asked for of this window's token source, so the token carries this window's latest input (the
/// pointer entering it after the release); it goes with the token when it arrives or without one after
/// [`TOKEN_WAIT`](crate::token_wait::TOKEN_WAIT). One at a time: a raise started while one waits joins it.
#[derive(Default)]
pub(crate) struct SelfRaiseWait {
    /// The raise, waiting for its token.
    pending: Option<TokenWait<()>>,
}

impl SelfRaiseWait {
    /// Raises this window once its token arrives (or its wait ends); one already waiting stays as it is.
    pub(crate) fn start(&mut self) {
        self.pending.get_or_insert_with(|| TokenWait::new(()));
    }

    /// Whether a raise is pending and has not asked for its token yet.
    pub(crate) fn to_ask(&self) -> bool {
        self.pending.as_ref().is_some_and(TokenWait::to_ask)
    }

    /// Whether a raise waits for its token.
    pub(crate) fn waiting(&self) -> bool {
        self.pending.is_some()
    }
}

impl TokenWaiter for SelfRaiseWait {
    /// The token the raise activates with; `None`: it goes without (the window asks for attention).
    type Out = Option<jetty_platform::ActivationToken>;

    /// The raise's token once it arrives, or none once [`TOKEN_WAIT`](crate::token_wait::TOKEN_WAIT) has passed
    /// since asking.
    fn poll(&mut self, answer: Answer, now: Instant) -> Option<Self::Out> {
        if !self.pending.as_ref()?.due(&answer, now) {
            return None;
        }
        let ((), token) = self.pending.take()?.go(answer);
        Some(token)
    }

    /// Whether to ask for a token now: a raise is pending and has not asked yet (marked asked at `now`).
    fn token_request(&mut self, now: Instant) -> bool {
        self.pending.as_mut().is_some_and(|w| w.ask(now))
    }
}

/// How long an activated window waits for the toolkit to report window focus before it asks for attention: the
/// window manager grants or refuses an activation without telling the sender, so this bound stands for a refusal, and
/// a grant slower than it also asks for attention (how often one is: NOT MEASURED).
pub(crate) const FOCUS_WAIT: Duration = Duration::from_millis(500);

/// An activated window's wait for window focus, with `now` passed in. Window focus ends the wait (a later loss
/// does not restart it); [`FOCUS_WAIT`] without it ends the wait with a request for attention, which the
/// window's glue maps to its command.
#[derive(Default)]
pub(crate) struct FocusWait {
    /// When the wait began; `None` when no activation waits for window focus.
    since: Option<Instant>,
}

impl FocusWait {
    /// Ends the wait.
    pub(crate) fn clear(&mut self) {
        self.since = None;
    }

    /// An activation at `now`, when the window is `focused` or not: waits for window focus unless the window
    /// already has it. Replaces a wait in progress.
    pub(crate) fn start(&mut self, now: Instant, focused: bool) {
        self.since = (!focused).then_some(now);
    }

    /// One frame of the wait at `now`: `true` when [`FOCUS_WAIT`] has passed without window focus (the wait
    /// ends: ask for attention once). Window focus ends the wait without that.
    pub(crate) fn attention_due(&mut self, now: Instant, focused: bool) -> bool {
        let Some(since) = self.since else {
            return false;
        };
        if focused {
            self.since = None;
            false
        } else if now.saturating_duration_since(since) >= FOCUS_WAIT {
            self.since = None;
            true
        } else {
            false
        }
    }

    /// How long the wait has run at `now`; `None` when none waits.
    pub(crate) fn waited(&self, now: Instant) -> Option<Duration> {
        Some(now.saturating_duration_since(self.since?))
    }

    /// How long until the wait is due at `now`; `None` when none waits.
    pub(crate) fn due_in(&self, now: Instant) -> Option<Duration> {
        Some((self.since? + FOCUS_WAIT).saturating_duration_since(now))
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
}
