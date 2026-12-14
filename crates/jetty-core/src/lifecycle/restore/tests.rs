use super::*;
use crate::layout::SplitDir;
use crate::lifecycle::test_support::{first_terminal, run_command, spawned, w};
use crate::saved::shell_line;

fn no_resume(_: &AdapterId, _: &AgentSessionId) -> Option<Vec<String>> {
    None
}

/// Workspace `a` (shown in window 1): a tab split right at 0.3 with the right pane split down and focused, a
/// renamed tab, a scratch terminal and the name `api`. Workspace `b`: detached, one tab.
fn sample() -> (Model, WorkspaceId, WorkspaceId) {
    let mut m = Model::new(vec![]);
    let (b, _) = m.attach_window(w(2)).unwrap();
    m.detach_window(w(2), UnixSeconds(2));
    let (a, _) = m
        .attach_window_to_new(w(1), Some("/a".into()), Launch::default())
        .unwrap();
    let t0 = first_terminal(&m, a);
    let fx = m.split(a, t0, SplitDir::Right, None);
    let t1 = spawned(&fx)[0];
    let fx = m.split_with(a, t1, SplitDir::Down, Some("/c".into()), Launch::default());
    let t2 = spawned(&fx)[0];
    let tab = m.workspace(a).unwrap().tabs[0].id;
    m.set_ratio(a, tab, t0, t1, 0.3);
    m.rename_tab(a, tab, Some("servers".into()));
    m.rename_workspace(a, "api".into());
    m.toggle_scratch(a, Some("/s".into()));
    m.focus(a, t2);
    (m, a, b)
}

#[test]
fn saved_layout_lists_detached_workspaces_first_and_keeps_the_tree() {
    let (m, a, b) = sample();
    let saved = m.saved_layout();
    let names: Vec<&str> = saved.workspaces.iter().map(|w| w.name.as_str()).collect();
    assert_eq!(names, [m.workspace(b).unwrap().name.as_str(), "api"]);
    let api = &saved.workspaces[1];
    assert!(api.renamed);
    assert_eq!(api.tabs.len(), 1);
    let tab = &api.tabs[0];
    assert_eq!(tab.custom_title.as_deref(), Some("servers"));
    assert_eq!(tab.focused, 2);
    let SavedPane::Split { dir, ratio, .. } = &tab.tree else {
        panic!("a split");
    };
    assert_eq!((*dir, *ratio), (SplitDir::Right, 0.3));
    let cwds: Vec<Option<&str>> = tab
        .tree
        .terminals()
        .iter()
        .map(|t| t.cwd.as_deref())
        .collect();
    assert_eq!(cwds, [Some("/a"), Some("/a"), Some("/c")]);
    assert_eq!(
        api.scratch.as_ref().and_then(|s| s.cwd.as_deref()),
        Some("/s")
    );
    assert!(m.workspace(a).unwrap().shown_in.is_some());
}

#[test]
fn saved_layout_marks_the_workspaces_a_window_shows() {
    let (m, _, _) = sample();
    let saved = m.saved_layout();
    let shown: Vec<(&str, bool)> = saved
        .workspaces
        .iter()
        .map(|w| (w.name.as_str(), w.shown))
        .collect();
    assert_eq!(shown.len(), 2);
    assert!(!shown[0].1, "the detached workspace is not shown");
    assert_eq!(shown[1], ("api", true));
}

