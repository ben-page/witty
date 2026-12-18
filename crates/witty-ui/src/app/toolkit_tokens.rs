//! A [`TokenSource`] over eframe's activation tokens, for a window whose platform session offers none (X11:
//! winit's startup ids carry the window's last input time; a window launched with one reads it as
//! `DESKTOP_STARTUP_ID`).
//!
//! eframe has one token slot ([`eframe::Frame::take_activation_token`]) and no request id, so two answers that
//! arrive between two pumps collapse into the last. The source counts the requests outstanding and treats an
//! answer seen while more than one is outstanding as stale (dropped, one fewer outstanding), so it never hands a
//! possibly stale answer to the newest request. In the rare case where two answers collapse, the newest request
//! gets none, and its asker falls back after [`TOKEN_WAIT`](crate::token_wait::TOKEN_WAIT).
//!
//! When an asker gives up the source forgets its requests ([`ToolkitTokens::forget`]), so a lost answer cannot poison
//! the count. A late answer to the forgotten request then meets no claim (dropped) or the next request. On X11
//! every answer is a startup id carrying this window's last input time, so the worst case is an older time that the
//! window manager may refuse; the raise then asks for attention.
//!
//! winit's X11 startup id begins with the host name. An answer is kept only if it passes
//! `witty_core::valid_activation_token` (printable UTF-8 within the cap), so a host name that is not ASCII is fine.

use witty_platform::raw_window_handle::HasDisplayHandle;
use witty_platform::{ActivationToken, TokenSource};

/// The toolkit's token requests, counted. It holds no `Frame`: [`pump`](Self::pump) sends and collects through
/// the one the window's frame lends it.
#[derive(Default)]
pub(super) struct ToolkitTokens {
    /// Requests asked for whose answer has not been seen.
    outstanding: usize,
    /// A request is asked for and not yet sent to the toolkit.
    to_send: bool,
    /// The answer to the newest request, until polled.
    ready: Option<ActivationToken>,
}

impl ToolkitTokens {
    /// Once per frame: sends a request asked for since the last pump, then takes the toolkit's answer.
    pub(super) fn pump(&mut self, frame: &mut eframe::Frame) {
        if std::mem::take(&mut self.to_send) {
            frame.request_activation_token();
        }
        if let Some(answer) = frame.take_activation_token() {
            self.answered(&answer);
        }
    }

    /// Whether a request is asked for and waits for the next pump to be sent.
    pub(super) fn unsent(&self) -> bool {
        self.to_send
    }

    /// Forgets the requests outstanding, sent or not (their asker gave up, or the window's claim ended), so an
    /// answer lost for good cannot make every later answer stale.
    pub(super) fn forget(&mut self) {
        self.outstanding = 0;
        self.to_send = false;
        self.ready = None;
    }

    /// The toolkit answered with `text`. An answer with no request is dropped; so is one seen while more than one
    /// request is outstanding (answers arrive in request order, so it is an older request's); an answer
    /// breaking the token rule is dropped, and still answers its request.
    pub(super) fn answered(&mut self, text: &str) {
        match self.outstanding {
            0 => tracing::debug!("a toolkit activation token no request waits for is dropped"),
            1 => {
                self.outstanding = 0;
                self.ready = ActivationToken::new(text);
            }
            _ => {
                self.outstanding -= 1;
                tracing::debug!("a stale toolkit activation token is dropped");
            }
        }
    }
}

impl TokenSource for ToolkitTokens {
    fn request_token(&mut self, _window: &dyn HasDisplayHandle) {
        // The newest request is the one an answer may serve: an earlier answer is not kept for it.
        self.ready = None;
        self.outstanding += 1;
        self.to_send = true;
    }

    fn poll_token(&mut self, _window: &dyn HasDisplayHandle) -> Option<ActivationToken> {
        self.ready.take()
    }
}

#[cfg(test)]
mod tests {
    use witty_platform::raw_window_handle::{DisplayHandle, HasDisplayHandle};

    use super::*;

    #[test]
    fn toolkit_token_contract() {
        let window = DisplayHandle::web();
        let mut tokens = ToolkitTokens::default();
        witty_platform::conformance::token_source_conformance(&mut tokens, &window, |s, n| {
            // Unlike a cancelled Wayland object, the toolkit still answers request four.
            if n == 5 {
                s.answered("tok-4");
                assert!(s.poll_token(&window).is_none());
            }
            s.answered(&format!("tok-{n}"));
        });
    }

    fn polled(tokens: &mut ToolkitTokens) -> Option<String> {
        let window = DisplayHandle::web();
        let window: &dyn HasDisplayHandle = &window;
        tokens.poll_token(window).map(|t| t.as_str().to_owned())
    }

    fn request(tokens: &mut ToolkitTokens) {
        let window = DisplayHandle::web();
        tokens.request_token(&window);
    }

    #[test]
    fn one_request_one_answer_is_polled_once() {
        let mut tokens = ToolkitTokens::default();
        request(&mut tokens);
        assert_eq!(polled(&mut tokens), None, "no answer yet");
        tokens.answered("tok1");
        assert_eq!(polled(&mut tokens).as_deref(), Some("tok1"));
        assert_eq!(polled(&mut tokens), None, "taken once");
    }

    #[test]
    fn with_two_requests_out_the_first_answer_is_stale() {
        let mut tokens = ToolkitTokens::default();
        request(&mut tokens);
        request(&mut tokens);
        tokens.answered("old");
        assert_eq!(polled(&mut tokens), None);
        tokens.answered("new");
        assert_eq!(polled(&mut tokens).as_deref(), Some("new"));
    }

    #[test]
    fn an_answer_with_no_request_is_dropped() {
        let mut tokens = ToolkitTokens::default();
        tokens.answered("tok");
        assert_eq!(polled(&mut tokens), None);
        request(&mut tokens);
        assert_eq!(
            polled(&mut tokens),
            None,
            "it did not wait for the next request"
        );
    }

    #[test]
    fn an_invalid_answer_is_dropped_and_still_answers_its_request() {
        let mut tokens = ToolkitTokens::default();
        request(&mut tokens);
        tokens.answered("a b");
        assert_eq!(polled(&mut tokens), None);
        request(&mut tokens);
        tokens.answered("good");
        assert_eq!(
            polled(&mut tokens).as_deref(),
            Some("good"),
            "the invalid answer used up its request"
        );
    }

    #[test]
    fn a_lost_answer_is_forgotten_when_its_asker_gives_up() {
        let mut tokens = ToolkitTokens::default();
        request(&mut tokens);
        tokens.forget();
        request(&mut tokens);
        tokens.answered("tok");
        assert_eq!(polled(&mut tokens).as_deref(), Some("tok"));
    }

    #[test]
    fn an_ask_is_unsent_until_the_pump_sends_it() {
        let mut tokens = ToolkitTokens::default();
        assert!(!tokens.unsent());
        request(&mut tokens);
        assert!(tokens.unsent());
        tokens.forget();
        assert!(!tokens.unsent());
    }
}
