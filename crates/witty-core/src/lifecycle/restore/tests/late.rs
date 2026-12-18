//! Orphans handed over after the restore: the ids a reserving restore leaves them, and the workspace they join.

use super::*;

/// The ids every workspace, tab and terminal of `r`'s detached workspaces has, in the detached order.
fn detached_ids(r: &Model) -> Vec<(u64, u64, u64)> {
    r.detached()
        .iter()
        .map(|id| {
            let t = &r.workspace(*id).unwrap().tabs[0];
            (id.get(), t.id.get(), t.focused().unwrap().get())
        })
        .collect()
}

#[test]
fn a_reserving_restore_gives_fresh_shells_new_ids() {
    let saved = SavedLayout {
        workspaces: vec![
            saved_ids_workspace(40, 41, 42),
            saved_ids_workspace(7, 8, 9),
        ],
    };
    let mut r = Model::new(vec![]);
    let fx = r.restore_reserving(saved, &[], &no_resume, UnixSeconds(5));
    let got = detached_ids(&r);
    let kept: Vec<(u64, u64)> = got.iter().map(|(ws, tab, _)| (*ws, *tab)).collect();
    assert_eq!(kept, [(40, 41), (7, 8)], "workspace and tab ids are kept");
    let mut spawn: Vec<u64> = spawned(&fx).iter().map(|t| t.get()).collect();
    spawn.sort_unstable();
    assert_eq!(spawn.len(), 2);
    // Every saved id stays free for a terminal handed over late.
    for t in &spawn {
        assert!(![9, 42].contains(t), "fresh shell {t} kept a saved id");
        assert!(*t > 42, "fresh shell {t} is past every saved id");
    }
    let focused: Vec<u64> = got.iter().map(|(.., t)| *t).collect();
    assert!(focused.iter().all(|t| spawn.contains(t)), "{focused:?}");
}

fn recovered_tabs(r: &Model, ws: WorkspaceId) -> Vec<Vec<TerminalId>> {
    r.workspace(ws)
        .unwrap()
        .tabs
        .iter()
        .map(crate::Tab::terminals)
        .collect()
}

#[test]
fn a_late_orphan_joins_recovered() {
    let saved = SavedLayout {
        workspaces: vec![saved_ids_workspace(40, 41, 42)],
    };
    let mut r = Model::new(vec![]);
    r.restore_reserving(saved, &ids(&[9]), &no_resume, UnixSeconds(5));
    let rec = r.detached()[0];
    assert_eq!(r.workspace(rec).unwrap().name, "Recovered");

    let fx = r.recover_late(TerminalId::from(5), UnixSeconds(6));
    assert_eq!(
        fx,
        [
            Effect::AdoptTerminal {
                id: TerminalId::from(5)
            },
            Effect::WorkspaceChanged(rec),
        ]
    );
    let named: Vec<WorkspaceId> = r
        .detached()
        .iter()
        .copied()
        .filter(|ws| r.workspace(*ws).unwrap().name == "Recovered")
        .collect();
    assert_eq!(named, [rec], "one Recovered");
    assert_eq!(recovered_tabs(&r, rec), [ids(&[9]), ids(&[5])]);
    assert_eq!(r.terminal(TerminalId::from(5)).unwrap().held, None);

    // Once the user names it, it is theirs: the next late orphan gets a new Recovered, first in the detached list.
    r.rename_workspace(rec, "mine".into());
    let fx = r.recover_late(TerminalId::from(7), UnixSeconds(7));
    let fresh = r.detached()[0];
    assert_ne!(fresh, rec);
    assert_eq!(
        fx,
        [
            Effect::AdoptTerminal {
                id: TerminalId::from(7)
            },
            Effect::WorkspaceChanged(fresh),
        ]
    );
    let wk = r.workspace(fresh).unwrap();
    assert_eq!(wk.name, "Recovered");
    assert!(!wk.renamed);
    assert_eq!(wk.shown_in, None);
    assert_eq!(wk.detached_at, Some(UnixSeconds(7)));
    assert_eq!(recovered_tabs(&r, fresh), [ids(&[7])]);
    assert_eq!(recovered_tabs(&r, rec), [ids(&[9]), ids(&[5])]);
    assert_eq!(r.detached().len(), 3);
}

#[test]
fn a_late_orphan_whose_id_is_live_is_not_taken() {
    let mut r = Model::new(vec![]);
    let (ws, _) = r.attach_window(w(1)).unwrap();
    let live = first_terminal(&r, ws);
    let before = format!("{r:?}");
    assert_eq!(r.recover_late(live, UnixSeconds(5)), []);
    assert_eq!(format!("{r:?}"), before, "the model is unchanged");
}

#[test]
fn a_late_orphan_whose_id_core_never_issues_is_not_taken() {
    for bad in [0, ID_LIMIT] {
        let mut r = Model::new(vec![]);
        let before = format!("{r:?}");
        assert_eq!(
            r.recover_late(TerminalId::from(bad), UnixSeconds(5)),
            [],
            "id {bad}"
        );
        assert_eq!(format!("{r:?}"), before, "id {bad}: the model is unchanged");
    }
}

#[test]
fn ids_issued_after_a_late_orphan_are_past_its_id() {
    let mut r = Model::new(vec![]);
    r.recover_late(TerminalId::from(900), UnixSeconds(5));
    let (ws, fx) = r
        .attach_window_to_new(w(1), None, Launch::default())
        .unwrap();
    assert!(ws.get() > 900, "{ws:?}");
    assert!(
        r.workspace(ws)
            .unwrap()
            .tabs
            .iter()
            .all(|t| t.id.get() > 900)
    );
    let fresh = spawned(&fx);
    assert_eq!(fresh.len(), 1);
    assert!(fresh[0].get() > 900, "{fresh:?}");
}