#[test]
fn restore_brings_the_workspaces_back_detached_with_fresh_shells() {
    let (m, _, _) = sample();
    let saved = m.saved_layout();
    let mut r = Model::new(vec![]);
    let fx = r.restore(saved.clone(), &[], &no_resume, UnixSeconds(50));

    assert_eq!(r.detached().len(), 2);
    let ids: Vec<WorkspaceId> = r.detached().to_vec();
    for id in &ids {
        let wk = r.workspace(*id).unwrap();
        assert_eq!(wk.shown_in, None);
        assert_eq!(wk.detached_at, Some(UnixSeconds(50)));
    }
    // Every terminal (three panes, the scratch, the other workspace's tab) starts as the shell; nothing is typed.
    let spawns: Vec<&Effect> = fx
        .iter()
        .filter(|e| matches!(e, Effect::SpawnTerminal { .. }))
        .collect();
    assert_eq!(spawns.len(), 5);
    for e in &spawns {
        let Effect::SpawnTerminal { launch, .. } = e else {
            unreachable!()
        };
        assert!(launch.command.is_empty(), "{launch:?}");
    }
    assert!(
        !fx.iter()
            .any(|e| matches!(e, Effect::TypeAtFirstPrompt { .. }))
    );
    // The restored model saves the same layout again, ids aside (each fresh shell has a new one) and with nothing
    // shown (every workspace comes back detached).
    let mut expected = without_ids(saved);
    for wk in &mut expected.workspaces {
        wk.shown = false;
    }
    assert_eq!(without_ids(r.saved_layout()), expected);
    let api = r.workspace(ids[1]).unwrap();
    assert_eq!(api.name, "api");
    assert!(api.scratch.is_some_and(|s| !s.shown));
    let tab = &api.tabs[0];
    assert_eq!(tab.focused, tab.layout.terminals()[2]);
    assert_eq!(
        r.terminal(tab.focused).unwrap().cwd.path(),
        Some("/c"),
        "the shell starts in its saved folder"
    );
}

#[test]
fn a_plain_launch_reattaches_the_most_recently_used_restored_workspace() {
    let (m, _, _) = sample();
    let mut r = Model::new(vec![]);
    r.restore(m.saved_layout(), &[], &no_resume, UnixSeconds(50));
    let (ws, fx) = r.attach_window(w(9)).unwrap();
    assert_eq!(r.workspace(ws).unwrap().name, "api");
    assert!(spawned(&fx).is_empty(), "no new terminal: it reattached");
}

#[test]
fn commands_and_agents_are_held_not_run() {
    let mut m = Model::new(vec![]);
    let (ws, _) = m.attach_window(w(1)).unwrap();
    let shell = first_terminal(&m, ws);
    run_command(&mut m, shell, "npm run dev");
    let launch = Launch {
        command: vec!["sh".into(), "-c".into(), "top; exec sh".into()],
        profile: Some("Top".into()),
        ..Launch::default()
    };
    m.new_tab_with(ws, Some("/p".into()), launch);
    let mut r = Model::new(vec![]);
    let fx = r.restore(m.saved_layout(), &[], &no_resume, UnixSeconds(5));
    let held: Vec<(Option<String>, Option<String>)> = spawned(&fx)
        .iter()
        .map(|t| {
            let info = r.terminal(*t).unwrap();
            (info.held.clone(), info.profile.clone())
        })
        .collect();
    assert_eq!(
        held,
        [
            (Some("npm run dev".to_owned()), None),
            (
                Some(shell_line(&[
                    "sh".into(),
                    "-c".into(),
                    "top; exec sh".into()
                ])),
                Some("Top".to_owned())
            ),
        ]
    );
    // Taken once.
    let t = spawned(&fx)[0];
    assert_eq!(r.take_held(t).as_deref(), Some("npm run dev"));
    assert_eq!(r.take_held(t), None);
    // A held command survives another save and restore until it is taken.
    let t1 = spawned(&fx)[1];
    let mut again = Model::new(vec![]);
    let fx = again.restore(r.saved_layout(), &[], &no_resume, UnixSeconds(6));
    let infos: Vec<Option<String>> = spawned(&fx)
        .iter()
        .map(|t| again.terminal(*t).unwrap().held.clone())
        .collect();
    assert_eq!(infos[0], None);
    assert_eq!(infos[1], r.terminal(t1).unwrap().held.clone());
}

#[test]
fn an_agent_with_a_session_holds_its_resume_command() {
    use crate::model::AgentInfo;
    let mut m = Model::new(vec![]);
    let (ws, _) = m.attach_window(w(1)).unwrap();
    let t = first_terminal(&m, ws);
    m.set_detected_agent(
        t,
        Some(AgentInfo {
            adapter: AdapterId::new("claude-code").unwrap(),
            name: "Claude Code".into(),
            title: None,
            session: Some(AgentSessionId::new("s-9").unwrap()),
        }),
    );
    let resume = |a: &AdapterId, s: &AgentSessionId| {
        (*a == AdapterId::new("claude-code").unwrap())
            .then(|| vec!["claude".into(), format!("--resume={s}")])
    };
    let mut r = Model::new(vec![]);
    let fx = r.restore(m.saved_layout(), &[], &resume, UnixSeconds(5));
    let info = r.terminal(spawned(&fx)[0]).unwrap();
    assert_eq!(info.held.as_deref(), Some("claude --resume=s-9"));
    assert_eq!(info.detected, None, "a fresh shell, no agent in it yet");
}

