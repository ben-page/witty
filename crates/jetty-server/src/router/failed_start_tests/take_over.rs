//! The same for a terminal a crashed server left with the keeper that cannot be taken over at start: its program is
//! closed in the keeper, and its saved session goes to Recently closed (ADR-0037).

use std::sync::Arc;

use jetty_core::{SavedLayout, SavedTerminal, TerminalId};
use jetty_pty::testing::ScriptedSpawner;

use super::restore::{assert_whole, folders, saved, workspace};
use super::{Disk, GONE, Saves, config_on, turn};
use crate::router::test_support::{KeeperCalls, orphan_keeper, router_of};
use crate::router::{Router, Wake};

/// A router on `disk` whose keeper hands over the terminals `orphans`, of which `refused` cannot be taken over; run
/// through the restore and the turn after it.
fn restored_on(disk: Disk, orphans: &[u64], refused: &[u64]) -> (Router, Saves, KeeperCalls) {
    let (mut cfg, saves) = config_on(disk);
    let spawner = ScriptedSpawner::new();
    for id in refused {
        spawner.refuse_adoption(TerminalId::from(*id));
    }
    cfg.spawner = Arc::clone(&spawner) as _;
    let calls = orphan_keeper(&mut cfg, orphans);
    let mut r = router_of(cfg);
    r.take_orphans();
    r.restore_layouts();
    turn(&mut r, Wake::Timeout);
    (r, saves, calls)
}

/// [`saved`], as terminal `id`.
fn saved_as(id: u64, title: &str, cwd: &str) -> SavedTerminal {
    SavedTerminal {
        id: Some(TerminalId::from(id)),
        ..saved(title, cwd)
    }
}

/// The session is recorded once, whole, and the layouts saved in the same turn no longer name the terminal, so a
/// server started from what was saved records nothing more. The same when nothing else is saved, so no terminal taken
/// over asks for that save.
#[test]
fn a_terminal_that_cannot_be_taken_over_keeps_its_session_once() {
    for kept in [&["/w"][..], &[]] {
        let mut workspaces = vec![workspace("lost", vec![saved_as(5, "a", GONE)], None)];
        workspaces.extend(
            kept.iter()
                .map(|cwd| workspace("kept", vec![saved_as(6, "b", cwd)], None)),
        );
        let disk = Disk {
            sessions: Vec::new(),
            layout: SavedLayout { workspaces },
        };
        let orphans = &[5, 6][..=kept.len()];

        let (mut r, saves, calls) = restored_on(disk.clone(), orphans, &[5]);
        assert_whole(r.model.recently_closed(), &["a"], r.now.unix);
        assert_eq!(calls.closes(TerminalId::from(5)), 1, "closed in the keeper");
        assert_eq!(r.terminals.len(), kept.len(), "terminals running");
        let disk = saves.applied_to(disk, &mut r);
        let kept: Vec<_> = kept.iter().map(|c| Some((*c).to_owned())).collect();
        assert_eq!(folders(&disk.layout), kept, "the layouts saved");
        assert_eq!(disk.sessions, r.model.recently_closed());

        let (mut again, saves, _) = restored_on(disk.clone(), &[], &[]);
        assert_eq!(again.model.recently_closed(), disk.sessions);
        let after = saves.applied_to(disk.clone(), &mut again);
        assert_eq!(after.sessions, disk.sessions, "recorded again");
    }
}

/// The last tab's failed take-over ends the workspace before its scratch terminal is taken over: both sessions are
/// recorded whole, and the scratch terminal's program is closed in the keeper once, whether or not it could be taken
/// over.
#[test]
fn a_scratch_whose_last_tab_cannot_be_taken_over_keeps_its_session_once() {
    for refused in [&[5][..], &[5, 6]] {
        let disk = Disk {
            sessions: Vec::new(),
            layout: SavedLayout {
                workspaces: vec![workspace(
                    "lost",
                    vec![saved_as(5, "a", GONE)],
                    Some(saved_as(6, "scratch", GONE)),
                )],
            },
        };
        let (mut r, saves, calls) = restored_on(disk.clone(), &[5, 6], refused);

        assert_eq!(r.model.workspaces().count(), 0, "a workspace came back");
        assert!(r.terminals.is_empty(), "a terminal is held");
        for t in [5, 6] {
            assert_eq!(calls.closes(TerminalId::from(t)), 1, "terminal {t}");
        }
        let disk = saves.applied_to(disk, &mut r);
        assert_whole(&disk.sessions, &["a", "scratch"], r.now.unix);
        assert!(disk.layout.workspaces.is_empty(), "{:?}", disk.layout);
    }
}

/// Once taken over, a terminal has no session to put back: it is recorded as it is when it ends.
#[test]
fn a_terminal_taken_over_is_recorded_as_it_is_when_it_exits() {
    let disk = Disk {
        sessions: Vec::new(),
        layout: SavedLayout {
            workspaces: vec![workspace("kept", vec![saved_as(5, "a", "/w")], None)],
        },
    };
    let (mut r, ..) = restored_on(disk, &[5], &[]);
    let t = TerminalId::from(5);
    assert!(!r.model.goes_back_if_it_fails(t));

    r.terminal_exited(t, Some(1));

    let [rec] = r.model.recently_closed() else {
        panic!("one record: {:?}", r.model.recently_closed());
    };
    assert_eq!(rec.last_command, None, "the saved command is not put back");
}

/// One in "Recovered", which no saved terminal names, has no session to put back: it is recorded as one that exited.
#[test]
fn a_recovered_terminal_that_cannot_be_taken_over_is_recorded_as_one_that_exited() {
    let disk = Disk {
        sessions: Vec::new(),
        layout: SavedLayout::default(),
    };
    let (mut r, saves, calls) = restored_on(disk.clone(), &[5], &[5]);

    assert_eq!(calls.closes(TerminalId::from(5)), 1, "closed in the keeper");
    assert_eq!(r.model.workspaces().count(), 0, "\"Recovered\" stays");
    let disk = saves.applied_to(disk, &mut r);
    let [rec] = &disk.sessions[..] else {
        panic!("one record: {:?}", disk.sessions);
    };
    assert_eq!((&rec.last_command, &rec.agent), (&None, &None));
}
