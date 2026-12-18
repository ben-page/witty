//! Session contracts with and without activation on the private display in `fixture`.

mod fixture;

use super::*;
use crate::conformance::{
    activator_conformance, token_source_conformance, window_session_conformance,
};
use fixture::with_display;

#[test]
fn session_with_activation() {
    let seen = with_display(true, |window| {
        let session = WaylandSession::new(window).unwrap().unwrap();
        window_session_conformance(Box::new(session), window, true, true, |s| {
            activator_conformance(s.activator().unwrap(), window);
            token_source_conformance(s, window, |source, _| {
                // A foreign display cannot replace the request, pump our queue or take its answer.
                let other = DisplayHandle::web();
                source.request_token(&other);
                window.read_events();
                source.pump(&other);
                assert!(source.poll_token(window).is_none());
                source.pump(window);
                assert!(source.poll_token(&other).is_none());
            });
        });
    });
    assert_eq!(seen.activations, ["test_TIME42"]);
    assert_eq!(seen.requests, 5);
    assert!(
        seen.closed,
        "activation is released before the window closes"
    );
}

#[test]
fn session_without_activation() {
    let seen = with_display(false, |window| {
        let session = WaylandSession::new(window).unwrap().unwrap();
        window_session_conformance(Box::new(session), window, false, false, |_| {});
    });
    assert_eq!(seen.activations, Vec::<String>::new());
    assert_eq!(seen.requests, 0);
}
