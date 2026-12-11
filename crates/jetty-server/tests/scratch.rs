//! The scratch terminal: a window's drop-down terminal, started by a toggle,
//! pushed only while shown, kept across detach, and promoted to a tab. On
//! scripted terminals.

#![allow(clippy::expect_used)]
mod common;

use common::{
    TestClient, TestServer, active_terms, attach, canonical_tempdir, print_and_wait, scratch_of,
    script, type_reaches,
};
use jetty_protocol::{ClientMsg, TerminalId};
use jetty_pty::testing::ScriptedSpawner;

/// A client whose first terminal sits in a temp dir (as the OS reports it),
/// and that dir.
fn attach_in_tempdir(
    server: &TestServer,
    spawner: &ScriptedSpawner,
) -> (TestClient, u64, tempfile::TempDir, String) {
    let (mut c, t) = attach(server);
    let (d, dir) = canonical_tempdir();
    let name = dir.rsplit('/').next().expect("folder name").to_owned();
    script(spawner, t).set_cwd(Some(dir.clone()));
    c.wait_workspace(|w| w.tabs[0].title == name);
    (c, t, d, dir)
}

/// Toggles the scratch terminal and returns its id once the view has it.
fn toggle_and_get(c: &mut TestClient) -> u64 {
    c.send(&ClientMsg::ToggleScratch);
    let ws = c.wait_workspace(|w| w.scratch.is_some());
    scratch_of(&ws).expect("scratch").0
}

#[test]
fn toggle_scratch_starts_it_in_the_focused_terminals_folder() {
    let (server, spawner) = TestServer::scripted();
    let (mut c, _t, _d, dir) = attach_in_tempdir(&server, &spawner);
    c.send(&ClientMsg::ToggleScratch);
    let ws = c.wait_workspace(|w| w.scratch.is_some());
    let (s, shown) = scratch_of(&ws).expect("scratch");
    assert!(shown);
    let started_in = spawner
        .specs()
        .into_iter()
        .rev()
        .find(|(id, _)| id.get() == s)
        .and_then(|(_, spec)| spec.cwd);
    assert_eq!(started_in.as_deref(), Some(dir.as_str()));
}

/// Whether the hidden scratch is pushed is checked behind a print in the
/// window's own terminal: a session pushes its terminals in the order they
/// changed, so an update of the scratch, had it been due, would come first.
#[test]
fn scratch_is_pushed_only_while_shown() {
    let (server, spawner) = TestServer::scripted();
    let (mut c, t) = attach(&server);
    let s = toggle_and_get(&mut c);
    print_and_wait(&mut c, &spawner, s, "shown-42");

    c.send(&ClientMsg::ToggleScratch);
    c.wait_workspace(|w| scratch_of(w) == Some((s, false)));
    print_and_wait(&mut c, &spawner, t, "hidden-now");
    let before = c.updates.get(&s).copied().unwrap_or(0);
    script(&spawner, s).output(b"\r\nhidden-42");
    print_and_wait(&mut c, &spawner, t, " after-hidden");
    assert_eq!(
        c.updates.get(&s).copied().unwrap_or(0),
        before,
        "a hidden scratch was pushed"
    );

    c.send(&ClientMsg::ToggleScratch);
    c.wait_update(s, |u| u.full);
    c.wait_screen(s, "hidden-42");
}

#[test]
fn hidden_scratch_keeps_running_across_detach() {
    let (server, spawner) = TestServer::scripted();
    let (mut c, _t) = attach(&server);
    let s = toggle_and_get(&mut c);
    print_and_wait(&mut c, &spawner, s, "before-42");
    c.send(&ClientMsg::Detach);
    c.wait_eof();

    let mut c2 = server.connect();
    let ws = c2.wait_workspace(|w| !w.tabs.is_empty());
    assert_eq!(scratch_of(&ws), Some((s, false)));
    c2.send(&ClientMsg::ToggleScratch);
    c2.wait_workspace(|w| scratch_of(w) == Some((s, true)));
    c2.wait_screen(s, "before-42");
}

#[test]
fn promote_scratch_makes_it_a_tab_and_next_toggle_starts_fresh() {
    let (server, _spawner) = TestServer::scripted();
    let (mut c, _t) = attach(&server);
    let s = toggle_and_get(&mut c);
    c.send(&ClientMsg::PromoteScratch);
    let ws = c.wait_workspace(|w| w.scratch.is_none() && w.tabs.len() == 2);
    assert_eq!(active_terms(&ws), vec![s], "the scratch is the active tab");

    let s2 = toggle_and_get(&mut c);
    assert_ne!(s2, s, "a fresh scratch terminal");
}

#[test]
fn scratch_exit_clears_it_from_the_view() {
    let (server, spawner) = TestServer::scripted();
    let (mut c, t) = attach(&server);
    let s = toggle_and_get(&mut c);
    script(&spawner, s).exit(Some(0));
    let ws = c.wait_workspace(|w| w.scratch.is_none());
    assert!(!c.window_closed && !c.eof, "the window stays open");
    assert_eq!(active_terms(&ws), vec![t]);
}

#[test]
fn scratch_terminal_is_owned_by_its_window_only() {
    let (server, spawner) = TestServer::scripted();
    let (mut c, _t) = attach(&server);
    let s = toggle_and_get(&mut c);

    let (mut other, own) = attach(&server);
    other.send(&ClientMsg::Text {
        term: TerminalId::from(s),
        text: common::typed("echo intruder-$((40+2))\n"),
    });
    // Handled before the intruder's `Synced`.
    type_reaches(&mut other, &spawner, own, "echo intruder-own-$((40+2))\n");
    // Only the owner's input reaches the scratch terminal.
    type_reaches(&mut c, &spawner, s, "echo owner-$((40+2))\n");
}
