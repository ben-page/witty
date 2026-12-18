//! A server takes over the terminals a crashed server left with the keeper (ADR-0037, fallback step 3,
//! "Processes only"): each in the place the last saved layout gives its id, the rest in a workspace named
//! "Recovered", none registered again, each closed in the keeper when it ends. A fake keeper hands out orphans
//! with stand-in descriptors, on scripted terminals.
#![allow(clippy::expect_used)]

#[path = "../common/mod.rs"]
mod common;
mod support;

use std::sync::Arc;

use common::{attach_with, leaves, poll_until, script};
use support::{
    Call, PanicOnSpawn, calls, held_of, layout, orphans, saved_held, saved_ids, start,
    start_ending, start_on, start_partial, start_partial_with_events,
};
use witty_core::{LayoutStore, SavedPane, TerminalId as CoreTerminalId};
use witty_persist::JsonLayoutStore;
use witty_protocol::{AttachTo, ClientMsg, TerminalId};
use witty_pty::testing::ScriptedSpawner;
use witty_server::ServerError;

#[test]
fn orphans_are_taken_over_in_their_saved_places_and_the_rest_recovered() {
    let state = tempfile::tempdir().expect("state dir");
    JsonLayoutStore::new(state.path())
        .save(&layout())
        .expect("save");
    let spawner = ScriptedSpawner::new();
    let (server, log, _exits) = start(state.path(), &spawner, &[5, 9]);

    // A plain attach shows the saved workspace: terminal 5 in its place, a fresh shell where 6 was.
    let mut c = server.connect();
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    assert_eq!(ws.name.as_str(), "work");
    let panes = leaves(&ws.tabs[0]);
    assert_eq!(panes[0], 5, "taken over in place, under its own id");
    assert_eq!(panes[1], 6, "a fresh shell, under its saved id");
    let five = ws
        .terminals
        .iter()
        .find(|t| t.id == TerminalId::from(5))
        .expect("terminal 5's view");
    assert!(five.held_command.is_none(), "its program still runs");
    assert_eq!(spawner.adopted(), [5, 9].map(CoreTerminalId::from));
    assert_eq!(spawner.specs().len(), 1, "one shell started, for 6's place");

    // Its output reaches the window.
    script(&spawner, 5).output(b"still here");
    c.wait_screen(5, "still here");

    // The one no leaf names is in "Recovered", detached.
    c.wait_until("the workspace list", |c| {
        c.workspaces.as_ref().is_some_and(|l| l.len() == 2)
    });
    let recovered = c
        .workspaces
        .as_ref()
        .and_then(|l| l.iter().find(|w| w.name.as_str() == "Recovered").cloned())
        .expect("a Recovered workspace");
    assert!(!recovered.shown);
    let mut other = attach_with(&server, AttachTo::Workspace(recovered.id));
    let ws = other.wait_workspace(|w| !w.tabs.is_empty());
    let tabs: Vec<Vec<u64>> = ws.tabs.iter().map(leaves).collect();
    assert_eq!(tabs, [vec![9]]);

    // Asked once, and nothing taken over is registered again (the keeper moved them to this server).
    let log = calls(&log);
    assert_eq!(log.iter().filter(|c| **c == Call::TakeOrphans).count(), 1);
    assert!(
        !log.iter().any(|c| matches!(c, Call::Register(_))),
        "{log:?}"
    );
}

/// The keeper's list is not whole (its answer came late): the fresh shell in 6's place gets a new id, so 6 stays free
/// for an orphan that is still to come (#438). The orphan that did come is in its place.
#[test]
fn an_incomplete_orphan_list_leaves_saved_ids_free() {
    let state = tempfile::tempdir().expect("state dir");
    JsonLayoutStore::new(state.path())
        .save(&layout())
        .expect("save");
    let spawner = ScriptedSpawner::new();
    let (server, _log, _exits) = start_partial(state.path(), &spawner, &[5]);
    let mut c = server.connect();
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    let panes = leaves(&ws.tabs[0]);
    assert_eq!(panes[0], 5, "taken over in place");
    assert_ne!(panes[1], 6, "a fresh shell, under a new id: {panes:?}");
    assert_eq!(spawner.specs().len(), 1, "one shell started, for 6's place");
}

