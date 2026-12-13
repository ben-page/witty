//! Waiting for an activation token: the one machine a queued window launch
//! (`windows.rs`) and a `Reveal` or `RaiseWorkspace` (`raise.rs`) share.
//! An item asks for a token once; it goes with the token when an answer
//! arrives, or without one [`TOKEN_WAIT`] after it asked. An answer that
//! breaks the token rule counts as no token, and the item goes at once.
//!
//! What stays different, on purpose:
//! - **How many wait.** Launches queue, oldest first, and only the oldest
//!   asks: each opens a window, so none is dropped. A reveal is one slot:
//!   the latest Open wins, and the one it replaces goes at once without a
//!   token (`RevealWait::start` in `raise.rs`).
//! - **Where the token comes from.** Both use the window's token source, and
//!   share its one request (`RaiseUi::token_step` in `app/raise.rs`). Without
//!   one, a launch asks eframe (on X11 its token is the new process's
//!   startup id) and a reveal goes at once: its token serves only another
//!   window's token source, which a window without one cannot feed. eframe
//!   cannot tell its answers apart, so its answer that comes after its
//!   launch went without serves the next launch; the token source's goes to no
//!   one (see `Claim` in `raise.rs`).
//! - **When it asks.** A reveal asks in the frame of the click or key (the
//!   end of `logic` and of `ui`), so its token carries that input; a launch
//!   may come from a server message too, and asks in the next `logic`
//!   (queuing it asks for that frame).
//! - **When the window closes.** Queued launches are opened without tokens
//!   (a tab moved out waits for its window); a waiting reveal is dropped.

use std::time::{Duration, Instant};

use jetty_platform::ActivationToken;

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
    /// An answer that breaks the token rule: no token, and the wait ends.
    Refused,
}

impl Answer {
    /// An answer as text that nothing has checked yet (eframe's): a token if
    /// it meets the rule.
    pub(crate) fn from_text(text: Option<&str>) -> Self {
        match text {
            None => Self::NotYet,
            Some(t) => ActivationToken::new(t).map_or(Self::Refused, Self::Token),
        }
    }

    /// Whether an answer arrived (a token or not).
    fn arrived(&self) -> bool {
        !matches!(self, Self::NotYet)
    }

    /// The token, if the answer is one.
    fn token(self) -> Option<ActivationToken> {
        match self {
            Self::Token(t) => Some(t),
            Self::NotYet | Self::Refused => None,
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
    /// it asked: see the module docs on eframe), or [`TOKEN_WAIT`] has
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
/// `RaiseUi::token_step` (in `app/raise.rs`) runs either the same way.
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
        assert!(w.due(&Answer::Refused, t0), "a refused answer ends it too");
        assert_eq!(w.go(Answer::Token(token("tok"))), (7, Some(token("tok"))));
    }

    #[test]
    fn eframes_text_is_a_token_only_when_it_meets_the_rule() {
        assert_eq!(Answer::from_text(None), Answer::NotYet);
        assert_eq!(Answer::from_text(Some("tok")), Answer::Token(token("tok")));
        assert_eq!(Answer::from_text(Some("bad token")), Answer::Refused);
        assert_eq!(Answer::from_text(Some("")), Answer::Refused);
        assert_eq!(Answer::from(Some(token("a"))), Answer::Token(token("a")));
        assert_eq!(Answer::from(None), Answer::NotYet);
        assert_eq!(TokenWait::new(1).go(Answer::Refused), (1, None));
    }
}
