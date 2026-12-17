//! The tap against fake servers that never answer: no call on the window's thread may wait, one helper runs at a time,
//! and it ends by its deadline.

use std::time::Duration;

use super::*;
use crate::x11::X_DEADLINE;
use crate::x11::fake_server::{Answer, FakeServer, MARGIN, bounded, bounded_for};

#[test]
fn a_hung_server_never_holds_the_window_thread() {
    for answer in [Answer::Nothing, Answer::SetupOnly] {
        let server = FakeServer::start(answer);
        let target = server.target();
        let (took, _) = bounded(move || {
            let start = Instant::now();
            let mut tap = X11KeyTap::new(target, WINDOW);
            for _ in 0..10 {
                tap.pump(Instant::now());
            }
            drop(tap);
            Ok(start.elapsed())
        });
        let took = took.expect("no error");
        assert!(
            took < X_DEADLINE / 2,
            "new, ten pumps and the drop took {took:?}"
        );
        // Not joined: the helper thread ends by its own deadline, later.
        drop(server);
    }
}

#[test]
fn one_helper_runs_at_a_time_and_ends_by_its_deadline() {
    let deadline = Duration::from_millis(300);
    let server = FakeServer::start_each(vec![Answer::Nothing, Answer::Nothing]);
    let target = server.target();
    let (result, _) = bounded(move || {
        let mut tap = X11KeyTap::idle(target, WINDOW, deadline);
        let t0 = Instant::now();
        let mut now = t0;
        // Pumps for less than the deadline, each a backoff's maximum later on its clock: only the running helper
        // holds a second one back.
        while t0.elapsed() < deadline / 2 {
            now += Duration::from_secs(3600);
            tap.pump(now);
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    });
    result.expect("no error");
    let (seen, took) = bounded_for(1, move || Ok(server.join_seen()));
    let seen = seen.expect("the server's record");
    assert_eq!(seen.connections, 1, "connections");
    assert!(took < deadline + MARGIN, "the helper ended after {took:?}");
}

#[test]
fn a_helper_against_a_hung_server_fails_by_its_deadline() {
    for answer in [Answer::Nothing, Answer::SetupOnly] {
        let server = FakeServer::start(answer);
        let target = server.target();
        let deadline = Duration::from_millis(300);
        let (result, took) = bounded(move || {
            helper::connect(&target, WINDOW, Instant::now() + deadline)
                .map(drop)
                .map_err(|f| f.error)
        });
        assert!(result.is_err(), "a connection from a hung server");
        assert!(took >= deadline, "gave up after {took:?}");
        server.join();
    }
}
