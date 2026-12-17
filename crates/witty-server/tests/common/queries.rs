//! Query tests on a scripted terminal and over the server's link protocol.

use std::sync::Arc;

use witty_protocol::{ClientMsg, LinkTargetView, LinkView, Pos, TerminalId};
use witty_pty::testing::ScriptedSpawner;
use witty_server::ServerConfig;

use super::{TestClient, TestServer, script};

/// A server on scripted terminals keeping 1000 lines of scrollback, configured by `tweak`.
pub fn server_with(tweak: impl FnOnce(&mut ServerConfig)) -> (TestServer, Arc<ScriptedSpawner>) {
    TestServer::scripted_with(|cfg| {
        cfg.settings.emulator.scrollback = 1000;
        tweak(cfg);
    })
}

/// A server on scripted terminals keeping 1000 lines of scrollback.
pub fn server() -> (TestServer, Arc<ScriptedSpawner>) {
    server_with(|_| {})
}

/// Waits for a row that reads exactly `text` and returns its index.
pub fn wait_row(c: &mut TestClient, t: u64, text: &str) -> usize {
    c.wait_until(text, |c| row_of(c, t, text).is_some());
    row_of(c, t, text).expect("the row")
}

pub fn row_of(c: &TestClient, t: u64, text: &str) -> Option<usize> {
    c.screen_rows(t).iter().position(|r| r.trim_end() == text)
}

/// Prints `text` in scripted terminal `t` and waits for a row that reads exactly `done`.
pub fn print(c: &mut TestClient, spawner: &ScriptedSpawner, t: u64, text: &str, done: &str) {
    script(spawner, t).output(text.as_bytes());
    wait_row(c, t, done);
}

/// Asks for the link at `at` and returns the one answer to `request`.
pub fn link_at(c: &mut TestClient, t: u64, request: u32, at: Pos) -> Option<LinkView> {
    c.send(&ClientMsg::LinkAt {
        term: TerminalId::from(t),
        request,
        at,
    });
    c.wait_until("a link answer", |c| {
        c.links.iter().any(|(r, _)| *r == request)
    });
    let answers: Vec<_> = c.links.iter().filter(|(r, _)| *r == request).collect();
    assert_eq!(answers.len(), 1, "exactly one answer");
    answers[0].1.clone()
}

/// The target of the link at `at`, if any.
pub fn target_at(c: &mut TestClient, t: u64, request: u32, at: Pos) -> Option<LinkTargetView> {
    link_at(c, t, request, at).map(|l| l.target)
}