/// A workspace the user named "Recovered" is theirs: a late orphan does not join it.
#[test]
fn a_late_orphan_skips_a_workspace_the_user_named_recovered() {
    let mut r = Model::new(vec![]);
    r.restore(
        SavedLayout::default(),
        &ids(&[9]),
        &no_resume,
        UnixSeconds(5),
    );
    let mine = r.detached()[0];
    r.rename_workspace(mine, "Recovered".into());
    let fx = r.recover_late(TerminalId::from(5), UnixSeconds(6));
    let fresh = r.detached()[0];
    assert_ne!(fresh, mine);
    assert!(fx.contains(&Effect::WorkspaceChanged(fresh)));
    assert_eq!(recovered_tabs(&r, mine), [ids(&[9])]);
    assert_eq!(recovered_tabs(&r, fresh), [ids(&[5])]);
}

/// Every id `r`'s window 1 shows once attached to a new workspace: the workspace, its tab and its terminal.
fn fresh_ids(r: &mut Model) -> [u64; 3] {
    let (ws, fx) = r
        .attach_window_to_new(w(1), None, Launch::default())
        .unwrap();
    let tab = r.workspace(ws).unwrap().tabs[0].id;
    [ws.get(), tab.get(), spawned(&fx)[0].get()]
}

#[test]
fn a_reserving_restore_leaves_room_for_unsaved_ids() {
    let saved = SavedLayout {
        workspaces: vec![saved_ids_workspace(40, 41, 42)],
    };
    let mut r = Model::new(vec![]);
    let fx = r.restore_reserving(saved, &[], &no_resume, UnixSeconds(5));
    let last = 42 + LATE_ID_ROOM;
    let restored = spawned(&fx);
    assert_eq!(restored.len(), 1);
    assert!(restored[0].get() > last, "{restored:?}");
    let fresh = fresh_ids(&mut r);
    assert!(fresh.iter().all(|id| *id > last), "{fresh:?}");

    for unsaved in ids(&[43, last]) {
        let fx = r.recover_late(unsaved, UnixSeconds(6));
        assert_eq!(fx[0], Effect::AdoptTerminal { id: unsaved });
    }
}

#[test]
fn a_reserving_restore_of_nothing_leaves_room_too() {
    let mut r = Model::new(vec![]);
    r.restore_reserving(SavedLayout::default(), &[], &no_resume, UnixSeconds(5));
    let fresh = fresh_ids(&mut r);
    assert!(fresh.iter().all(|id| *id > LATE_ID_ROOM), "{fresh:?}");

    let one = TerminalId::from(1);
    let fx = r.recover_late(one, UnixSeconds(6));
    assert_eq!(fx[0], Effect::AdoptTerminal { id: one });
}

/// The take was whole, so no orphan comes late: nothing is left unissued.
#[test]
fn a_plain_restore_leaves_no_room() {
    let saved = SavedLayout {
        workspaces: vec![saved_ids_workspace(40, 41, 42)],
    };
    let mut r = Model::new(vec![]);
    r.restore(saved, &[], &no_resume, UnixSeconds(5));
    let mut fresh = fresh_ids(&mut r);
    fresh.sort_unstable();
    assert_eq!(fresh, [43, 44, 45]);
}

#[test]
fn a_model_that_replaces_another_issues_past_its_ids() {
    let mut old = Model::new(vec![]);
    old.restore_reserving(SavedLayout::default(), &[], &no_resume, UnixSeconds(5));
    let last = *fresh_ids(&mut old).iter().max().unwrap();

    let mut new = Model::new(vec![]);
    new.issue_after(&old);
    // One that issued less takes nothing back.
    new.issue_after(&Model::new(vec![]));
    let mut fresh = fresh_ids(&mut new);
    fresh.sort_unstable();
    assert_eq!(fresh, [last + 1, last + 2, last + 3]);
}

/// The layout holds the "Recovered" of an earlier crash: a late orphan joins the one this restore made, and the older
/// one only once that is full.
#[test]
fn a_late_orphan_joins_this_runs_recovered_not_a_restored_one() {
    let saved = SavedLayout {
        workspaces: vec![SavedWorkspace {
            name: "Recovered".into(),
            ..saved_ids_workspace(40, 41, 42)
        }],
    };
    let mut r = Model::new(vec![]);
    r.restore_reserving(saved, &ids(&[9]), &no_resume, UnixSeconds(5));
    let older = WorkspaceId::from(40);
    assert_eq!(r.workspace(older).unwrap().name, "Recovered");
    let this_run = r.detached()[0];
    assert_eq!(r.workspace(this_run).unwrap().name, "Recovered-2");

    r.recover_late(TerminalId::from(5), UnixSeconds(6));
    assert_eq!(recovered_tabs(&r, this_run), [ids(&[9]), ids(&[5])]);
    assert_eq!(recovered_tabs(&r, older).len(), 1, "joined the older one");

    let mut next = 100;
    while r.room(this_run) > 0 {
        r.recover_late(TerminalId::from(next), UnixSeconds(7));
        next += 1;
    }
    assert_eq!(recovered_tabs(&r, older).len(), 1, "joined the older one");
    let last = TerminalId::from(next);
    let fx = r.recover_late(last, UnixSeconds(8));
    assert!(fx.contains(&Effect::WorkspaceChanged(older)), "{fx:?}");
    assert_eq!(recovered_tabs(&r, older)[1], [last]);
}
