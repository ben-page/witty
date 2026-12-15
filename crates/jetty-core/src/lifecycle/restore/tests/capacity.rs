//! Invariant 7 in a restore: a saved workspace over the cap keeps the tabs that fit, and the terminals taken over
//! fill one "Recovered" per cap.

use super::*;

/// The fresh-shell leaf saved as terminal `id`.
fn saved_leaf(id: u64) -> SavedTerminal {
    SavedTerminal {
        id: Some(TerminalId::from(id)),
        ..SavedTerminal::default()
    }
}

fn ids(range: std::ops::RangeInclusive<u64>) -> Vec<TerminalId> {
    range.map(TerminalId::from).collect()
}

fn terminal_count(r: &Model, ws: WorkspaceId) -> usize {
    r.workspace(ws).unwrap().terminals().len()
}

const MAX: u64 = MAX_WORKSPACE_TERMINALS as u64;

#[test]
fn a_saved_workspace_over_the_cap_keeps_the_tabs_that_fit() {
    // `MAX + 1` one-leaf tabs saved as terminals 1 ..= MAX + 1, and a scratch terminal: the last leaf's program is
    // taken over.
    let mut w = workspace(
        "w",
        (1..=MAX + 1)
            .map(|id| tab(SavedPane::Leaf(saved_leaf(id))))
            .collect(),
    );
    let scratch = MAX + 2;
    w.scratch = Some(saved_leaf(scratch));
    let saved = SavedLayout {
        workspaces: vec![w],
    };
    let last = TerminalId::from(MAX + 1);
    let mut r = Model::new(vec![]);
    let fx = r.restore(saved, &[last], &no_resume, UnixSeconds(5));

    let named = |name: &str| {
        r.detached()
            .iter()
            .copied()
            .find(|ws| r.workspace(*ws).unwrap().name == name)
            .unwrap()
    };
    let (restored, recovered) = (named("w"), named("Recovered"));
    assert_eq!(terminal_count(&r, restored), MAX_WORKSPACE_TERMINALS);
    assert_eq!(r.workspace(restored).unwrap().terminals(), ids(1..=MAX));
    assert!(
        r.workspace(restored).unwrap().scratch.is_none(),
        "no room is left for the scratch"
    );
    assert_eq!(r.workspace(recovered).unwrap().terminals(), [last]);
    // A fresh shell for each tab that fits; none for the skipped leaf or the scratch.
    let started = spawned(&fx);
    assert_eq!(started, ids(1..=MAX));
    assert!(!started.contains(&TerminalId::from(scratch)));
    assert!(r.terminal(TerminalId::from(scratch)).is_none());
    assert_eq!(
        fx.iter()
            .filter(|e| matches!(e, Effect::AdoptTerminal { id } if *id == last))
            .count(),
        1
    );
}

#[test]
fn recovered_orphans_fill_one_workspace_per_cap() {
    let mut r = Model::new(vec![]);
    let fx = r.restore(
        SavedLayout::default(),
        &ids(1..=MAX + 1),
        &no_resume,
        UnixSeconds(5),
    );
    assert_eq!(
        fx.iter()
            .filter(|e| matches!(e, Effect::AdoptTerminal { .. }))
            .count(),
        MAX_WORKSPACE_TERMINALS + 1
    );
    let counts: Vec<usize> = r
        .detached()
        .iter()
        .map(|ws| terminal_count(&r, *ws))
        .collect();
    assert_eq!(counts, [MAX_WORKSPACE_TERMINALS, 1], "filled in order");
    let first = r.workspace(r.detached()[0]).unwrap();
    assert_eq!(first.name, "Recovered");
    assert_eq!(first.terminals(), ids(1..=MAX));
    let second = r.workspace(r.detached()[1]).unwrap();
    assert_eq!(second.name, "Recovered-2");
    assert_eq!(second.terminals(), ids(MAX + 1..=MAX + 1));

    // A late orphan joins the one with room.
    let late = TerminalId::from(MAX + 9);
    let fx = r.recover_late(late, UnixSeconds(6));
    assert!(
        fx.contains(&Effect::WorkspaceChanged(r.detached()[1])),
        "{fx:?}"
    );
    assert_eq!(
        r.workspace(r.detached()[1]).unwrap().terminals(),
        [TerminalId::from(MAX + 1), late]
    );
}

#[test]
fn a_late_orphan_skips_a_full_recovered() {
    let mut r = Model::new(vec![]);
    r.restore_reserving(
        SavedLayout::default(),
        &ids(1..=MAX),
        &no_resume,
        UnixSeconds(5),
    );
    let full = r.detached()[0];
    assert_eq!(r.workspace(full).unwrap().name, "Recovered");
    assert_eq!(r.room(full), 0);

    let late = TerminalId::from(MAX + 5);
    let fx = r.recover_late(late, UnixSeconds(6));
    let fresh = r.detached()[0];
    assert_ne!(fresh, full);
    assert_eq!(
        fx,
        [
            Effect::AdoptTerminal { id: late },
            Effect::WorkspaceChanged(fresh),
        ]
    );
    assert_eq!(r.workspace(fresh).unwrap().terminals(), [late]);
    assert_eq!(terminal_count(&r, full), MAX_WORKSPACE_TERMINALS);
}

#[test]
fn late_orphans_past_a_full_recovered_share_one_workspace() {
    let mut r = Model::new(vec![]);
    r.restore_reserving(
        SavedLayout::default(),
        &ids(1..=MAX),
        &no_resume,
        UnixSeconds(5),
    );
    let full = r.detached()[0];

    let (a, b) = (TerminalId::from(MAX + 5), TerminalId::from(MAX + 6));
    r.recover_late(a, UnixSeconds(6));
    let next = r.detached()[0];
    assert_ne!(next, full);
    let fx = r.recover_late(b, UnixSeconds(7));
    assert_eq!(
        fx,
        [
            Effect::AdoptTerminal { id: b },
            Effect::WorkspaceChanged(next)
        ]
    );
    assert_eq!(r.workspace(next).unwrap().terminals(), [a, b]);
    assert_eq!(r.workspace(next).unwrap().name, "Recovered-2");
    assert_eq!(terminal_count(&r, full), MAX_WORKSPACE_TERMINALS);
}

#[test]
fn a_late_orphan_never_joins_a_repo_workspace_named_recovered() {
    // A workspace made for a repo whose folder is named "Recovered" is generated that name, not renamed.
    let mut r = Model::new(vec![]);
    let (repo_ws, _) = r.attach_window(w(1)).unwrap();
    let mine = r.workspace(repo_ws).unwrap().terminals();
    let wk = r.workspaces.get_mut(&repo_ws).unwrap();
    wk.repo = Some(crate::context::RepoId::new("/src/Recovered/.git".into()));
    wk.name = "Recovered".into();
    assert!(!wk.renamed);

    let late = TerminalId::from(50);
    let fx = r.recover_late(late, UnixSeconds(6));
    assert_eq!(r.workspace(repo_ws).unwrap().terminals(), mine, "{fx:?}");
    let fresh = r.detached()[0];
    assert_eq!(
        fx,
        [
            Effect::AdoptTerminal { id: late },
            Effect::WorkspaceChanged(fresh),
        ]
    );
    assert_eq!(r.workspace(fresh).unwrap().terminals(), [late]);
    assert_eq!(r.workspace(fresh).unwrap().repo, None);
}
