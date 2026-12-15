//! A restore records the terminals that ended during the restart as closed (#439): out of the layout, into Recently
//! closed, never a shell offering their command again.

use super::*;

fn leaf(id: u64, cwd: &str) -> SavedTerminal {
    SavedTerminal {
        id: Some(TerminalId::from(id)),
        cwd: Some(cwd.into()),
        ..SavedTerminal::default()
    }
}

fn make_leaf(id: u64, cwd: &str) -> SavedTerminal {
    SavedTerminal {
        running: Some("make".into()),
        ..leaf(id, cwd)
    }
}

fn split(a: SavedTerminal, b: SavedTerminal) -> SavedPane {
    SavedPane::Split {
        dir: SplitDir::Right,
        ratio: 0.5,
        a: Box::new(SavedPane::Leaf(a)),
        b: Box::new(SavedPane::Leaf(b)),
    }
}

fn ids(raw: &[u64]) -> Vec<TerminalId> {
    raw.iter().copied().map(TerminalId::from).collect()
}

fn taken<'a>(adopted: &'a [TerminalId], ended: &'a [TerminalId], reserving: bool) -> Taken<'a> {
    Taken {
        adopted,
        ended,
        reserving,
    }
}

fn restore_one(saved: SavedLayout, t: &Taken<'_>) -> (Model, Vec<Effect>) {
    let mut m = Model::new(vec![]);
    let fx = m.restore_taken(saved, t, &no_resume, UnixSeconds(9));
    (m, fx)
}

fn first_workspace(m: &Model) -> &crate::model::Workspace {
    m.workspace(m.detached()[0]).unwrap()
}

#[test]
fn an_ended_leaf_is_recorded_closed_not_offered() {
    let saved = SavedLayout {
        workspaces: vec![workspace(
            "w",
            vec![tab(split(leaf(5, "/five"), make_leaf(6, "/six")))],
        )],
    };
    let ended = ids(&[6]);
    let (m, fx) = restore_one(saved, &taken(&[], &ended, false));

    let wk = first_workspace(&m);
    assert_eq!(wk.tabs[0].layout.terminals(), ids(&[5]));
    assert!(m.terminal(TerminalId::from(6)).is_none());
    assert!(m.terminal(TerminalId::from(5)).is_some());
    assert_eq!(spawned(&fx), ids(&[5]));
    assert_eq!(m.terminal(TerminalId::from(5)).unwrap().held, None);
    assert!(
        !fx.iter().any(
            |e| matches!(e, Effect::SpawnTerminal { launch, .. } if !launch.command.is_empty())
        ),
        "no terminal runs make"
    );
    assert_eq!(m.recently_closed()[0].cwd.as_deref(), Some("/six"));
    assert!(fx.contains(&Effect::PersistRecentlyClosed));
    assert!(!fx.contains(&Effect::ServerMayExit), "5 is live");
}

#[test]
fn a_leaf_both_adopted_and_ended_is_adopted() {
    let saved = SavedLayout {
        workspaces: vec![workspace(
            "w",
            vec![tab(split(leaf(5, "/five"), leaf(6, "/six")))],
        )],
    };
    let (adopted, ended) = (ids(&[6]), ids(&[6]));
    let (m, fx) = restore_one(saved, &taken(&adopted, &ended, false));
    assert_eq!(first_workspace(&m).tabs[0].layout.terminals(), ids(&[5, 6]));
    assert!(m.terminal(TerminalId::from(6)).is_some());
    assert_eq!(m.recently_closed().len(), 0);
    assert!(fx.contains(&Effect::AdoptTerminal {
        id: TerminalId::from(6)
    }));
}