/// An orphan the keeper hands over after the take (its list was not whole, #438) is taken over by the running server
/// into "Recovered", not closed: its id stayed free, and its output reaches a window on that workspace.
#[test]
fn a_late_orphan_is_taken_over_into_recovered() {
    let state = tempfile::tempdir().expect("state dir");
    JsonLayoutStore::new(state.path())
        .save(&layout())
        .expect("save");
    let spawner = ScriptedSpawner::new();
    let (server, log, _exits, events) = start_partial_with_events(state.path(), &spawner, &[5]);
    let mut c = server.connect();
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    assert_eq!(ws.name.as_str(), "work");

    let (mut late, _late_exits) = orphans(&[6]);
    events.late_orphan(late.remove(0));

    c.wait_until("Recovered in the workspace list", |c| {
        c.workspaces
            .as_ref()
            .is_some_and(|l| l.iter().any(|w| w.name.as_str() == "Recovered"))
    });
    let recovered = c
        .workspaces
        .as_ref()
        .and_then(|l| l.iter().find(|w| w.name.as_str() == "Recovered").cloned())
        .expect("a Recovered workspace");
    let mut other = attach_with(&server, AttachTo::Workspace(recovered.id));
    let ws = other.wait_workspace(|w| !w.tabs.is_empty());
    let tabs: Vec<Vec<u64>> = ws.tabs.iter().map(leaves).collect();
    assert_eq!(tabs, [vec![6]]);
    assert_eq!(spawner.adopted(), [5, 6].map(CoreTerminalId::from));
    let log = calls(&log);
    assert!(!log.contains(&Call::Close(6)), "{log:?}");

    // Its output reaches the window on Recovered.
    script(&spawner, 6).output(b"came late");
    other.wait_screen(6, "came late");
}

#[test]
fn a_terminal_taken_over_is_closed_in_the_keeper_however_it_ends() {
    let state = tempfile::tempdir().expect("state dir");
    JsonLayoutStore::new(state.path())
        .save(&layout())
        .expect("save");
    let spawner = ScriptedSpawner::new();
    let (server, log, exits) = start(state.path(), &spawner, &[5, 9]);
    let mut c = server.connect();
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    let fresh = leaves(&ws.tabs[0])[1];

    // Closed by the user: closed in the keeper, then killed.
    c.send(&ClientMsg::CloseTerminal {
        term: TerminalId::from(5),
    });
    poll_until("5 closed in the keeper", || {
        calls(&log).contains(&Call::Close(5))
    });
    assert_eq!(script(&spawner, 5).kills(), 1);

    // Its program exits by itself, with the code the keeper reports: closed in the keeper once.
    exits[1].send(Some(3)).expect("send");
    poll_until("9 closed in the keeper", || {
        calls(&log).contains(&Call::Close(9))
    });
    let log = calls(&log);
    for t in [5, 9] {
        assert_eq!(
            log.iter().filter(|c| **c == Call::Close(t)).count(),
            1,
            "{log:?}"
        );
    }
    assert!(!log.contains(&Call::Close(fresh)), "{log:?}");
}

#[test]
fn a_spawn_recorder_forwards_adoption_without_starting_a_shell() {
    let state = tempfile::tempdir().expect("state dir");
    let spawner = ScriptedSpawner::new();
    let (tx, starts) = crossbeam_channel::unbounded();
    let recorder = common::RecordingSpawner::wrapping(spawner.clone(), tx);
    let (server, log, _exits) = start_on(state.path(), Arc::new(recorder), &[5]);
    let (mut c, terminal) = common::attach(&server);
    c.sync();

    let log = calls(&log);
    assert!(!log.contains(&Call::Close(5)), "{log:?}");
    assert_eq!(spawner.adopted(), [CoreTerminalId::from(5)]);
    assert_eq!(terminal, 5);
    assert!(starts.is_empty());
    script(&spawner, 5).output(b"still here");
    c.wait_screen(5, "still here");
}

