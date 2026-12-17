//! Waiting for an activation token: the one machine a queued window launch (`windows.rs`), a `Reveal` or
//! `RaiseWorkspace` and this window's own raise after it claims a dropped tab (`raise.rs`) share.
//! An item asks for a token once; it goes with the token when an answer
//! arrives, or without one [`TOKEN_WAIT`] after it asked. A token source drops an answer that
//! breaks the token rule, so such an answer is no answer.
//!
//! What stays different, on purpose:
//! - **How many wait.** Launches queue, oldest first, and only the oldest
//!   asks: each opens a window, so none is dropped. A reveal is one slot:
//!   the latest Open wins, and the one it replaces goes at once without a
//!   token (`RevealWait::start` in `raise.rs`). The window's own raise is one slot too: a second claim while it
//!   waits joins it (`SelfRaiseWait`).
//! - **Where the token comes from.** All use the window's token source (the session's, else eframe's
//!   `ToolkitTokens` in `app/toolkit_tokens.rs`), and share its one request
//!   (`RaiseUi::token_step` in `app/raise/tokens.rs`). An answer that comes after its asker went without goes to no
//!   one (see `Claim` in `app/raise/tokens.rs`).
//! - **When it asks.** A reveal asks in the frame of the click or key (the
//!   end of `logic` and of `ui`), so its token carries that input; a launch
//!   may come from a server message too, and asks in the next `logic`
//!   (queuing it asks for that frame); the window's own raise asks in the `logic` that claims the tab when no
//!   other request holds the token source (else as soon as that request ends), so its token carries the pointer
//!   entering this window or a later input of it.
//! - **When the window closes.** Queued launches are opened without tokens
//!   (a tab moved out waits for its window); a waiting reveal or own raise is dropped.

use std::time::{Duration, Instant};

use witty_platform::ActivationToken;

/// How long an item waits for its activation token before going without
/// one (some platforms never deliver one).
pub(crate) const TOKEN_WAIT: Duration = Duration::from_millis(300);
/// How often a frame runs while an item waits for its token.
pub(crate) const TOKEN_POLL: Duration = Duration::from_millis(50);

/// The answer to a token request, as one frame sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    /// None this frame.
    NotYet,
    /// A token.
    Token(ActivationToken),
}

impl Answer {
    /// Whether an answer arrived (a token or not).
    fn arrived(&self) -> bool {
        !matches!(self, Self::NotYet)
    }

    /// The token, if the answer is one.
    fn token(self) -> Option<ActivationToken> {
        match self {
            Self::Token(t) => Some(t),
            Self::NotYet => None,
        }
    }
}

impl From<Option<ActivationToken>> for Answer {
    /// The token source's answer: its tokens meet the rule by construction.
    fn from(token: Option<ActivationToken>) -> Self {
        token.map_or(Self::NotYet, Self::Token)
    }
}

/// One item waiting for its activation token, and when it asked.
#[derive(Debug)]
pub(crate) struct TokenWait<T> {
    item: T,
    /// When its token was asked for; `None`: not yet.
    asked: Option<Instant>,
}

impl<T> TokenWait<T> {
    /// `item`, not yet asking.
    pub(crate) fn new(item: T) -> Self {
        Self { item, asked: None }
    }

    /// Whether it has not asked for its token yet.
    pub(crate) fn to_ask(&self) -> bool {
        self.asked.is_none()
    }

    /// Marks it asked at `now`: `true` the first time (ask now), `false`
    /// once it has asked (one request per item).
    pub(crate) fn ask(&mut self, now: Instant) -> bool {
        let first = self.asked.is_none();
        self.asked.get_or_insert(now);
        first
    }

    /// Whether it goes now given `answer`: an answer arrived (even before
    /// it asked), or [`TOKEN_WAIT`] has
    /// passed since it asked. One that has not asked waits for its turn.
    pub(crate) fn due(&self, answer: &Answer, now: Instant) -> bool {
        answer.arrived()
            || self
                .asked
                .is_some_and(|at| now.saturating_duration_since(at) >= TOKEN_WAIT)
    }

    /// The item as it goes, with `answer`'s token if it is one.
    pub(crate) fn go(self, answer: Answer) -> (T, Option<ActivationToken>) {
        (self.item, answer.token())
    }

    /// The item, going without a token (replaced, or the window is closing).
    pub(crate) fn into_item(self) -> T {
        self.item
    }
}

/// What waits on the window's token source: the launch queue or the reveal.
/// `RaiseUi::token_step` (in `app/raise/tokens.rs`) runs either the same way.
pub(crate) trait TokenWaiter {
    /// What goes when an item's wait ends.
    type Out;

    /// The item that goes now with `answer` at `now` (see
    /// [`TokenWait::due`]), if any.
    fn poll(&mut self, answer: Answer, now: Instant) -> Option<Self::Out>;

    /// Whether to ask for a token now: the item whose turn it is has not
    /// asked yet (it is marked asked at `now`).
    fn token_request(&mut self, now: Instant) -> bool;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(t: &str) -> ActivationToken {
        ActivationToken::new(t).expect("a valid token")
    }

    #[test]
    fn an_item_asks_once_and_goes_with_an_answer_or_after_the_wait() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut w = TokenWait::new(7);
        assert!(!w.due(&Answer::NotYet, t0 + TOKEN_WAIT), "has not asked");
        assert!(w.to_ask());
        assert!(w.ask(t0));
        assert!(!w.ask(t0 + ms(10)), "one request");
        assert!(!w.to_ask());
        assert!(!w.due(&Answer::NotYet, t0 + TOKEN_WAIT.saturating_sub(ms(1))));
        assert!(
            w.due(&Answer::NotYet, t0 + TOKEN_WAIT),
            "waited from its ask"
        );
        assert_eq!(w.go(Answer::Token(token("tok"))), (7, Some(token("tok"))));
    }

    #[test]
    fn a_token_sources_answer_is_a_token_or_not_yet() {
        assert_eq!(Answer::from(Some(token("a"))), Answer::Token(token("a")));
        assert_eq!(Answer::from(None), Answer::NotYet);
        assert_eq!(TokenWait::new(1).go(Answer::NotYet), (1, None));
    }
}
