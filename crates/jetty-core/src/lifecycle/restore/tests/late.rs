//! Orphans handed over after the restore: the ids a reserving restore leaves them, and the workspace they join.

use super::*;

/// The ids every workspace, tab and terminal of `r`'s detached workspaces has, in the detached order.
fn detached_ids(r: &Model) -> Vec<(u64, u64, u64)> {
    r.detached()
        .iter()
        .map(|id| {
            let t = &r.workspace(*id).unwrap().tabs[0];
            (id.get(), t.id.get(), t.focused.get())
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
        .map(|t| t.layout.terminals())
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