fn leaf(cwd: &str) -> SavedPane {
    SavedPane::Leaf(SavedTerminal {
        cwd: Some(cwd.into()),
        ..SavedTerminal::default()
    })
}

fn workspace(name: &str, tabs: Vec<SavedTab>) -> SavedWorkspace {
    SavedWorkspace {
        id: None,
        name: name.into(),
        renamed: false,
        repo: None,
        tabs,
        active_tab: 99,
        scratch: None,
        shown: false,
    }
}

fn tab(tree: SavedPane) -> SavedTab {
    SavedTab {
        id: None,
        tree,
        focused: 99,
        custom_title: None,
    }
}

#[test]
fn restore_skips_what_it_cannot_use_and_clamps_the_rest() {
    let mut deep = leaf("/d");
    for _ in 0..=MAX_SPLIT_DEPTH {
        deep = SavedPane::Split {
            dir: SplitDir::Down,
            ratio: 0.5,
            a: Box::new(deep),
            b: Box::new(leaf("/e")),
        };
    }
    let odd = SavedPane::Split {
        dir: SplitDir::Right,
        ratio: f32::NAN,
        a: Box::new(leaf("/x")),
        b: Box::new(SavedPane::Split {
            dir: SplitDir::Down,
            ratio: 7.0,
            a: Box::new(leaf("/y")),
            b: Box::new(leaf("/z")),
        }),
    };
    let saved = SavedLayout {
        workspaces: vec![
            workspace("empty", vec![]),
            workspace("deep", vec![tab(deep)]),
            workspace("same", vec![tab(leaf("/1"))]),
            workspace("same", vec![tab(odd), tab(leaf("/2"))]),
        ],
    };
    let mut r = Model::new(vec![]);
    r.restore(saved, &[], &no_resume, UnixSeconds(5));
    let names: Vec<String> = r
        .detached()
        .iter()
        .map(|id| r.workspace(*id).unwrap().name.clone())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert_eq!(names[0], "same");
    assert_ne!(names[1], "same", "a taken name gets a generated one");
    let wk = r.workspace(r.detached()[1]).unwrap();
    assert_eq!(wk.active_tab, 1);
    let t = &wk.tabs[0];
    assert_eq!(t.focused, t.layout.terminals()[2]);
    let Layout::Split { ratio, b, .. } = &t.layout else {
        panic!("a split")
    };
    assert!((ratio - 0.5).abs() < f32::EPSILON);
    let Layout::Split { ratio, .. } = b.as_ref() else {
        panic!("a split")
    };
    assert!((ratio - crate::MAX_SPLIT_RATIO).abs() < f32::EPSILON);
}

#[test]
fn end_for_restart_records_nothing_and_ends_everything() {
    let (mut m, a, _) = sample();
    let ts = m.workspace(a).unwrap().terminals();
    let fx = m.end_for_restart();
    for t in ts {
        assert!(fx.contains(&Effect::KillTerminal(t)));
    }
    assert!(fx.contains(&Effect::CloseWindow(w(1))));
    assert!(
        !fx.iter()
            .any(|e| matches!(e, Effect::WorkspaceEnded { .. }))
    );
    assert!(fx.contains(&Effect::ServerMayExit));
    assert!(!fx.contains(&Effect::PersistRecentlyClosed));
    assert_eq!(m.recently_closed(), []);
    assert_eq!(m.saved_layout(), SavedLayout::default());
    assert!(m.should_exit(0));
}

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
        held: Some("npm test".into()),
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

/// `layout` with every terminal's id taken out.
fn without_ids(mut layout: SavedLayout) -> SavedLayout {
    fn pane(p: &mut SavedPane) {
        match p {
            SavedPane::Leaf(t) => t.id = None,
            SavedPane::Split { a, b, .. } => {
                pane(a);
                pane(b);
            }
        }
    }
    for wk in &mut layout.workspaces {
        for t in &mut wk.tabs {
            pane(&mut t.tree);
        }
        if let Some(s) = &mut wk.scratch {
            s.id = None;
        }
    }
    layout
}