#[test]
fn an_orphan_that_cannot_be_taken_over_is_closed_in_the_keeper() {
    let state = tempfile::tempdir().expect("state dir");
    JsonLayoutStore::new(state.path())
        .save(&layout())
        .expect("save");
    let spawner = ScriptedSpawner::new();
    spawner.refuse_adoption(CoreTerminalId::from(5));
    let (server, log, _exits) = start(state.path(), &spawner, &[5]);
    let mut c = server.connect();
    // Its leaf is gone; the fresh shell in 6's place stays.
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    assert_eq!(ws.name.as_str(), "work");
    assert_eq!(leaves(&ws.tabs[0]).len(), 1);
    assert!(!leaves(&ws.tabs[0]).contains(&5));
    // So its program gets its hangup, rather than running unseen.
    assert!(calls(&log).contains(&Call::Close(5)));
}

#[test]
fn without_a_saved_layout_every_orphan_is_recovered() {
    let state = tempfile::tempdir().expect("state dir");
    let spawner = ScriptedSpawner::new();
    let (server, _log, _exits) = start(state.path(), &spawner, &[3, 4]);
    let mut c = server.connect();
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    assert_eq!(ws.name.as_str(), "Recovered");
    let tabs: Vec<Vec<u64>> = ws.tabs.iter().map(leaves).collect();
    assert_eq!(tabs, [vec![3], vec![4]]);
    assert!(spawner.specs().is_empty(), "no shell started");
}

/// A tab made just before a crash is saved in the turn that made it (#444): the next server takes its terminal over
/// in its place, not in "Recovered". The crash is a panic in the router no terminal is blamed for (a spawn), with a
/// keeper that keeps the terminals: the server leaves them to it and saves nothing more.
#[test]
fn a_tab_made_just_before_a_crash_is_taken_over_in_its_place() {
    let state = tempfile::tempdir().expect("state dir");
    let first = Arc::new(PanicOnSpawn::default());
    let (mut server, _log, _exits) = start_on(state.path(), Arc::clone(&first) as _, &[]);
    let mut c = server.connect();
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    let shell = leaves(&ws.tabs[0]);
    c.send(&ClientMsg::NewTab { cwd_from: None });
    let ws = c.wait_workspace(|w| w.tabs.len() == 2);
    let tabs: Vec<Vec<u64>> = ws.tabs.iter().map(leaves).collect();
    let made = tabs[1].clone();

    // The next tab's spawn panics.
    first.arm();
    c.send(&ClientMsg::NewTab { cwd_from: None });
    assert!(
        matches!(
            server.wait_result(),
            Err(ServerError::TerminalsLeftToKeeper)
        ),
        "left to the keeper"
    );
    let ids: Vec<u64> = tabs.concat();
    let saved = JsonLayoutStore::new(state.path()).load().expect("load");
    assert!(
        saved_ids(&saved).iter().all(|t| ids.contains(t)),
        "saved after the panic: {saved:?}"
    );

    // The next server, the keeper handing it the first server's terminals.
    let spawner = ScriptedSpawner::new();
    let (server, _log, _exits) = start(state.path(), &spawner, &ids);
    let mut c = server.connect();
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    let placed: Vec<Vec<u64>> = ws.tabs.iter().map(leaves).collect();
    assert_ne!(ws.name.as_str(), "Recovered");
    assert_eq!(placed, [shell, made], "each in its place");
    assert!(spawner.specs().is_empty(), "no shell started");
    c.wait_until("the workspace list", |c| c.workspaces.is_some());
    let names: Vec<String> = c
        .workspaces
        .iter()
        .flatten()
        .map(|w| w.name.as_str().to_owned())
        .collect();
    assert!(!names.iter().any(|n| n == "Recovered"), "{names:?}");
}

