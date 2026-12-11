//! The integration harness itself: the `Sync` barrier on `TestClient` and the scripted server.

#![allow(clippy::expect_used)]
mod common;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Instant;

use common::{LIVENESS, TestServer, attach, attach_with};
use jetty_protocol::{AttachTo, ClientMsg};

#[test]
fn sync_returns_after_everything_sent_before_it_was_handled() {
    let server = TestServer::start();
    let (mut c, _) = attach(&server);
    for _ in 0..3 {
        c.send(&ClientMsg::NewTab { cwd_from: None });
    }
    c.sync();
    // No wait: the view `sync` read already shows every tab.
    let tabs = c.workspace.as_ref().map(|w| w.tabs.len());
    assert_eq!(tabs, Some(4));
}

#[test]
fn sync_works_for_an_empty_window_and_the_tray() {
    let server = TestServer::start();
    let mut empty = attach_with(&server, AttachTo::Overview);
    empty.sync();
    let mut tray = attach_with(&server, AttachTo::Tray);
    tray.sync();
    // A second one on each: the id is fresh every time.
    empty.sync();
    tray.sync();
}

const OLDER: u64 = 9000;

#[test]
fn an_older_synced_is_not_taken_for_a_newer_sync() {
    let server = TestServer::start();
    let (mut c, _) = attach(&server);
    c.send(&ClientMsg::Sync { id: OLDER });
    c.sync();
    // `sync` read past the older `Synced` to its own, so the newer one was the last read.
    assert_eq!(c.synced.len(), 2, "{:?}", c.synced);
    assert_eq!(c.synced[0], OLDER);
    assert_ne!(c.synced[1], OLDER);
}

#[test]
fn sync_fails_at_once_when_the_server_closes() {
    let (server, shutdown) = TestServer::start_with_shutdown();
    let (mut c, _) = attach(&server);
    shutdown.send(()).expect("shutdown");
    let started = Instant::now();
    let outcome = catch_unwind(AssertUnwindSafe(|| c.sync()));
    assert!(outcome.is_err(), "sync returned on a closed connection");
    assert!(
        started.elapsed() < LIVENESS / 2,
        "sync waited {:?}, not for the end of file",
        started.elapsed()
    );
    assert!(c.eof);
}

#[test]
fn scripted_output_then_sync_covers_its_events() {
    let (server, spawner) = TestServer::scripted();
    let (mut c, t) = attach(&server);
    let script = spawner
        .terminal(jetty_core::TerminalId::from(t))
        .expect("the window's terminal was spawned");
    script.output(b"\x1b]2;scripted title\x07");
    c.sync();
    let title = c.workspace.as_ref().map(|w| w.tabs[0].title.clone());
    assert_eq!(title.as_deref(), Some("scripted title"));
}
