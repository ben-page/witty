//! The integration harness itself: the `Sync` barrier on `TestClient` and the scripted server.

#![allow(clippy::expect_used)]
mod common;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::time::Duration;

use common::{LIVENESS, TestServer, attach, attach_with, send_hello};
use witty_platform::set_read_timeout;
use witty_protocol::{AttachTo, ClientMsg, FrameReader, ServerMsg, write_msg};
use witty_server::{HANDSHAKE_TIMEOUT, Intervals};
use witty_term::ports::{
    AdoptSpec, PtyError, SpawnSpec, TerminalIo, TerminalSink, TerminalSpawner,
};

/// `limit` and a little more: what a loaded machine can take where production allows `limit`.
fn past(limit: Duration) -> Duration {
    limit + limit / 10
}

/// Starts terminals with `inner`, each later than production's limit on a start.
struct SlowStarts(Arc<dyn TerminalSpawner>);

impl TerminalSpawner for SlowStarts {
    fn spawn(
        &self,
        id: witty_core::TerminalId,
        spec: SpawnSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        std::thread::sleep(past(Intervals::default().start_wait));
        self.0.spawn(id, spec, sink)
    }

    fn adopt(
        &self,
        id: witty_core::TerminalId,
        spec: AdoptSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        self.0.adopt(id, spec, sink)
    }
}

/// A terminal a loaded machine starts later than production allows is still started, on every kind of test server: a
/// window gets its first one (#762), and a new tab (#729).
#[test]
fn a_start_slower_than_productions_limit_still_opens() {
    let slow = |cfg: &mut witty_server::ServerConfig| {
        cfg.spawner = Arc::new(SlowStarts(Arc::clone(&cfg.spawner)));
    };
    let servers = [
        TestServer::start_with_config(slow),
        TestServer::scripted_with(slow).0,
    ];
    let mut clients = servers.each_ref().map(TestServer::connect);
    for c in &mut clients {
        c.wait_workspace(|w| w.tabs.len() == 1);
        c.send(&ClientMsg::NewTab { cwd_from: None });
    }
    for c in &mut clients {
        c.wait_workspace(|w| w.tabs.len() == 2);
    }
}

/// A client a loaded machine holds up between its `Hello` and its `Attach` for longer than production allows still
/// gets its workspace, from every kind of test server.
#[test]
fn a_client_slower_than_productions_handshake_limit_still_attaches() {
    let (scripted, _spawner) = TestServer::scripted();
    let servers = [TestServer::start(), scripted];
    let clients = servers.each_ref().map(|server| {
        let stream = server.raw_stream();
        set_read_timeout(&stream, Some(LIVENESS)).expect("timeout");
        send_hello(&stream);
        let welcome = FrameReader::new(&stream).read_msg::<ServerMsg>();
        assert!(matches!(welcome, Ok(Some(ServerMsg::Welcome { .. }))));
        stream
    });
    // The scenario: the limit has passed when the server looks for the `Attach`.
    std::thread::sleep(past(HANDSHAKE_TIMEOUT));
    for stream in &clients {
        let attach = ClientMsg::Attach {
            to: AttachTo::Default,
            launch: None,
            env: Box::default(),
        };
        write_msg(&mut &*stream, &attach).expect("send Attach");
        let mut reader = FrameReader::new(stream);
        while !matches!(
            reader
                .read_msg::<ServerMsg>()
                .expect("read")
                .expect("connection closed before the first workspace"),
            ServerMsg::Workspace(_)
        ) {}
    }
}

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
    let mut tray = attach_with(&server, AttachTo::Tray { launch_token: None });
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
    let outcome = catch_unwind(AssertUnwindSafe(|| c.sync()));
    // It failed on the end of the stream, not at its `LIVENESS` deadline.
    let Err(panic) = outcome else {
        panic!("sync returned on a closed connection");
    };
    let why = panic
        .downcast_ref::<String>()
        .map_or_else(|| format!("{panic:?}"), Clone::clone);
    assert!(
        why.starts_with("connection closed while waiting"),
        "sync failed with {why:?}, not at the end of file"
    );
    assert!(c.eof);
}

#[test]
fn scripted_output_then_sync_covers_its_events() {
    let (server, spawner) = TestServer::scripted();
    let (mut c, t) = attach(&server);
    let script = spawner
        .terminal(witty_core::TerminalId::from(t))
        .expect("the window's terminal was spawned");
    script.output(b"\x1b]2;scripted title\x07");
    c.sync();
    let title = c.workspace.as_ref().map(|w| w.tabs[0].title.clone());
    assert_eq!(title.as_deref(), Some("scripted title"));
}
