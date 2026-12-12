//! Raising windows: this window when the server asks (`Raise`), the window
//! showing a terminal or workspace the Overview opens (`Reveal` or
//! `RaiseWorkspace` with an activation token from this window), and
//! reporting this window's focus (`WindowFocused`).
//!
//! On Wayland a window cannot raise itself without a token, and winit's own
//! tokens carry no input serial, so compositors with focus stealing
//! prevention ignore them. The window keeps the platform's
//! [`WindowSession`] ([`jetty_platform::window_session`], created at its
//! first frame; on Wayland the Wayland session, `None` on X11), whose
//! [`Activator`] (`None` without `xdg_activation_v1`) makes tokens that carry
//! the latest input on this window and activates this window with a token
//! another one obtained. Without an activator a `Raise` asks for attention
//! through egui. The session runs on eframe's thread only, is pumped once per
//! frame, and is closed when the window closes. It is also the window's key
//! tap ([`RaiseUi::key_tap`], ADR-0033).
// A match on a wire enum names every variant, so a new variant is a compile error here (#198).
#![deny(clippy::wildcard_enum_match_arm)]

use std::time::Instant;

use jetty_platform::raw_window_handle::HasDisplayHandle;
use jetty_platform::{ActivationToken, Activator, KeyTap, WindowSession};
use jetty_protocol::{
    ClientMsg, OverviewRequest, ServerMsg, TerminalId, WireToken, WorkspaceId,
    valid_activation_token,
};

use super::token_wait::{Answer, TOKEN_POLL, TokenWait, TokenWaiter};
use super::{ClientApp, WindowTarget};
use crate::ConnState;

/// The window's side of raising.
#[derive(Default)]
pub(super) struct RaiseUi {
    /// The window's platform session; `None` until the first frame, where
    /// the platform has none (X11), or once closed.
    session: Option<Box<dyn WindowSession>>,
    /// Whether creating the session was tried (once per window).
    tried: bool,
    /// A `Raise` to carry out, the latest one winning.
    raise: Option<PendingRaise>,
    /// A `Reveal` or `RaiseWorkspace` waiting for its token.
    reveal: RevealWait,
    /// The one token request in flight on the activator (see [`Claim`]).
    claim: Option<Claim>,
    /// What was last reported with `WindowFocused`.
    focus: FocusReport,
}

/// Who asked the window's activator for a token: a queued window launch
/// (`windows.rs`) or a `Reveal`/`RaiseWorkspace`. The window has one token
/// request in flight, and its token goes to whoever asked, never to the
/// other (ADR-0021).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TokenClaim {
    /// The oldest queued window launch.
    Launch,
    /// The pending `Reveal` or `RaiseWorkspace`.
    Reveal,
}

/// The activator's one token request, from the ask until its token is taken or its asker goes
/// without. The activator answers with no id, so the claim says whose an answer is. A claim ends in
/// bounded time: its asker takes the token, or goes without after
/// [`TOKEN_WAIT`](super::token_wait::TOKEN_WAIT) and the claim ends then. An answer to that
/// abandoned request reaches no one: one polled while no claim is held is dropped, and the next ask
/// replaces the request, so the activator never returns its answer ([`Activator::request_token`]).
/// No one asks while a claim is held, with one exception: a reveal that replaced a pending reveal
/// asks again while `Asked(Reveal)` is held (the activator replaces the request; the token still
/// goes to a reveal).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Claim {
    /// The token is asked for and has not arrived.
    Asked(TokenClaim),
    /// The token arrived, polled at another's step; its asker takes it at its
    /// next step.
    Arrived(TokenClaim, ActivationToken),
}

impl RaiseUi {
    /// Forgets what belongs to a server that is gone (its terminal ids and
    /// raises); the next connection gets this window's focus again. The claim
    /// ends: a token asked for or arrived is no one's now, and an answer to it
    /// reaches no one (see [`Claim`]).
    pub(super) fn reset(&mut self) {
        self.raise = None;
        self.reveal = RevealWait::default();
        self.claim = None;
        self.focus = FocusReport::default();
    }

    /// The key tap: the window session's when there is a session, else
    /// `other` (the app's `NoKeyTap`, or a test's tap).
    pub(super) fn key_tap<'a>(&'a mut self, other: &'a mut dyn KeyTap) -> &'a mut dyn KeyTap {
        match &mut self.session {
            Some(session) => session.keys(),
            None => other,
        }
    }

    /// The window session's activator, when it has one.
    fn activator(&mut self) -> Option<&mut dyn Activator> {
        self.session.as_deref_mut()?.activator()
    }

    /// Whether this window can ask for and use activation tokens.
    pub(super) fn can_activate(&mut self) -> bool {
        self.activator().is_some()
    }

    /// The token that arrived for `who`, if any. Polls the activator first
    /// (every step, so no answer lingers for a later request): an answer
    /// goes to the claim's asker, kept for it if `who` is the other; an
    /// answer with no claim (to a request its asker gave up) is dropped.
    /// Every claim ends with the activator (the window is closing).
    pub(super) fn take_token(
        &mut self,
        who: TokenClaim,
        window: &dyn HasDisplayHandle,
    ) -> Option<ActivationToken> {
        let Some(polled) = self.activator().map(|a| a.poll_token(window)) else {
            self.claim = None;
            return None;
        };
        if let Some(token) = polled {
            self.claim = match self.claim.take() {
                Some(Claim::Asked(by)) => Some(Claim::Arrived(by, token)),
                // The activator keeps one request in flight; a second answer is not this claim's.
                arrived @ Some(Claim::Arrived(..)) => arrived,
                None => {
                    tracing::debug!("an activation token no one waits for is dropped");
                    None
                }
            };
        }
        match self.claim.take() {
            Some(Claim::Arrived(by, token)) if by == who => Some(token),
            other => {
                self.claim = other;
                None
            }
        }
    }

