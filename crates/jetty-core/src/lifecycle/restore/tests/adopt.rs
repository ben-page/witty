//! Adopted terminals and the ids a restore keeps.

use super::*;

fn adopted_leaf(id: u64, cwd: &str) -> SavedTerminal {
    SavedTerminal {
        id: Some(TerminalId::from(id)),
        cwd: Some(cwd.into()),
        title: format!("t{id}"),
        ..SavedTerminal::default()
    }
}

fn adopt_effects(fx: &[Effect]) -> Vec<TerminalId> {
    fx.iter()
        .filter_map(|e| match e {
            Effect::AdoptTerminal { id } => Some(*id),
            _ => None,
        })
        .collect()
}

fn ids(raw: &[u64]) -> Vec<TerminalId> {
    raw.iter().copied().map(TerminalId::from).collect()
}

#[test]
fn saved_layout_writes_each_terminals_id() {
    let (m, a, _) = sample();
    let saved = m.saved_layout();
    let api = &saved.workspaces[1];
    let written: Vec<Option<TerminalId>> =
        api.tabs[0].tree.terminals().iter().map(|t| t.id).collect();
    let live: Vec<Option<TerminalId>> = m.workspace(a).unwrap().tabs[0]
        .layout
        .terminals()
        .into_iter()
        .map(Some)
        .collect();
    assert_eq!(written, live);
    let scratch = m.workspace(a).unwrap().scratch.unwrap().terminal;
    assert_eq!(api.scratch.as_ref().and_then(|s| s.id), Some(scratch));
}

#[test]
fn an_adopted_leaf_keeps_its_id_and_holds_nothing() {
    let running = SavedTerminal {
        command: vec!["htop".into()],
        running: Some("make watch".into()),
        profile: Some("Top".into()),
        ..adopted_leaf(5, "/a")
    };
    let saved = SavedLayout {
        workspaces: vec![workspace(
            "w",
            vec![tab(SavedPane::Split {
                dir: SplitDir::Right,
                ratio: 0.4,
                a: Box::new(SavedPane::Leaf(running)),
                b: Box::new(SavedPane::Leaf(adopted_leaf(6, "/b"))),
            })],
        )],
    };
    let mut r = Model::new(vec![]);
    let fx = r.restore(saved, &ids(&[5]), &no_resume, UnixSeconds(5));

    assert_eq!(adopt_effects(&fx), ids(&[5]));
    let wk = r.workspace(r.detached()[0]).unwrap();
    let panes = wk.tabs[0].layout.terminals();
    assert_eq!(panes[0], TerminalId::from(5), "in place, under its own id");
    let info = r.terminal(panes[0]).unwrap();
    assert_eq!(info.held, None, "its program still runs: nothing is held");
    assert_eq!(info.title, "t5");
    assert_eq!(info.profile.as_deref(), Some("Top"));
    assert_eq!(info.launched, ["htop"]);
    assert_eq!(info.cwd.path(), Some("/a"));
    // The leaf no live program holds is a fresh shell under its saved id.
    assert_eq!(spawned(&fx), vec![panes[1]]);
    assert_eq!(panes[1], TerminalId::from(6));
    assert!(
        !fx.iter()
            .any(|e| matches!(e, Effect::SpawnTerminal { id, .. } if *id == panes[0]))
    );
}

/// What terminal 5 holds once it is adopted from `leaf`, under a resume that answers every agent.
fn held_after_adopting(leaf: SavedTerminal) -> Option<String> {
    let saved = SavedLayout {
        workspaces: vec![workspace("w", vec![tab(SavedPane::Leaf(leaf))])],
    };
    let resume = |_: &AdapterId, _: &AgentSessionId| Some(vec!["claude".to_owned(), "-r".into()]);
    let mut r = Model::new(vec![]);
    let fx = r.restore(saved, &ids(&[5]), &resume, UnixSeconds(5));
    assert_eq!(adopt_effects(&fx), ids(&[5]));
    r.terminal(TerminalId::from(5)).unwrap().held.clone()
}

