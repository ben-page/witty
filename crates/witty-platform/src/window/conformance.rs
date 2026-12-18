//! Contracts for a window session and its two optional capabilities.

use raw_window_handle::{DisplayHandle, HasDisplayHandle};

use super::{Activator, TokenSource, WindowSession};
use crate::{ActivationToken, KeyMods};

/// Exercises an idle session before and after `check`, then closes it on its own display.
///
/// # Panics
///
/// If idle pumps fabricate input or the advertised capabilities differ from those expected.
pub fn window_session_conformance<S: WindowSession + ?Sized>(
    mut session: Box<S>,
    window: &dyn HasDisplayHandle,
    tokens: bool,
    activation: bool,
    check: impl FnOnce(&mut S),
) {
    let idle = |s: &mut S| {
        s.pump(window);
        let mut records = Vec::new();
        s.keys().drain(&mut records);
        assert_eq!(records, []);
        assert_eq!(
            s.keys().mods_now().unwrap_or(KeyMods::EMPTY),
            KeyMods::EMPTY
        );
        assert_eq!(s.tokens().is_some(), tokens);
        assert_eq!(s.activator().is_some(), activation);
    };
    idle(&mut session);
    check(&mut session);
    idle(&mut session);
    session.close(window);
}

/// The session must refuse a different display and still activate its own. The test display must
/// accept a token ending in `_TIME42`.
///
/// # Panics
///
/// On activation of the wrong display or rejection of the valid request.
pub fn activator_conformance<A: Activator + ?Sized>(
    activator: &mut A,
    window: &dyn HasDisplayHandle,
) {
    let Some(token) = ActivationToken::new("test_TIME42") else {
        panic!("the conformance token must be valid");
    };
    assert!(
        activator
            .activate(&DisplayHandle::windows(), &token)
            .is_err()
    );
    let result = activator.activate(window, &token);
    assert!(result.is_ok(), "the adopted display: {result:?}");
}

/// `deliver` makes the answer to request N available as `tok-N`. It also delivers any superseded
/// answers the backend can still receive. Each source starts with no requests or answers.
///
/// # Panics
///
/// If an answer is early, stale, missing, or can be taken twice.
pub fn token_source_conformance<T: TokenSource + ?Sized>(
    source: &mut T,
    window: &dyn HasDisplayHandle,
    mut deliver: impl FnMut(&mut T, u32),
) {
    let take = |s: &mut T| s.poll_token(window).map(|t| t.as_str().to_owned());
    assert_eq!(take(source), None);
    source.request_token(window);
    assert_eq!(take(source), None);
    deliver(source, 1);
    assert_eq!(take(source).as_deref(), Some("tok-1"));
    assert_eq!(take(source), None);

    // Replace an answer already delivered but not taken.
    source.request_token(window);
    deliver(source, 2);
    source.request_token(window);
    assert_eq!(take(source), None);
    deliver(source, 3);
    assert_eq!(take(source).as_deref(), Some("tok-3"));

    // Replace a request still in flight.
    source.request_token(window);
    source.request_token(window);
    assert_eq!(take(source), None);
    deliver(source, 5);
    assert_eq!(take(source).as_deref(), Some("tok-5"));
    assert_eq!(take(source), None);
}