    /// Whether `who` may ask for a token now: no claim is held. A reveal
    /// that replaced a pending one may ask again while its own kind's claim
    /// is out (the activator replaces the request). A waiting reveal asks
    /// before the next launch, so queued launches cannot hold it back for
    /// more than one claim.
    pub(super) fn may_ask(&self, who: TokenClaim) -> bool {
        match (who, &self.claim) {
            (TokenClaim::Reveal, None | Some(Claim::Asked(TokenClaim::Reveal))) => true,
            (TokenClaim::Launch, None) => !self.reveal.to_ask(),
            _ => false,
        }
    }

    /// `who` asks the activator for a token (after [`may_ask`](Self::may_ask)).
    pub(super) fn ask(&mut self, who: TokenClaim, window: &dyn HasDisplayHandle) {
        if let Some(a) = self.activator() {
            a.request_token(window);
            self.claim = Some(Claim::Asked(who));
        }
    }

    /// `who` went without its token ([`TOKEN_WAIT`](super::token_wait::TOKEN_WAIT) passed): its
    /// claim ends, and the next asker may ask at once. A later answer to the abandoned request
    /// reaches no one (see [`Claim`]).
    pub(super) fn give_up(&mut self, who: TokenClaim) {
        if self.claim == Some(Claim::Asked(who)) {
            self.claim = None;
        }
    }

    /// Carries out a `Raise` that arrived ([`raise_plan`]): the command for
    /// the window, `Focus` once activated, else a request for attention;
    /// `None` when no `Raise` is pending.
    fn raise_now(&mut self, window: &dyn HasDisplayHandle) -> Option<egui::ViewportCommand> {
        let PendingRaise { token } = self.raise.take()?;
        let plan = raise_plan(token, self.can_activate());
        let activated = match (&plan, self.activator()) {
            // The protocol's token rule and the platform's are the same rule (their caps are tied by a test
            // below), so a planned token converts; one that did not would ask for attention.
            (RaisePlan::Activate(t), Some(a)) => ActivationToken::new(t).is_some_and(|token| {
                a.activate(window, &token)
                    .inspect_err(|e| tracing::warn!(error = %e, "could not activate the window"))
                    .is_ok()
            }),
            _ => false,
        };
        tracing::debug!(?plan, activated, "raising the window");
        Some(if activated {
            egui::ViewportCommand::Focus
        } else {
            egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational)
        })
    }

    /// Brings `target` in another window: waits for a token when this window
    /// can ask for one, else goes at once (see [`RevealWait::start`]).
    fn start_reveal(&mut self, target: Bring) -> Vec<ClientMsg> {
        let can_wait = self.can_activate();
        self.reveal.start(target, can_wait)
    }

    /// One frame of `waiter`'s wait on the activator for `who`, at `now`: takes a token that
    /// arrived for `who` ([`take_token`](Self::take_token), polled every frame, so a late answer
    /// never serves a later request); the item it serves goes, or goes without once
    /// [`TOKEN_WAIT`](super::token_wait::TOKEN_WAIT) has passed since it asked (its claim is then
    /// given up); then, if `who` [`may_ask`](Self::may_ask), the item whose turn it is asks.
    /// Returns what goes. The launch queue and the reveal run this same step.
    pub(super) fn token_step<W: TokenWaiter>(
        &mut self,
        who: TokenClaim,
        waiter: &mut W,
        window: &dyn HasDisplayHandle,
        now: Instant,
    ) -> Option<W::Out> {
        let token = self.take_token(who, window);
        let had_token = token.is_some();
        let out = waiter.poll(Answer::from(token), now);
        if out.is_some() && !had_token {
            self.give_up(who);
        }
        if self.may_ask(who) && waiter.token_request(now) {
            self.ask(who, window);
        }
        out
    }

    /// One frame of the reveal wait at `now` ([`token_step`](Self::token_step)):
    /// asks for a pending reveal's token when no launch holds the request.
    /// Returns the `Reveal` or `RaiseWorkspace` to send, with its token or
    /// without after [`TOKEN_WAIT`](super::token_wait::TOKEN_WAIT).
    fn reveal_step(&mut self, window: &dyn HasDisplayHandle, now: Instant) -> Option<ClientMsg> {
        // Lent out while the step runs (moving it allocates nothing): the step reads the claim, and only a
        // launch's step reads the reveal ([`Self::may_ask`]).
        let mut reveal = std::mem::take(&mut self.reveal);
        let msg = self.token_step(TokenClaim::Reveal, &mut reveal, window, now);
        self.reveal = reveal;
        msg
    }
}

/// A `Raise` the window has not carried out yet.
struct PendingRaise {
    /// Its activation token.
    token: Option<String>,
}

/// What the server summons this window to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Summons {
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
pub(super) fn summons(msg: ServerMsg) -> Option<Summons> {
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
pub(super) enum RaisePlan {
    /// Activate this window with the token, then ask for focus.
    Activate(String),
    /// Ask for the user's attention; the desktop decides (no token, or no
    /// activation to use one).
    Attention,
}

/// How to carry out `Raise { activation_token: token }`: activation with a
/// valid token when this window can activate, else a request for
/// attention.
pub(super) fn raise_plan(token: Option<String>, can_activate: bool) -> RaisePlan {
    match token {
        // The protocol's rule refuses an empty token too: an empty token is no token.
        Some(t) if can_activate && valid_activation_token(&t) => RaisePlan::Activate(t),
        _ => RaisePlan::Attention,
    }
}

/// What the Overview brings to the front in another window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Bring {
    /// A terminal (`Reveal`): its tab is selected and it is focused.
    Terminal(TerminalId),
    /// A workspace's window as it is (`RaiseWorkspace`).
    Workspace(WorkspaceId),
}