#[test]
fn an_adopted_leaf_keeps_a_command_still_held() {
    let leaf = SavedTerminal {
        held: Some("htop".into()),
        ..adopted_leaf(5, "/a")
    };
    assert_eq!(held_after_adopting(leaf).as_deref(), Some("htop"));
}

#[test]
fn an_adopted_leaf_holds_only_a_command_still_held() {
    let launched = SavedTerminal {
        command: vec!["htop".into()],
        ..adopted_leaf(5, "/a")
    };
    assert_eq!(held_after_adopting(launched), None, "launch command");
    let running = SavedTerminal {
        running: Some("make".into()),
        ..adopted_leaf(5, "/a")
    };
    assert_eq!(held_after_adopting(running), None, "running command");
    let agent = SavedTerminal {
        agent: Some(SavedAgent {
            adapter: AdapterId::new("claude-code").unwrap(),
            session: Some(AgentSessionId::new("s-1").unwrap()),
        }),
        ..adopted_leaf(5, "/a")
    };
    assert_eq!(held_after_adopting(agent), None, "agent resume");
    let unusable = SavedTerminal {
        held: Some("rm\u{1b}[2J".into()),
        ..adopted_leaf(5, "/a")
    };
    assert_eq!(held_after_adopting(unusable), None, "invalid command text");
}

#[test]
fn a_recovered_terminal_holds_nothing() {
    let mut r = Model::new(vec![]);
    r.restore(
        SavedLayout::default(),
        &ids(&[5]),
        &no_resume,
        UnixSeconds(5),
    );
    assert_eq!(r.terminal(TerminalId::from(5)).unwrap().held, None);
}

#[test]
fn adopted_ids_no_leaf_names_go_to_a_recovered_workspace() {
    let saved = SavedLayout {
        workspaces: vec![workspace(
            "w",
            vec![tab(SavedPane::Leaf(adopted_leaf(5, "/a")))],
        )],
    };
    let mut r = Model::new(vec![]);
    // Unordered, and one id twice.
    let fx = r.restore(saved, &ids(&[9, 5, 7, 9]), &no_resume, UnixSeconds(5));

    let mut adopted = adopt_effects(&fx);
    adopted.sort();
    assert_eq!(adopted, ids(&[5, 7, 9]), "each adopted once");
    assert_eq!(r.detached().len(), 2);
    // The saved workspace stays the most recently used: a plain launch reattaches it first.
    let saved_ws = r.workspace(*r.detached().last().unwrap()).unwrap();
    assert_eq!(saved_ws.name, "w");
    let recovered = r.workspace(r.detached()[0]).unwrap();
    assert_eq!(recovered.name, "Recovered");
    assert_eq!(recovered.shown_in, None);
    assert_eq!(recovered.detached_at, Some(UnixSeconds(5)));
    let tabs: Vec<Vec<TerminalId>> = recovered
        .tabs
        .iter()
        .map(|t| t.layout.terminals())
        .collect();
    assert_eq!(tabs, [ids(&[7]), ids(&[9])], "one tab per terminal");
    for t in ids(&[7, 9]) {
        assert_eq!(r.terminal(t).unwrap().held, None);
    }
    assert!(spawned(&fx).is_empty(), "no fresh shell");
}

#[test]
fn new_ids_start_after_the_largest_adopted_id() {
    let saved = SavedLayout {
        workspaces: vec![workspace(
            "w",
            vec![
                tab(SavedPane::Leaf(adopted_leaf(3, "/a"))),
                tab(SavedPane::Leaf(adopted_leaf(2, "/b"))),
            ],
        )],
    };
    let mut r = Model::new(vec![]);
    let fx = r.restore(saved, &ids(&[40, 2]), &no_resume, UnixSeconds(5));
    // The saved leaf 3 that no program holds is a fresh shell under its saved id.
    assert_eq!(spawned(&fx), ids(&[3]));
    // The workspaces and tabs saved without ids get ones past every adopted id, and so does whatever comes later.
    for ws in r.detached() {
        assert!(ws.get() > 40);
        for t in &r.workspace(*ws).unwrap().tabs {
            assert!(t.id.get() > 40);
        }
    }
    let (ws, fx) = r
        .attach_window_to_new(w(1), None, Launch::default())
        .unwrap();
    assert!(ws.get() > 40);
    assert!(spawned(&fx).iter().all(|t| t.get() > 40));
}