#[test]
fn an_ended_id_no_leaf_names_is_a_plain_restore() {
    let saved = SavedLayout {
        workspaces: vec![workspace("w", vec![tab(SavedPane::Leaf(leaf(5, "/f")))])],
    };
    let ended = ids(&[77]);
    let (m, fx) = restore_one(saved.clone(), &taken(&[], &ended, false));
    let mut plain = Model::new(vec![]);
    let plain_fx = plain.restore(saved, &[], &no_resume, UnixSeconds(9));
    assert_eq!(fx, plain_fx);
    assert_eq!(m.saved_layout(), plain.saved_layout());
    assert_eq!(m.recently_closed().len(), 0);
}

#[test]
fn an_ended_scratch_comes_back_as_no_scratch() {
    let mut w = workspace("w", vec![tab(SavedPane::Leaf(leaf(5, "/f")))]);
    w.scratch = Some(leaf(6, "/scratch"));
    let ended = ids(&[6]);
    let (m, _) = restore_one(
        SavedLayout {
            workspaces: vec![w],
        },
        &taken(&[], &ended, false),
    );
    assert!(first_workspace(&m).scratch.is_none());
    assert!(m.terminal(TerminalId::from(6)).is_none());
    assert_eq!(m.recently_closed()[0].cwd.as_deref(), Some("/scratch"));
}

#[test]
fn an_ended_sole_leaf_of_a_workspace_leaves_it_not_live_and_its_record_kept() {
    let saved = SavedLayout {
        workspaces: vec![
            workspace("gone", vec![tab(SavedPane::Leaf(make_leaf(6, "/six")))]),
            workspace("stays", vec![tab(SavedPane::Leaf(leaf(5, "/five")))]),
        ],
    };
    let ended = ids(&[6]);
    let (m, fx) = restore_one(saved, &taken(&[], &ended, false));
    let names: Vec<&str> = m
        .detached()
        .iter()
        .map(|ws| m.workspace(*ws).unwrap().name.as_str())
        .collect();
    assert_eq!(names, ["stays"]);
    assert_eq!(m.recently_closed().len(), 1);
    assert_eq!(m.recently_closed()[0].cwd.as_deref(), Some("/six"));
    assert!(fx.contains(&Effect::PersistRecentlyClosed));
}

#[test]
fn when_every_leaf_ended_the_server_may_exit() {
    let saved = SavedLayout {
        workspaces: vec![workspace("w", vec![tab(SavedPane::Leaf(leaf(6, "/six")))])],
    };
    let ended = ids(&[6]);
    let (m, fx) = restore_one(saved, &taken(&[], &ended, false));
    assert_eq!(m.detached().len(), 0);
    assert!(fx.contains(&Effect::ServerMayExit));
}

#[test]
fn reserving_still_gives_the_other_shells_new_ids() {
    let saved = SavedLayout {
        workspaces: vec![workspace(
            "w",
            vec![tab(split(leaf(5, "/five"), leaf(6, "/six")))],
        )],
    };
    let ended = ids(&[6]);
    let (m, fx) = restore_one(saved, &taken(&[], &ended, true));
    let live = first_workspace(&m).tabs[0].layout.terminals();
    assert_eq!(live.len(), 1);
    assert!(live[0].get() > 6, "{live:?}");
    assert_eq!(spawned(&fx), live);
    assert_eq!(m.recently_closed()[0].cwd.as_deref(), Some("/six"));
}

#[test]
fn an_ended_leaf_in_a_skipped_tab_is_never_inserted() {
    let mut tabs: Vec<SavedTab> = (1..=MAX_WORKSPACE_TERMINALS as u64)
        .map(|id| tab(SavedPane::Leaf(leaf(id, "/f"))))
        .collect();
    let extra = MAX_WORKSPACE_TERMINALS as u64 + 1;
    tabs.push(tab(SavedPane::Leaf(leaf(extra, "/skipped"))));
    let ended = ids(&[extra]);
    let (m, _) = restore_one(
        SavedLayout {
            workspaces: vec![workspace("w", tabs)],
        },
        &taken(&[], &ended, false),
    );
    assert_eq!(m.recently_closed().len(), 0);
    assert_eq!(
        first_workspace(&m).terminals().len(),
        MAX_WORKSPACE_TERMINALS
    );
}