impl Bring {
    /// The message that brings it, with `activation_token`.
    fn msg(self, activation_token: Option<WireToken>) -> ClientMsg {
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
/// [`TOKEN_WAIT`](super::token_wait::TOKEN_WAIT). One at a time: a new one replaces it. A window
/// with no workspace closes only after its message is sent (`CloseWindow` follows the reveal).
#[derive(Default)]
pub(super) struct RevealWait {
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
    pub(super) fn start(&mut self, target: Bring, can_wait: bool) -> Vec<ClientMsg> {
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
    pub(super) fn to_ask(&self) -> bool {
        self.pending.as_ref().is_some_and(TokenWait::to_ask)
    }

    /// Whether a `Reveal` or `RaiseWorkspace` waits for its token.
    pub(super) fn waiting(&self) -> bool {
        self.pending.is_some()
    }

    /// The window (with no workspace) is to close: `true` when it may close
    /// now; else it closes once the pending `Reveal` or `RaiseWorkspace` is
    /// sent ([`take_close`](Self::take_close)).
    pub(super) fn close_window(&mut self) -> bool {
        if self.pending.is_some() {
            self.close = true;
            false
        } else {
            true
        }
    }

    /// Whether the window closes now: it was to close and its `Reveal` or
    /// `RaiseWorkspace` has gone.
    pub(super) fn take_close(&mut self) -> bool {
        self.pending.is_none() && std::mem::take(&mut self.close)
    }
}

impl TokenWaiter for RevealWait {
    type Out = ClientMsg;

    /// The message to send: with the token once it arrives (an answer breaking the rule counts as
    /// none, sent at once), without one once [`TOKEN_WAIT`](super::token_wait::TOKEN_WAIT) has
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

/// `WindowFocused`, sent once per change of focus and once after each
/// connection is ready.
#[derive(Default)]
pub(super) struct FocusReport {
    /// What the server was last told; `None` on a new connection.
    sent: Option<bool>,
}

impl FocusReport {
    /// The message for `focused`, when the connection is `ready` and the
    /// server has not been told this yet.
    pub(super) fn update(&mut self, focused: bool, ready: bool) -> Option<ClientMsg> {
        if !ready || self.sent == Some(focused) {
            return None;
        }
        self.sent = Some(focused);
        Some(ClientMsg::WindowFocused { focused })
    }
}

impl ClientApp {
    /// Carries out what the server summons this window to do (see
    /// [`summons`]).
    pub(super) fn summoned(&mut self, msg: ServerMsg) {
        match summons(msg) {
            Some(Summons::Raise(token)) => self.raise.raise = Some(PendingRaise { token }),
            Some(Summons::OpenOverlay(request)) => self.open_overview(request),
            Some(Summons::Launch(target)) => self.queue_launch(target),
            None => {}
        }
    }

    /// From `logic`, first thing each frame: creates the window session at
    /// the first frame, then pumps it (once per frame; on Wayland eframe's
    /// loop has read its events from the socket).
    pub(super) fn pump_window_session(&mut self, frame: &eframe::Frame) {
        if !std::mem::replace(&mut self.raise.tried, true) {
            self.raise.session = jetty_platform::window_session(frame)
                .inspect_err(|e| {
                    tracing::warn!(error = %e, "no window session: no activation or key tap");
                })
                .ok()
                .flatten();
            tracing::debug!(
                session = self.raise.session.is_some(),
                activation = self.raise.can_activate(),
                "window activation"
            );
        }
        if let Some(s) = &mut self.raise.session {
            s.pump(frame);
        }
    }

    /// From `logic`, after the server's messages (so the view a `Raise`
    /// follows is applied): raises this window for a `Raise` that arrived
    /// ([`raise_plan`]); a later `Raise` replaces an earlier one.
    pub(super) fn carry_out_raise(&mut self, frame: &eframe::Frame) {
        if let Some(cmd) = self.raise.raise_now(frame) {
            self.ctx.send_viewport_cmd(cmd);
        }
    }

    /// Raises the window showing `target` (the Overview's Open): asks for an
    /// activation token now, at the click or key (once a window launch's
    /// request ends, if one is in flight), and sends the `Reveal` or
    /// `RaiseWorkspace` when it arrives (see
    /// [`reveal_tokens`](Self::reveal_tokens)). With no activator (X11) it
    /// goes at once without one.
    pub(super) fn reveal_with_token(&mut self, target: Bring) {
        for m in self.raise.start_reveal(target) {
            self.send(m);
        }
    }

    /// Closes a window with no workspace once its `Reveal` or
    /// `RaiseWorkspace` (if one waits for its token) is sent.
    pub(super) fn close_after_reveal(&mut self) {
        if self.raise.reveal.close_window() {
            self.close_empty_window();
        }
    }

    /// From the end of `logic` and of `ui` (the frame of the click or key): takes a token that
    /// arrived, asks for a pending reveal's token, sends the `Reveal` or `RaiseWorkspace` (with its
    /// token, or without after [`TOKEN_WAIT`](super::token_wait::TOKEN_WAIT)), and closes the
    /// window if it waited for that. Keeps frames coming while a token is awaited: the session sees
    /// its answer only when a frame pumps it.
    pub(super) fn reveal_tokens(&mut self, frame: &eframe::Frame) {
        if let Some(m) = self.raise.reveal_step(frame, Instant::now()) {
            self.send(m);
        }
        if self.raise.reveal.take_close() {
            self.close_empty_window();
        }
        if self.raise.reveal.waiting() {
            self.ctx.request_repaint_after(TOKEN_POLL);
        }
    }

    /// From `logic`: tells the server when this window's focus changes, and
    /// once each connection is ready.
    pub(super) fn report_focus(&mut self, ctx: &egui::Context) {
        let focused = super::window_has_focus(ctx);
        let ready = self.conn_state() == Some(ConnState::Ready);
        if let Some(m) = self.raise.focus.update(focused, ready) {
            self.send(m);
        }
    }

    /// From `logic`: the window is closing (a close request is in this
    /// frame's input, from the user or from a `Close` sent earlier): the
    /// window session releases its platform objects while the window is still
    /// open (the Wayland session leaks them on a plain drop).
    pub(super) fn close_session_if_closing(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if ctx.input(|i| i.viewport().close_requested())
            && let Some(s) = self.raise.session.take()
        {
            s.close(frame);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::FrameIn;
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use jetty_platform::raw_window_handle::DisplayHandle;

    use super::super::token_wait::TOKEN_WAIT;
    use super::super::windows::{LaunchQueue, flush_launches, launch_step};
    use super::super::{OpenWindow, WindowLaunch};
    use super::*;

    /// Nothing to send now.
    const NONE: Vec<ClientMsg> = Vec::new();

    /// A raise that could not activate the window.
    const ATTENTION: egui::ViewportCommand =
        egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational);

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
    fn focus_changes_send_window_focused_once() {
        let mut f = FocusReport::default();
        assert_eq!(f.update(true, false), None, "not connected yet");
        assert_eq!(
            f.update(true, true),
            Some(ClientMsg::WindowFocused { focused: true }),
            "once after connecting"
        );
        assert_eq!(f.update(true, true), None);
        assert_eq!(
            f.update(false, true),
            Some(ClientMsg::WindowFocused { focused: false })
        );
        assert_eq!(f.update(false, true), None);
        assert_eq!(f.update(true, false), None, "connection lost");
        // A new connection is told again.
        let mut raise = RaiseUi {
            focus: f,
            ..RaiseUi::default()
        };
        raise.reset();
        assert_eq!(
            raise.focus.update(false, true),
            Some(ClientMsg::WindowFocused { focused: false })
        );
    }

    /// A ready test app showing terminals 1 and 2, terminal 1 focused.
    fn showing_two_terminals() -> ClientApp {
        use super::super::test_support::{split, term};
        let mut app = ClientApp::for_test();
        app.show(split(jetty_protocol::SplitDir::Right, term(1), term(2)));
        app.mirror.focus(term(1));
        app
    }

    /// The terminal focus reports in `sent`.
    fn focus_reports(sent: &[ClientMsg]) -> Vec<ClientMsg> {
        sent.iter()
            .filter(|m| matches!(m, ClientMsg::FocusReport { .. }))
            .cloned()
            .collect()
    }

    /// The `SetPrefs` in `sent`.
    fn set_prefs(sent: &[ClientMsg]) -> Vec<ClientMsg> {
        sent.iter()
            .filter(|m| matches!(m, ClientMsg::SetPrefs(_)))
            .cloned()
            .collect()
    }

    fn focus_report(n: u64, focused: bool) -> ClientMsg {
        ClientMsg::FocusReport {
            term: TerminalId::from(n),
            focused,
        }
    }

    /// `settings` with a change that reaches the prefs, and one that does
    /// not.
    fn edited(settings: &jetty_config::Settings) -> jetty_config::Settings {
        let mut new = settings.clone();
        new.workspaces.auto_per_repo = !new.workspaces.auto_per_repo;
        new.tabs.style = jetty_config::TabStyle::Scroll;
        new
    }

    #[test]
    fn a_hidden_window_reports_terminal_focus_out() {
        let mut app = showing_two_terminals();
        app.frame(FrameIn::idle().focused(true));
        assert_eq!(focus_reports(&app.take_sent()), [focus_report(1, true)]);
        // The window loses focus while hidden: only `logic` runs.
        app.frame(FrameIn::idle().focused(false).hidden());
        assert_eq!(focus_reports(&app.take_sent()), [focus_report(1, false)]);
        app.frame(FrameIn::idle().focused(false).hidden());
        assert_eq!(focus_reports(&app.take_sent()), [], "once");
    }

    #[test]
    fn a_hidden_window_applies_a_config_reload() {
        let mut app = showing_two_terminals();
        app.frame(FrameIn::idle().focused(true).hidden());
        app.take_sent();
        let new = edited(app.settings.get());
        app.reload_file(new.clone());
        app.frame(FrameIn::idle().focused(true).hidden());
        assert_eq!(*app.settings.get(), new, "applied");
        assert_eq!(app.settings.tab_style(), jetty_config::TabStyle::Scroll);
        assert_eq!(
            set_prefs(&app.take_sent()),
            [ClientMsg::SetPrefs(crate::workspaces::prefs_of(&new))],
            "the server is told"
        );
    }

    #[test]
    fn hidden_window_work_happens_once_in_a_shown_window() {
        let mut app = showing_two_terminals();
        app.frame(FrameIn::idle().focused(true));
        let sent = app.take_sent();
        assert_eq!(focus_reports(&sent), [focus_report(1, true)]);
        assert_eq!(set_prefs(&sent).len(), 1, "the first prefs");
        let new = edited(app.settings.get());
        app.reload_file(new.clone());
        // `logic` then `ui` in one pass, the window losing focus.
        app.frame(FrameIn::idle().focused(false));
        let sent = app.take_sent();
        assert_eq!(focus_reports(&sent), [focus_report(1, false)]);
        assert_eq!(
            set_prefs(&sent),
            [ClientMsg::SetPrefs(crate::workspaces::prefs_of(&new))]
        );
        assert_eq!(*app.settings.get(), new);
        assert_eq!(app.test_port().unread(), 0, "the reload is taken");
    }

    #[test]
    fn a_hidden_window_reload_keeps_the_settings_dialogs_preview() {
        use jetty_config::{SettingValue, entry};
        let mut app = showing_two_terminals();
        app.frame(FrameIn::idle().focused(true).hidden());
        app.take_sent();
        let d = super::super::Dialog::Settings(Box::new(
            super::super::settings_view::SettingsDialog::new(
                app.settings.get().clone(),
                app.settings.font_px(),
            ),
        ));
        assert!(app.open_dialog(d));
        let Some(super::super::Dialog::Settings(d)) = app.dialog.as_mut() else {
            panic!("no settings dialog");
        };
        d.draft.set(
            entry("colors.scheme").expect("entry"),
            SettingValue::Str("gruvbox-dark".into()),
        );
        app.preview_settings();
        let new = edited(app.settings.get());
        app.reload_file(new.clone());
        app.frame(FrameIn::idle().focused(false).hidden());
        assert_eq!(
            app.settings.get().colors.name(),
            "gruvbox-dark",
            "still previewed"
        );
        assert_eq!(
            app.settings.tab_style(),
            jetty_config::TabStyle::Scroll,
            "the file's"
        );
        assert_eq!(
            set_prefs(&app.take_sent()),
            [ClientMsg::SetPrefs(crate::workspaces::prefs_of(&new))],
            "the file's prefs, once"
        );
        assert!(app.dialog.is_open(), "the dialog stays open");
    }

    /// The window focus reports in `sent`.
    fn window_reports(sent: &[ClientMsg]) -> Vec<ClientMsg> {
        sent.iter()
            .filter(|m| matches!(m, ClientMsg::WindowFocused { .. }))
            .cloned()
            .collect()
    }

    #[test]
    fn a_hidden_window_reports_its_own_focus_out() {
        let mut app = showing_two_terminals();
        app.frame(FrameIn::idle().focused(true));
        assert_eq!(
            window_reports(&app.take_sent()),
            [ClientMsg::WindowFocused { focused: true }]
        );
        app.frame(FrameIn::idle().focused(true));
        assert_eq!(window_reports(&app.take_sent()), [], "once when shown");
        // The window loses focus while hidden: only `logic` runs.
        app.frame(FrameIn::idle().focused(false).hidden());
        assert_eq!(
            window_reports(&app.take_sent()),
            [ClientMsg::WindowFocused { focused: false }]
        );
        app.frame(FrameIn::idle().focused(false).hidden());
        assert_eq!(window_reports(&app.take_sent()), [], "once when hidden");
    }

    #[test]
    fn a_hidden_window_stops_marking_its_terminals_seen() {
        use jetty_protocol::{StatusView, TerminalView};
        let status = |app: &mut ClientApp, s: StatusView| {
            let mut v = TerminalView::default();
            v.id = TerminalId::from(1);
            v.status = s;
            app.mirror.insert_status(v);
        };
        let marks = |sent: Vec<ClientMsg>| -> Vec<ClientMsg> {
            sent.into_iter()
                .filter(|m| matches!(m, ClientMsg::MarkSeen { .. }))
                .collect()
        };
        let mut app = showing_two_terminals();
        status(&mut app, StatusView::Done);
        app.frame(FrameIn::idle().focused(true));
        assert_eq!(
            marks(app.take_sent()),
            [ClientMsg::MarkSeen {
                term: TerminalId::from(1)
            }],
            "seen while focused"
        );
        // The window loses focus while hidden, then the terminal fails.
        app.frame(FrameIn::idle().focused(false).hidden());
        status(&mut app, StatusView::Failed);
        app.frame(FrameIn::idle().focused(false).hidden());
        assert_eq!(marks(app.take_sent()), [], "not seen while unfocused");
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

    #[test]
    fn open_overview_reply_queues_a_launch() {
        let target = WindowTarget::Overview {
            request: OverviewRequest::ConfirmQuitAll,
        };
        assert_eq!(
            summons(ServerMsg::OpenOverview {
                request: OverviewRequest::ConfirmQuitAll
            }),
            Some(Summons::Launch(target.clone()))
        );
        // The launch queue runs it like any window, with a token.
        let mut app = ClientApp::for_test();
        app.queue_launch(target.clone());
        let launched = app.windows.next_launch_for_test(Some("tok".into()));
        assert_eq!(
            launched.map(|l| (l.target, l.activation_token.map(|t| t.as_str().to_owned()))),
            Some((target, Some("tok".into())))
        );
    }

    /// What the scripted window session was asked, and what it hands out. It keeps the `Activator` contract: a
    /// new request replaces the one in flight, whose answer never comes and whose untaken token is dropped.
    #[derive(Default)]
    struct Script {
        /// The token requested and not yet answered (one at most).
        in_flight: Vec<String>,
        /// The answered token, until `poll_token` takes it or a new request drops it.
        answered: VecDeque<String>,
        /// How many tokens were requested.
        requests: u32,
        /// The tokens `activate` was called with (it always fails).
        activations: Vec<String>,
    }

    impl Script {
        /// The compositor answers every request in flight.
        fn answer(&mut self) {
            self.answered.extend(self.in_flight.drain(..));
        }
    }

    /// A window session whose activator makes a token per request (answered when the test says) and fails every
    /// activation; with `activation` false it has no activator.
    struct ScriptedSession {
        script: Rc<RefCell<Script>>,
        activation: bool,
        keys: jetty_platform::NoKeyTap,
    }

    impl ScriptedSession {
        fn boxed(script: &Rc<RefCell<Script>>, activation: bool) -> Box<dyn WindowSession> {
            Box::new(Self {
                script: Rc::clone(script),
                activation,
                keys: jetty_platform::NoKeyTap,
            })
        }
    }

    impl WindowSession for ScriptedSession {
        fn pump(&mut self, _window: &dyn HasDisplayHandle) {}

        fn keys(&mut self) -> &mut dyn KeyTap {
            &mut self.keys
        }

        fn activator(&mut self) -> Option<&mut dyn Activator> {
            if self.activation { Some(self) } else { None }
        }

        fn close(self: Box<Self>, _window: &dyn HasDisplayHandle) {}
    }

    impl Activator for ScriptedSession {
        fn request_token(&mut self, _window: &dyn HasDisplayHandle) {
            let mut s = self.script.borrow_mut();
            // The replaced request: its answer never comes, and its token not yet taken is dropped. RaiseUi
            // polls before every ask, so `answered` is already empty here in these tests: the contract, not a
            // path they reach.
            s.in_flight.clear();
            s.answered.clear();
            s.requests += 1;
            let token = format!("tok-{}", s.requests);
            s.in_flight.push(token);
        }

        fn poll_token(&mut self, _window: &dyn HasDisplayHandle) -> Option<ActivationToken> {
            let token = self.script.borrow_mut().answered.pop_front()?;
            ActivationToken::new(&token)
        }

        fn activate(
            &mut self,
            _window: &dyn HasDisplayHandle,
            token: &ActivationToken,
        ) -> Result<(), jetty_platform::PlatformError> {
            self.script
                .borrow_mut()
                .activations
                .push(token.as_str().to_owned());
            Err(jetty_platform::PlatformError::Wayland {
                context: "activate",
                message: "scripted failure".to_owned(),
            })
        }
    }

    #[test]
    fn a_scripted_activator_serves_a_reveal() {
        let window = DisplayHandle::web();
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let script = Rc::new(RefCell::new(Script::default()));
        let mut raise = RaiseUi {
            session: Some(ScriptedSession::boxed(&script, true)),
            ..RaiseUi::default()
        };

        // A reveal waits for the token asked for at the click, and carries it.
        assert_eq!(raise.start_reveal(t(3)), NONE);
        assert_eq!(raise.reveal_step(&window, t0), None, "asked, not answered");
        assert_eq!(script.borrow().requests, 1);
        assert_eq!(raise.reveal_step(&window, t0 + ms(10)), None, "asks once");
        assert_eq!(script.borrow().requests, 1);
        script.borrow_mut().answer();
        assert_eq!(
            raise.reveal_step(&window, t0 + ms(20)),
            Some(reveal(t(3), Some("tok-1")))
        );

        // Adversarial: activation fails, so the window asks for attention.
        raise.raise = Some(PendingRaise {
            token: Some("from-server".into()),
        });
        assert_eq!(raise.raise_now(&window), Some(ATTENTION));
        assert_eq!(script.borrow().activations, ["from-server"]);
        assert_eq!(raise.raise_now(&window), None, "carried out once");

        // Adversarial: the token arrives after TOKEN_WAIT. The reveal has gone without one; the late token is
        // taken and dropped, and the next reveal waits for its own.
        assert_eq!(raise.start_reveal(t(4)), NONE);
        assert_eq!(raise.reveal_step(&window, t0), None);
        assert_eq!(
            raise.reveal_step(&window, t0 + TOKEN_WAIT),
            Some(reveal(t(4), None))
        );
        script.borrow_mut().answer();
        assert_eq!(raise.reveal_step(&window, t0 + TOKEN_WAIT + ms(5)), None);
        assert!(
            script.borrow().answered.is_empty(),
            "the late token is taken"
        );
        assert_eq!(raise.start_reveal(t(5)), NONE);
        assert_eq!(
            raise.reveal_step(&window, t0 + TOKEN_WAIT + ms(10)),
            None,
            "the late token does not serve it"
        );
        script.borrow_mut().answer();
        assert_eq!(
            raise.reveal_step(&window, t0 + TOKEN_WAIT + ms(20)),
            Some(reveal(t(5), Some("tok-3")))
        );

        // Adversarial: the reveal goes without its token and the next reveal asks in the same frame. Its request
        // replaces the abandoned one, whose answer then never comes: the new reveal takes only its own.
        let ta = t0 + TOKEN_WAIT + ms(30);
        assert_eq!(raise.start_reveal(t(6)), NONE);
        assert_eq!(raise.reveal_step(&window, ta), None);
        assert_eq!(script.borrow().requests, 4);
        assert_eq!(
            raise.reveal_step(&window, ta + TOKEN_WAIT),
            Some(reveal(t(6), None))
        );
        assert_eq!(raise.start_reveal(t(7)), NONE);
        assert_eq!(raise.reveal_step(&window, ta + TOKEN_WAIT), None);
        assert_eq!(script.borrow().requests, 5, "the next reveal asks at once");
        script.borrow_mut().answer();
        assert_eq!(
            raise.reveal_step(&window, ta + TOKEN_WAIT + ms(10)),
            Some(reveal(t(7), Some("tok-5")))
        );

        // A session without an activator: the reveal goes at once, and a raise asks for attention.
        let mut raise = RaiseUi {
            session: Some(ScriptedSession::boxed(&script, false)),
            ..RaiseUi::default()
        };
        assert_eq!(raise.start_reveal(t(6)), vec![reveal(t(6), None)]);
        raise.raise = Some(PendingRaise {
            token: Some("tok".into()),
        });
        assert_eq!(raise.raise_now(&window), Some(ATTENTION));
        assert_eq!(
            script.borrow().requests,
            5,
            "no request without an activator"
        );
        assert_eq!(script.borrow().activations.len(), 1, "no activation either");
    }

    fn ws(n: u64) -> WindowTarget {
        WindowTarget::Workspace(WorkspaceId::from(n))
    }

    /// A window with a scripted activator, a reveal wait and a launch queue, stepped as `logic` and `ui` step
    /// them.
    struct OneRequest {
        window: DisplayHandle<'static>,
        script: Rc<RefCell<Script>>,
        raise: RaiseUi,
        launches: LaunchQueue,
    }

    impl OneRequest {
        fn new() -> Self {
            let script = Rc::new(RefCell::new(Script::default()));
            Self {
                window: DisplayHandle::web(),
                raise: RaiseUi {
                    session: Some(ScriptedSession::boxed(&script, true)),
                    ..RaiseUi::default()
                },
                script,
                launches: LaunchQueue::default(),
            }
        }

        /// One frame of launches: the launch that runs, as `(target, token)`.
        fn launch(&mut self, now: Instant) -> Option<(WindowTarget, Option<String>)> {
            launch_step(&mut self.launches, &mut self.raise, &self.window, now)
                .map(|l| (l.target, l.activation_token.map(|t| t.as_str().to_owned())))
        }

        /// One frame of the reveal wait: the message it sends.
        fn reveal(&mut self, now: Instant) -> Option<ClientMsg> {
            self.raise.reveal_step(&self.window, now)
        }

        fn requests(&self) -> u32 {
            self.script.borrow().requests
        }

        /// The compositor answers every request in flight.
        fn answer(&self) {
            self.script.borrow_mut().answer();
        }

        /// The compositor never answers the requests in flight.
        fn ignore(&self) {
            self.script.borrow_mut().in_flight.clear();
        }
    }

    /// The scripted activator's `n`th token.
    fn tok(n: u32) -> String {
        format!("tok-{n}")
    }

    #[test]
    fn a_launch_and_a_reveal_never_share_a_token() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut w = OneRequest::new();

        // A reveal starts and a launch is queued: one token arrives, and it goes to the reveal, even when the
        // launch polls first; then the launch asks.
        assert_eq!(w.raise.start_reveal(t(3)), NONE);
        w.launches.push(ws(1));
        assert_eq!(w.reveal(t0), None, "the reveal asks");
        assert_eq!(w.launch(t0), None);
        assert_eq!(w.requests(), 1, "one request in flight: the launch waits");
        w.answer();
        assert_eq!(w.launch(t0 + ms(10)), None);
        assert_eq!(
            w.requests(),
            1,
            "the launch neither takes the token nor asks"
        );
        assert_eq!(w.reveal(t0 + ms(10)), Some(reveal(t(3), Some("tok-1"))));
        assert_eq!(w.launch(t0 + ms(20)), None);
        assert_eq!(w.requests(), 2, "then the launch asks");

        // The other way round: a reveal started now does not ask while the launch waits, nor take its token; it
        // asks before the next launch.
        assert_eq!(w.raise.start_reveal(t(4)), NONE);
        assert_eq!(w.reveal(t0 + ms(25)), None);
        assert_eq!(w.requests(), 2, "the reveal waits for the launch's request");
        w.launches.push(ws(2));
        w.answer();
        assert_eq!(w.reveal(t0 + ms(30)), None);
        assert_eq!(w.launch(t0 + ms(30)), Some((ws(1), Some(tok(2)))));
        assert_eq!(w.requests(), 2, "the reveal asks before the next launch");
        assert_eq!(w.reveal(t0 + ms(35)), None);
        assert_eq!(w.launch(t0 + ms(35)), None);
        assert_eq!(w.requests(), 3);
        w.answer();
        assert_eq!(w.launch(t0 + ms(40)), None);
        assert_eq!(w.reveal(t0 + ms(40)), Some(reveal(t(4), Some("tok-3"))));
        assert_eq!(w.launch(t0 + ms(45)), None);
        assert_eq!(w.requests(), 4);
        w.answer();
        assert_eq!(w.launch(t0 + ms(50)), Some((ws(2), Some(tok(4)))));
    }

    #[test]
    fn a_launch_and_a_reveal_never_share_a_late_token() {
        // The reveal's wait ends without its token. The launch asks in the same frame, which replaces the
        // reveal's request: that request's answer never comes, and the launch takes only its own. An answer that
        // comes before the next ask is taken and dropped (`a_server_gone_mid_wait_leaves_its_token_to_no_one`).
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut w = OneRequest::new();
        assert_eq!(w.raise.start_reveal(t(5)), NONE);
        w.launches.push(ws(3));
        assert_eq!(w.reveal(t0), None);
        assert_eq!(w.requests(), 1);
        assert_eq!(w.reveal(t0 + TOKEN_WAIT), Some(reveal(t(5), None)));
        assert_eq!(w.launch(t0 + TOKEN_WAIT), None);
        assert_eq!(w.requests(), 2, "the launch asks at once");
        w.answer();
        assert_eq!(
            w.launch(t0 + TOKEN_WAIT + ms(10)),
            Some((ws(3), Some(tok(2)))),
            "the launch takes its own token"
        );
        assert!(
            w.script.borrow().answered.is_empty(),
            "the reveal's late token never came"
        );
    }

    #[test]
    fn a_launch_and_a_reveal_both_time_out() {
        // Each asks as soon as the request before it is given up, and goes without its token TOKEN_WAIT after it
        // asked.
        let t0 = Instant::now();
        let just_before = TOKEN_WAIT.saturating_sub(Duration::from_millis(1));
        let mut w = OneRequest::new();
        assert_eq!(w.raise.start_reveal(t(6)), NONE);
        w.launches.push(ws(4));
        assert_eq!(w.reveal(t0), None);
        assert_eq!(w.requests(), 1);
        assert_eq!(w.reveal(t0 + TOKEN_WAIT), Some(reveal(t(6), None)));
        let t1 = t0 + TOKEN_WAIT;
        assert_eq!(w.launch(t1), None);
        assert_eq!(w.requests(), 2, "the launch asks at once");
        w.ignore();
        assert_eq!(w.launch(t1 + just_before), None);
        assert_eq!(
            w.launch(t1 + TOKEN_WAIT),
            Some((ws(4), None)),
            "and goes without its token"
        );
        let t2 = t1 + TOKEN_WAIT;
        assert_eq!(w.raise.start_reveal(t(7)), NONE);
        assert_eq!(w.reveal(t2), None);
        assert_eq!(w.requests(), 3, "the reveal asks at once");
        w.ignore();
        assert_eq!(w.reveal(t2 + just_before), None);
        assert_eq!(w.reveal(t2 + TOKEN_WAIT), Some(reveal(t(7), None)));
    }

    #[test]
    fn a_reveal_behind_a_timed_out_launch_asks_at_once() {
        // A reveal started while a launch waits for its token asks in the frame the launch goes without, not
        // TOKEN_WAIT later: its request replaces the launch's, whose answer then never comes.
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut w = OneRequest::new();
        w.launches.push(ws(7));
        assert_eq!(w.launch(t0), None);
        assert_eq!(w.requests(), 1);
        assert_eq!(w.raise.start_reveal(t(9)), NONE);
        assert_eq!(w.reveal(t0 + ms(10)), None);
        assert_eq!(w.requests(), 1, "the reveal waits for the launch's request");
        assert_eq!(w.launch(t0 + TOKEN_WAIT), Some((ws(7), None)));
        assert_eq!(w.reveal(t0 + TOKEN_WAIT), None);
        assert_eq!(
            w.requests(),
            2,
            "the reveal asks as soon as the launch gives up"
        );
        w.answer();
        assert_eq!(
            w.reveal(t0 + TOKEN_WAIT + ms(10)),
            Some(reveal(t(9), Some("tok-2")))
        );
    }

    #[test]
    fn a_launch_and_a_reveal_waiting_when_the_window_closes() {
        // The window closes mid-wait: its session goes (`close_session_if_closing`) and `on_exit` opens every
        // queued launch, token or not; a reveal still waiting to ask goes without one.
        let t0 = Instant::now();
        let mut w = OneRequest::new();
        w.launches.push(ws(5));
        w.launches.push(ws(6));
        assert_eq!(w.launch(t0), None);
        assert_eq!(w.requests(), 1);
        assert_eq!(w.raise.start_reveal(t(8)), NONE);
        assert_eq!(w.reveal(t0), None);
        assert_eq!(w.requests(), 1, "the reveal waits for the launch's request");
        w.raise.session = None;
        let opened = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&opened);
        let open: OpenWindow = Arc::new(move |l: WindowLaunch| {
            seen.lock()
                .expect("lock")
                .push((l.target, l.activation_token.map(|t| t.as_str().to_owned())));
            Ok(())
        });
        flush_launches(&open, &mut w.launches);
        assert_eq!(
            *opened.lock().expect("lock"),
            vec![(ws(5), None), (ws(6), None)]
        );
        let t1 = t0 + Duration::from_millis(1);
        assert_eq!(w.reveal(t1), None);
        assert_eq!(w.reveal(t1 + TOKEN_WAIT), Some(reveal(t(8), None)));
        assert_eq!(w.requests(), 1, "no request without a session");
    }

    #[test]
    fn a_server_gone_mid_wait_leaves_its_token_to_no_one() {
        // The server goes while the launch waits: the queue and the reveal are reset, and the answer to the old
        // request serves no later one. An answer that comes before the next ask is taken and dropped; the next
        // launch asks at once.
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut w = OneRequest::new();
        w.launches.push(ws(9));
        assert_eq!(w.launch(t0), None);
        assert_eq!(w.requests(), 1);
        let t1 = t0 + ms(10);
        w.launches = LaunchQueue::default();
        w.raise.reset();
        w.launches.push(ws(10));
        w.answer();
        assert_eq!(w.launch(t1), None, "the old answer is not the launch's");
        assert!(
            w.script.borrow().answered.is_empty(),
            "it is taken and dropped"
        );
        assert_eq!(w.requests(), 2, "and the launch asks at once");
        w.answer();
        assert_eq!(w.launch(t1 + ms(10)), Some((ws(10), Some(tok(2)))));

        // No answer before the next ask: the launch asks at once, which replaces the old request; its answer
        // never comes.
        let t2 = t1 + ms(1000);
        w.launches.push(ws(11));
        assert_eq!(w.launch(t2), None);
        assert_eq!(w.requests(), 3);
        w.launches = LaunchQueue::default();
        w.raise.reset();
        w.launches.push(ws(12));
        assert_eq!(w.launch(t2 + ms(10)), None);
        assert_eq!(w.requests(), 4, "the launch asks at once");
        w.answer();
        assert_eq!(w.launch(t2 + ms(20)), Some((ws(12), Some(tok(4)))));
    }

    #[test]
    fn a_replacing_reveal_asks_again_and_a_queued_launch_does_not() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut w = OneRequest::new();
        assert_eq!(w.raise.start_reveal(t(3)), NONE);
        w.launches.push(ws(1));
        assert_eq!(w.reveal(t0), None);
        assert_eq!(w.launch(t0), None);
        assert_eq!(w.requests(), 1);
        // A second Open replaces the pending reveal, which goes without its token.
        assert_eq!(w.raise.start_reveal(t(4)), vec![reveal(t(3), None)]);
        assert_eq!(w.reveal(t0 + ms(10)), None);
        assert_eq!(w.requests(), 2, "the replacing reveal asks again");
        assert_eq!(w.launch(t0 + ms(10)), None);
        assert_eq!(w.requests(), 2, "the launch still does not ask");
        // The second request replaced the first, whose answer never comes: the reveal takes the second's token,
        // and the launch then asks for its own.
        w.answer();
        assert_eq!(w.reveal(t0 + ms(20)), Some(reveal(t(4), Some("tok-2"))));
        assert_eq!(w.launch(t0 + ms(20)), None);
        assert_eq!(w.requests(), 3);
        w.answer();
        assert_eq!(w.launch(t0 + ms(30)), Some((ws(1), Some(tok(3)))));
    }

    #[test]
    fn the_caps_jetty_ui_alone_can_see_are_the_protocols() {
        // jetty-platform and jetty-config cannot depend on the protocol or on core, so each repeats a number;
        // this test, which sees all of them, ties the copies together.
        assert_eq!(
            jetty_platform::MAX_ACTIVATION_TOKEN,
            jetty_protocol::MAX_ACTIVATION_TOKEN
        );
        assert_eq!(
            jetty_config::MAX_PROFILE_AGENT,
            jetty_protocol::MAX_AGENT_ID
        );
    }
}