/// A leaf not taken over is a fresh shell under its saved id; no id issued later is any saved id.
#[test]
fn new_ids_start_after_the_largest_saved_id() {
    let saved = SavedLayout {
        workspaces: vec![SavedWorkspace {
            scratch: Some(adopted_leaf(6, "/s")),
            shown: false,
            ..workspace(
                "w",
                vec![
                    tab(SavedPane::Leaf(adopted_leaf(1, "/a"))),
                    tab(SavedPane::Split {
                        dir: SplitDir::Right,
                        ratio: 0.5,
                        a: Box::new(SavedPane::Leaf(adopted_leaf(2, "/b"))),
                        b: Box::new(SavedPane::Leaf(adopted_leaf(3, "/c"))),
                    }),
                ],
            )
        }],
    };
    let mut r = Model::new(vec![]);
    // Nothing is taken over: every leaf is a fresh shell.
    let fx = r.restore(saved, &[], &no_resume, UnixSeconds(5));
    let mut fresh: Vec<u64> = spawned(&fx).iter().map(|t| t.get()).collect();
    fresh.sort_unstable();
    assert_eq!(fresh, [1, 2, 3, 6]);
    let (_, fx) = r
        .attach_window_to_new(w(1), None, Launch::default())
        .unwrap();
    assert!(spawned(&fx).iter().all(|t| t.get() > 6));
}

fn saved_ids_workspace(id: u64, tab_id: u64, terminal: u64) -> SavedWorkspace {
    SavedWorkspace {
        id: Some(id.into()),
        ..workspace(
            &format!("w{id}"),
            vec![SavedTab {
                id: Some(tab_id.into()),
                ..tab(SavedPane::Leaf(adopted_leaf(terminal, "/a")))
            }],
        )
    }
}

#[test]
fn restore_keeps_saved_workspace_tab_and_terminal_ids() {
    let saved = SavedLayout {
        workspaces: vec![
            saved_ids_workspace(40, 41, 42),
            saved_ids_workspace(7, 8, 9),
        ],
    };
    let mut r = Model::new(vec![]);
    let fx = r.restore(saved.clone(), &[], &no_resume, UnixSeconds(5));
    let got: Vec<(u64, u64, u64)> = r
        .detached()
        .iter()
        .map(|id| {
            let wk = r.workspace(*id).unwrap();
            let t = &wk.tabs[0];
            (id.get(), t.id.get(), t.focused.get())
        })
        .collect();
    assert_eq!(got, [(40, 41, 42), (7, 8, 9)]);
    let mut spawn: Vec<u64> = spawned(&fx).iter().map(|t| t.get()).collect();
    spawn.sort_unstable();
    assert_eq!(spawn, [9, 42]);
    // The layout it saves again names the same ids.
    assert_eq!(
        r.saved_layout()
            .workspaces
            .iter()
            .map(|w| w.id.map(WorkspaceId::get))
            .collect::<Vec<_>>(),
        [Some(40), Some(7)]
    );
}

#[test]
fn ids_generated_after_restore_never_collide() {
    let saved = SavedLayout {
        workspaces: vec![
            saved_ids_workspace(5, 60, 6),
            // A repeated id is kept once; the repeat is issued a new one.
            saved_ids_workspace(5, 60, 6),
        ],
    };
    let mut r = Model::new(vec![]);
    r.restore(saved, &[], &no_resume, UnixSeconds(5));
    let (new_ws, _) = r
        .attach_window_to_new(w(1), None, Launch::default())
        .unwrap();
    let workspaces: Vec<u64> = r.detached().iter().map(|d| d.get()).collect();
    assert_eq!(workspaces[0], 5);
    assert_ne!(workspaces[1], 5);
    assert!(new_ws.get() > 60, "{new_ws:?}");
    // Every workspace, tab and terminal id is its own.
    let mut seen = std::collections::BTreeSet::new();
    for wk in r.detached().iter().chain([&new_ws]) {
        let wk = r.workspace(*wk).unwrap();
        assert!(seen.insert(("ws", wk.id.get())));
        for t in &wk.tabs {
            assert!(seen.insert(("tab", t.id.get())));
            for term in t.layout.terminals() {
                assert!(seen.insert(("term", term.get())));
            }
        }
    }
}