/// A restored shell holding a command (6, which ran `htop`) whose server then crashes, taken over by the next server
/// as an orphan: the command is offered again (#576). The restore saved the layouts, 6's command held; a
/// terminal taken over keeps a command still held for it.
#[test]
fn a_held_command_after_a_second_crash() {
    let state = tempfile::tempdir().expect("state dir");
    JsonLayoutStore::new(state.path())
        .save(&layout())
        .expect("save");
    // The first server restores the layout: 6 is a fresh shell holding `htop`, and the restore is saved.
    let crashed = {
        let spawner = ScriptedSpawner::new();
        let (mut server, _log, _exits) = start(state.path(), &spawner, &[5]);
        let mut c = server.connect();
        let ws = c.wait_workspace(|w| !w.tabs.is_empty());
        assert_eq!(held_of(&ws, 6).as_deref(), Some("htop"));
        let store = JsonLayoutStore::new(state.path());
        let mut saved = None;
        poll_until("the restore saved, 6's command held", || {
            let l = store.load().expect("load");
            let held = saved_held(&l, 6).as_deref() == Some("htop");
            saved = held.then_some(l);
            held
        });
        server.stop();
        server.wait_exit();
        saved.expect("polled")
    };
    // The file as the crash left it.
    JsonLayoutStore::new(state.path())
        .save(&crashed)
        .expect("save");
    // The second server takes that shell over as an orphan.
    let spawner = ScriptedSpawner::new();
    let (server, _log, _exits) = start(state.path(), &spawner, &[5, 6]);
    let mut c = server.connect();
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    assert_eq!(leaves(&ws.tabs[0]), [5, 6], "both taken over in place");
    assert_eq!(spawner.adopted(), [5, 6].map(CoreTerminalId::from));
    assert_eq!(held_of(&ws, 6).as_deref(), Some("htop"), "offered again");
    // 5 was taken over the first time: its leaf carries only the command it was launched with, which still runs.
    assert_eq!(held_of(&ws, 5), None);
}

/// A terminal whose program ended after its server crashed, before this server took over (#439): the keeper reports
/// it ended, with its code, and the restore records it as closed. Its saved leaf (6, whose shell was running `make`)
/// is in no workspace, its command is offered nowhere, and no shell starts in its place; 5 is taken over in place.
#[test]
fn a_terminal_that_ended_during_the_restart_is_recorded_not_offered() {
    let state = tempfile::tempdir().expect("state dir");
    let mut saved = layout();
    let SavedPane::Split { b, .. } = saved.workspaces[0].tabs[0].tree_mut().unwrap() else {
        panic!("the layout's tab is a split");
    };
    let SavedPane::Leaf(six) = b.as_mut() else {
        panic!("6 is a leaf");
    };
    six.running = Some("make".into());
    JsonLayoutStore::new(state.path())
        .save(&saved)
        .expect("save");
    let spawner = ScriptedSpawner::new();
    let (server, _log, _exits) = start_ending(state.path(), &spawner, &[5], &[(6, Some(3))]);

    let mut c = server.connect();
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    assert_eq!(ws.name.as_str(), "work");
    let tabs: Vec<Vec<u64>> = ws.tabs.iter().map(leaves).collect();
    assert_eq!(tabs, [vec![5]], "6 is gone from its tab");
    assert_eq!(held_of(&ws, 5), None);
    assert!(
        ws.terminals.iter().all(|t| t.held_command.is_none()),
        "a command is offered: {:?}",
        ws.terminals
    );
    assert_eq!(spawner.adopted(), [CoreTerminalId::from(5)]);
    assert!(spawner.specs().is_empty(), "a shell started in 6's place");

    // No other workspace holds 6 (no "Recovered").
    c.wait_until("the workspace list", |c| c.workspaces.is_some());
    let names: Vec<String> = c
        .workspaces
        .iter()
        .flatten()
        .map(|w| w.name.as_str().to_owned())
        .collect();
    assert_eq!(names, ["work"]);
}

#[test]
fn recording_spawner_terminal_contract() {
    let scripts = ScriptedSpawner::new();
    let (tx, _calls) = crossbeam_channel::unbounded();
    let spawner = common::RecordingSpawner::wrapping(scripts.clone(), tx);
    witty_pty::testing::conformance::spawner(&spawner, Some(&scripts));
}
