//! Promote Pane to Tab: a pane leaves its split for a new tab after its own,
//! still running, and only a window's own workspace's panes can be promoted.
//! On scripted terminals.

#![allow(clippy::expect_used)]
mod common;

use common::{TestServer, active_terms, attach, leaves, print_and_wait, type_reaches};
use jetty_protocol::{ClientMsg, SplitDir, TerminalId};

#[test]
fn promote_pane_makes_a_tab_and_keeps_it_running() {
    let (server, spawner) = TestServer::scripted();
    let (mut c, first) = attach(&server);
    c.send(&ClientMsg::Split {
        term: TerminalId::from(first),
        dir: SplitDir::Right,
    });
    let split = c.wait_workspace(|w| leaves(&w.tabs[0]).len() == 2);
    let b = leaves(&split.tabs[0])
        .into_iter()
        .find(|t| *t != first)
        .expect("the new pane");

    c.send(&ClientMsg::PromotePane {
        term: TerminalId::from(b),
    });
    let ws = c.wait_workspace(|w| w.tabs.len() == 2);
    assert_eq!(
        active_terms(&ws),
        vec![b],
        "the promoted pane's tab is active"
    );
    assert_eq!(leaves(&ws.tabs[0]), vec![first]);

    // Still running: input reaches its program, and its output is shown.
    type_reaches(&mut c, &spawner, b, "echo still\n");
    print_and_wait(&mut c, &spawner, b, "still-42");
    assert!(
        c.closed.as_ref().is_none_or(Vec::is_empty),
        "promoting is not closing: {:?}",
        c.closed
    );
}

#[test]
fn promote_pane_ignores_another_workspaces_terminal() {
    let (server, _spawner) = TestServer::scripted();
    let (mut one, first) = attach(&server);
    one.send(&ClientMsg::Split {
        term: TerminalId::from(first),
        dir: SplitDir::Right,
    });
    let split = one.wait_workspace(|w| leaves(&w.tabs[0]).len() == 2);
    let pane = leaves(&split.tabs[0])
        .into_iter()
        .find(|t| *t != first)
        .expect("the new pane");

    let (mut two, _) = attach(&server);
    assert_ne!(
        one.workspace.as_ref().map(|w| w.id),
        two.workspace.as_ref().map(|w| w.id)
    );
    two.send(&ClientMsg::PromotePane {
        term: TerminalId::from(pane),
    });
    // Once two's `Sync` is answered its PromotePane was handled, and a view
    // it changed was queued for one before one's own `Synced`.
    two.sync();
    one.sync();

    let view = one.workspace.as_ref().expect("view");
    assert_eq!(view.tabs.len(), 1, "no new tab");
    assert_eq!(leaves(&view.tabs[0]).len(), 2, "both panes stay split");
}