/// A restore into a model that already holds a workspace and its tab: the live ids, 0 and `ID_LIMIT` are ids a saved
/// workspace or tab must not keep.
#[test]
fn a_saved_workspace_or_tab_id_that_is_live_zero_or_past_the_limit_is_not_kept() {
    fn base() -> (Model, WorkspaceId, TabId) {
        let mut m = Model::new(vec![]);
        let (ws, _) = m.attach_window(w(1)).unwrap();
        let tab = m.workspace(ws).unwrap().tabs[0].id;
        (m, ws, tab)
    }
    let (_, live_ws, live_tab) = base();
    for bad in [live_ws.get(), 0, ID_LIMIT] {
        let (mut r, ..) = base();
        let saved = SavedLayout {
            workspaces: vec![SavedWorkspace {
                id: Some(bad.into()),
                ..workspace("w", vec![tab(leaf("/a"))])
            }],
        };
        r.restore(saved, &[], &no_resume, UnixSeconds(5));
        assert_eq!(r.detached().len(), 1, "workspace id {bad}: restored");
        let id = r.detached()[0];
        assert_eq!(r.workspace(id).unwrap().name, "w");
        assert_ne!(id.get(), bad, "workspace id {bad}: a fresh id");
        assert!(issuable(id.get()), "workspace id {bad}: {id:?}");
    }
    for bad in [live_tab.get(), 0, ID_LIMIT] {
        let (mut r, ..) = base();
        let saved = SavedLayout {
            workspaces: vec![workspace(
                "w",
                vec![SavedTab {
                    id: Some(bad.into()),
                    ..tab(leaf("/a"))
                }],
            )],
        };
        r.restore(saved, &[], &no_resume, UnixSeconds(5));
        assert_eq!(r.detached().len(), 1, "tab id {bad}: restored");
        let restored = &r.workspace(r.detached()[0]).unwrap().tabs;
        assert_eq!(restored.len(), 1, "tab id {bad}: the tab is restored");
        let id = restored[0].id;
        assert_ne!(id.get(), bad, "tab id {bad}: a fresh id");
        assert!(issuable(id.get()), "tab id {bad}: {id:?}");
    }
}

/// Workspaces and tabs saved without ids, and the ones issued later, are past the largest id kept of any kind.
#[test]
fn ids_issued_during_the_restore_are_past_the_largest_kept() {
    let saved = SavedLayout {
        workspaces: vec![
            saved_ids_workspace(40, 41, 42),
            workspace("none", vec![tab(leaf("/a")), tab(leaf("/b"))]),
        ],
    };
    let mut r = Model::new(vec![]);
    let fx = r.restore(saved, &[], &no_resume, UnixSeconds(5));
    let none = r.workspace(r.detached()[1]).unwrap();
    assert!(none.id.get() > 42, "{:?}", none.id);
    for t in &none.tabs {
        assert!(t.id.get() > 42, "{:?}", t.id);
    }
    let fresh: Vec<u64> = spawned(&fx).iter().map(|t| t.get()).collect();
    assert_eq!(fresh.iter().filter(|t| **t == 42).count(), 1);
    assert_eq!(fresh.iter().filter(|t| **t > 42).count(), 2);
}

#[test]
fn an_adopted_id_already_live_is_not_taken_twice() {
    let mut r = Model::new(vec![]);
    let (ws, _) = r.attach_window(w(1)).unwrap();
    let live = first_terminal(&r, ws);
    let fx = r.restore(SavedLayout::default(), &[live], &no_resume, UnixSeconds(5));
    assert_eq!(adopt_effects(&fx), []);
    assert!(r.detached().is_empty(), "no Recovered workspace for it");
}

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
