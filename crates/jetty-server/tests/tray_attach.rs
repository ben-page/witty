//! What the server sends a tray attach, seen from the server's side (the tray's own tests script a fake server).
//! That the tray gets the Overview unasked and that `Detach` ends an observer's connection are checked in
//! `overview.rs`; this file adds what those leave open: a tray is never given a workspace, and it can `Sync`. On
//! scripted terminals.

#![allow(clippy::expect_used)]
mod common;

use common::{TestServer, attach, attach_with};
use jetty_protocol::{AttachTo, ClientMsg, ServerMsg};

#[test]
fn a_tray_attach_gets_the_overview_and_detach_hangs_up() {
    let (server, _spawner) = TestServer::scripted();
    // A window with a workspace, so there is one a wrongly attached tray could be handed.
    let (_window, _term) = attach(&server);

    let mut tray = attach_with(&server, AttachTo::Tray { launch_token: None });
    let view = tray.wait_overview(|v| v.workspaces.len() == 1);
    assert_eq!(view.workspaces.len(), 1, "it sees the window's workspace");

    // Detach is a goodbye: the server hangs up. `wait_eof` reads every message to the end of the stream and
    // `TestClient` records a `Workspace` whenever one arrives, so this holds for all that was sent.
    tray.send(&ClientMsg::Detach);
    tray.wait_eof();
    assert!(
        tray.workspace.is_none(),
        "the tray was attached to a workspace: {:?}",
        tray.workspace
    );
}

/// A tray, an observer with no workspace, gets `Synced` too, after what its earlier messages caused: the fresh
/// Overview it asked for.
#[test]
fn a_tray_connection_can_sync() {
    let (server, _spawner) = TestServer::scripted();
    let (_window, _term) = attach(&server);
    let mut tray = attach_with(&server, AttachTo::Tray { launch_token: None });
    tray.wait_overview(|v| v.workspaces.len() == 1);
    let before = tray.overviews;

    tray.send(&ClientMsg::SubscribeOverview { on: true });
    tray.send(&ClientMsg::Sync { id: 3 });
    tray.wait_for("the Synced", |_, m| {
        matches!(m, ServerMsg::Synced { id: 3 })
    });
    assert!(
        tray.overviews > before,
        "the Overview asked for before the Sync came first"
    );
}
