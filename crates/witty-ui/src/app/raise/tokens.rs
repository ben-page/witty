//! The window's one token request in flight on its token source: who asked ([`TokenClaim`]), the claim
//! ([`Claim`]) and the steps that ask, take and give up ([`RaiseUi::token_step`]). An `impl RaiseUi` block
//! of [`super`]; the fields it works on are the parent's.

use std::time::Instant;

use witty_platform::ActivationToken;
use witty_platform::TokenSource;
use witty_platform::raw_window_handle::HasDisplayHandle;

use super::RaiseUi;
use crate::token_wait::{Answer, TokenWaiter};

/// Who asked the window's token source for a token: a queued window launch (`windows.rs`), a `Reveal` or
/// `RaiseWorkspace`, or this window's own raise after it claims a dropped tab. The window has one token request in
/// flight, and its token goes to whoever asked, never to another (ADR-0048), except after a request is forgotten as its
/// asker gives up: see [`ToolkitTokens`](crate::app::toolkit_tokens::ToolkitTokens) for the one case where a late
/// toolkit answer reaches the next request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum TokenClaim {
    /// The oldest queued window launch.
    Launch,
    /// The pending `Reveal` or `RaiseWorkspace`.
    Reveal,
    /// This window's own raise, after it claims a tab another window dropped.
    SelfRaise,
}

/// The token source's one token request, from the ask until its token is taken or its asker goes
/// without. The token source answers with no id, so the claim says whose an answer is. A claim ends in
/// bounded time: its asker takes the token, or goes without after
/// [`TOKEN_WAIT`](crate::token_wait::TOKEN_WAIT) and the claim ends then. An answer to that
/// abandoned request reaches no one: one polled while no claim is held is dropped, and the next ask
/// replaces the request, so the token source never returns its answer ([`TokenSource::request_token`]); the
/// toolkit's source forgets requests when their asker gives up, and a late answer of it may reach the next
/// request (see [`ToolkitTokens`](crate::app::toolkit_tokens::ToolkitTokens)).
/// No one asks while a claim is held, with one exception: a reveal that replaced a pending reveal
/// asks again while `Asked(Reveal)` is held (the token source replaces the request; the token still
/// goes to a reveal).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Claim {
    /// The token is asked for and has not arrived.
    Asked(TokenClaim),
    /// The token arrived, polled at another's step; its asker takes it at its
    /// next step.
    Arrived(TokenClaim, ActivationToken),
}

impl RaiseUi {
    /// The window's token source: the session's when it has one, else the toolkit's (also with no session).
    fn tokens(&mut self) -> &mut dyn TokenSource {
        match self.session.as_deref_mut().and_then(|s| s.tokens()) {
            Some(tokens) => tokens,
            None => &mut self.toolkit,
        }
    }

    /// The token that arrived for `who`, if any. Polls the token source first
    /// (every step, so no answer lingers for a later request): an answer
    /// goes to the claim's asker, kept for it if `who` is the other; an
    /// answer with no claim (to a request its asker gave up) is dropped.
    /// Every claim ends with the token source (the window is closing).
    pub(super) fn take_token(
        &mut self,
        who: TokenClaim,
        window: &dyn HasDisplayHandle,
    ) -> Option<ActivationToken> {
        if let Some(token) = self.tokens().poll_token(window) {
            self.claim = match self.claim.take() {
                Some(Claim::Asked(by)) => Some(Claim::Arrived(by, token)),
                // The token source keeps one request in flight; a second answer is not this claim's.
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

    /// Whether `who` may ask for a token now: no claim is held. A reveal that replaced a pending one may ask again
    /// while its own kind's claim is out (the token source replaces the request). A waiting reveal asks first, then
    /// the window's own raise, then the next launch, so queued launches cannot hold either back for more than one
    /// claim.
    pub(super) fn may_ask(&self, who: TokenClaim) -> bool {
        match (who, &self.claim) {
            (TokenClaim::Reveal, None | Some(Claim::Asked(TokenClaim::Reveal))) => true,
            (TokenClaim::SelfRaise, None) => !self.reveal.to_ask(),
            (TokenClaim::Launch, None) => !self.reveal.to_ask() && !self.self_raise.to_ask(),
            _ => false,
        }
    }

    /// `who` asks the token source for a token (after [`may_ask`](Self::may_ask)).
    pub(super) fn ask(&mut self, who: TokenClaim, window: &dyn HasDisplayHandle) {
        self.tokens().request_token(window);
        self.claim = Some(Claim::Asked(who));
    }

    /// `who` went without its token ([`TOKEN_WAIT`](crate::token_wait::TOKEN_WAIT) passed): its
    /// claim ends, and the next asker may ask at once. A later answer to the abandoned request
    /// reaches no one (see [`Claim`]).
    pub(super) fn give_up(&mut self, who: TokenClaim) {
        if self.claim == Some(Claim::Asked(who)) {
            self.claim = None;
            self.toolkit.forget();
        }
    }

    /// One frame of `waiter`'s wait on the token source for `who`, at `now`: takes a token that arrived for `who`
    /// ([`take_token`](Self::take_token), polled every frame, so a late answer never serves a later request); the item
    /// it serves goes, or goes without once [`TOKEN_WAIT`](crate::token_wait::TOKEN_WAIT) has passed since it asked
    /// (its claim is then given up); then, if `who` [`may_ask`](Self::may_ask), the item whose turn it is asks. Returns
    /// what goes. The launch queue and the reveal run this same step. An answer to an abandoned request reaches no one,
    /// except the toolkit's late answer to the next request (see
    /// [`ToolkitTokens`](crate::app::toolkit_tokens::ToolkitTokens)).
    pub(in super::super) fn token_step<W: TokenWaiter>(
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
}
