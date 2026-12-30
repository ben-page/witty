//! What a window is told when the tab or terminal it moved or opened is not in it (`ServerMsg::Placed`, ADR-0028).

use witty_core::{
    Branch, ContextAnswer, ContextFolder, ContextKey, GitContext, MAX_WORKSPACE_TERMINALS, RepoId,
    TabId, TerminalContext, TerminalId, WorkspaceId,
};
use witty_protocol::{
    AttachTo, ClientMsg, ClientPrefs, LaunchCwd, LaunchPlace, LaunchSpec, PlacedView, ServerMsg,
    SplitDir, WindowModeView, WireName, WirePath, WorkspaceTarget,
};

use crate::router::RouterMsg;
use crate::router::single_window_tests::{NEW, detached, opened, raised, says, shown};
use crate::router::test_support::{RouterHarness, config, recording_context};

/// Every window mode.
const MODES: [WindowModeView; 3] = [
    WindowModeView::Window,
    WindowModeView::Switcher,
    WindowModeView::Single,
];

/// All window `n` was sent since the last call, in order, but the state it mirrors: views, lists, and what its
/// terminals are doing.
fn told(h: &mut RouterHarness, n: u64) -> Vec<ServerMsg> {
    let mut sent = h.sent(n);
    sent.retain(|m| {
        !matches!(
            m,
            ServerMsg::Workspace(_)
                | ServerMsg::Workspaces(_)
                | ServerMsg::ClosedSessions(_)
                | ServerMsg::ForegroundBusy { .. }
                | ServerMsg::Activity { .. }
                | ServerMsg::Overview(_)
        )
    });
    sent
}

/// The one message that says terminal `t` is in the workspace that holds it now.
fn placed(h: &RouterHarness, t: TerminalId, what: PlacedView, elsewhere: bool) -> Vec<ServerMsg> {
    let wk =
        h.r.model
            .workspaces()
            .find(|wk| wk.terminals().contains(&t))
            .expect("a workspace holds the terminal");
    vec![ServerMsg::Placed {
        workspace: wk.id.into(),
        name: WireName::cut(wk.name.as_str()),
        what,
        elsewhere,
    }]
}

/// What window 1 can move, and a detached workspace to move it to.
struct Home {
    /// A tab of window 1, and its only terminal.
    tab: TabId,
    in_tab: TerminalId,
    /// A pane of a split in window 1's other tab.
    pane: TerminalId,
    detached: WorkspaceId,
}

/// Window 1 in `mode`, with what [`Home`] names. What it was sent so far is taken.
fn home(mode: WindowModeView) -> (RouterHarness, Home) {
    let mut h = RouterHarness::new(config());
    let (detached, _) = detached(&mut h);
    h.attach(1, NEW);
    says(&mut h, 1, mode);
    let in_tab = h.r.connections.terms_of(1.into())[0];
    let now = h.r.now;
    h.from(1, ClientMsg::NewTab { cwd_from: None }, now);
    let ws = shown(&h.r, 1).expect("a workspace");
    let tabs = &h.r.model.workspace(ws).expect("window 1's").tabs;
    let (tab, pane) = (tabs[0].id, tabs[1].terminals()[0]);
    let split = ClientMsg::Split {
        term: pane.into(),
        dir: SplitDir::Right,
    };
    h.from(1, split, now);
    h.sent(1);
    let home = Home {
        tab,
        in_tab,
        pane,
        detached,
    };
    (h, home)
}

/// Window 1 moves something of `home`'s: the terminal that moved.
type Move = fn(&mut RouterHarness, &Home) -> TerminalId;

fn tab_to(h: &mut RouterHarness, home: &Home, to: WorkspaceTarget) -> TerminalId {
    let tab = home.tab.into();
    let now = h.r.now;
    h.from(1, ClientMsg::MoveTabToWorkspace { tab, to }, now);
    home.in_tab
}

fn pane_to(h: &mut RouterHarness, home: &Home, to: WorkspaceTarget) -> TerminalId {
    let term = home.pane.into();
    let now = h.r.now;
    h.from(1, ClientMsg::MoveTerminalToWorkspace { term, to }, now);
    home.pane
}

/// Window 1 drops its tab outside itself, and the time to claim it passes.
fn drop_tab(h: &mut RouterHarness, home: &Home) -> TerminalId {
    let tab = home.tab.into();
    h.from(
        1,
        ClientMsg::DropTabOutside { tab },
        RouterHarness::at(1000),
    );
    let claim = u64::try_from(h.r.intervals.drop_claim.as_millis()).expect("in range");
    h.tick(RouterHarness::at(1000 + claim));
    home.in_tab
}

/// The moves picked from a menu, which no window mode but `window` shows.
const PICKED: [(&str, Move); 3] = [
    ("Move Tab to Workspace: new", |h, home| {
        tab_to(h, home, WorkspaceTarget::New)
    }),
    ("Move Tab to Workspace: a detached one", |h, home| {
        tab_to(h, home, WorkspaceTarget::Existing(home.detached.into()))
    }),
    ("Move Pane to Workspace", |h, home| {
        pane_to(h, home, WorkspaceTarget::New)
    }),
];

/// The moves out of the window, which open one except in single window mode.
const OUT: [(&str, Move); 4] = [
    ("Move Tab to New Window", |h, home| {
        let tab = home.tab.into();
        let now = h.r.now;
        h.from(1, ClientMsg::MoveTabToNewWindow { tab }, now);
        home.in_tab
    }),
    ("Move to New Window", |h, home| {
        let term = home.pane.into();
        let now = h.r.now;
        h.from(1, ClientMsg::MoveTerminalToNewWindow { term }, now);
        home.pane
    }),
    ("a drop no window claims", |h, home| {
        h.attach(2, NEW);
        drop_tab(h, home)
    }),
    ("a drop with no other window", drop_tab),
];

#[test]
fn a_move_out_of_sight_is_told() {
    let single = OUT.iter().map(|c| (WindowModeView::Single, c));
    let picked = [WindowModeView::Switcher, WindowModeView::Single]
        .into_iter()
        .flat_map(|mode| PICKED.iter().map(move |c| (mode, c)));
    for (mode, (what, moves)) in picked.chain(single) {
        let (mut h, home) = home(mode);
        let own = shown(&h.r, 1);
        let t = moves(&mut h, &home);
        assert_eq!(
            told(&mut h, 1),
            placed(&h, t, PlacedView::Moved, false),
            "{mode:?}: {what}"
        );
        assert_eq!(shown(&h.r, 1), own, "{mode:?}: {what}: the window moved");
    }
}

#[test]
fn a_move_to_another_windows_workspace_is_told() {
    let moves: [(&str, Move); 2] = [
        ("a tab", |h, home| {
            let to = shown(&h.r, 2).expect("window 2's");
            tab_to(h, home, WorkspaceTarget::Existing(to.into()))
        }),
        ("a pane", |h, home| {
            let to = shown(&h.r, 2).expect("window 2's");
            pane_to(h, home, WorkspaceTarget::Existing(to.into()))
        }),
    ];
    for mode in MODES {
        for (what, moves) in moves {
            let (mut h, home) = home(mode);
            h.attach(2, NEW);
            h.sent(1);
            h.sent(2);
            let t = moves(&mut h, &home);
            assert_eq!(
                told(&mut h, 1),
                placed(&h, t, PlacedView::Moved, true),
                "{mode:?}: {what}"
            );
            assert_eq!(told(&mut h, 2), [], "{mode:?}: {what}: the other window");
        }
    }
}

/// Window 1 has auto workspace per repo on: its tab in `/b` was placed in repo `b`'s workspace, which window 2 shows,
/// and window 1 is back in its own. `b`'s workspace, and a closed session of it in `/b`. What the windows were sent so
/// far is taken.
fn beside_repo_b(mode: WindowModeView) -> (RouterHarness, WorkspaceId, witty_core::SessionId) {
    let mut cfg = config();
    recording_context(&mut cfg);
    let mut h = RouterHarness::new(cfg);
    h.attach(1, NEW);
    let prefs = |window_mode| {
        ClientMsg::SetPrefs(ClientPrefs {
            window_mode,
            auto_workspace_per_repo: true,
        })
    };
    let now = h.r.now;
    h.from(1, prefs(WindowModeView::Switcher), now);
    let own = shown(&h.r, 1).expect("a workspace");
    for probe in 0..2 {
        opens_in_b(&mut h);
        answers(&mut h, probe);
    }
    let b = shown(&h.r, 1).expect("a workspace");
    assert_ne!(
        b, own,
        "the tabs went to b's workspace, and the window with them"
    );
    let back = ClientMsg::SwitchWorkspace {
        to: AttachTo::Workspace(own.into()),
        launch: None,
    };
    h.from(1, back, now);
    h.attach(2, AttachTo::Workspace(b.into()));
    let tab = h.r.model.workspace(b).expect("b's").tabs[1].id.into();
    h.from(2, ClientMsg::CloseTab { tab }, now);
    let session = h.r.model.recently_closed()[0].id;
    h.from(1, prefs(mode), now);
    h.sent(1);
    h.sent(2);
    (h, b, session)
}

/// Window 1 launches a new tab in `/b`.
fn opens_in_b(h: &mut RouterHarness) {
    let spec = LaunchSpec {
        cwd: LaunchCwd::Path(WirePath::new("/b").expect("within the cap")),
        ..LaunchSpec::default()
    };
    let place = LaunchPlace::NewTab;
    let now = h.r.now;
    h.from(1, ClientMsg::Launch { spec, place }, now);
}

/// The context service answers probe `id`, for `/b`: repo `b`.
fn answers(h: &mut RouterHarness, id: u64) {
    let git = GitContext {
        repo: RepoId::new("/b/.git".to_owned()),
        repo_name: "b".to_owned(),
        worktree: Some("/b".to_owned()),
        branch: Branch::Unknown,
    };
    let answer = ContextAnswer {
        key: ContextKey::Probe(id),
        folder: ContextFolder::as_given("/b".to_owned()),
        ctx: TerminalContext { git: Some(git) },
    };
    let now = h.r.now;
    h.msg(RouterMsg::Context(answer), now);
}

#[test]
fn a_new_tab_placed_in_another_windows_workspace_was_not_moved() {
    for mode in MODES {
        for reopened in [false, true] {
            let (mut h, b, session) = beside_repo_b(mode);
            let before = h.r.model.workspace(b).expect("b's").terminals();
            if reopened {
                let reopen = ClientMsg::ReopenClosed {
                    session: session.into(),
                    rerun: false,
                    launch: None,
                };
                let now = h.r.now;
                h.from(1, reopen, now);
            } else {
                opens_in_b(&mut h);
            }
            answers(&mut h, 2);
            let after = h.r.model.workspace(b).expect("b's").terminals();
            let t = *after
                .iter()
                .find(|t| !before.contains(t))
                .expect("the tab went to b's workspace");
            assert_eq!(
                told(&mut h, 1),
                placed(&h, t, PlacedView::Opened, true),
                "{mode:?}, reopened: {reopened}"
            );
        }
    }
}

#[test]
fn nothing_is_said_when_it_is_in_view() {
    // Window mode: a window opens for it.
    for (what, moves) in PICKED.iter().chain(&OUT) {
        let (mut h, home) = home(WindowModeView::Window);
        let t = moves(&mut h, &home);
        let told = told(&mut h, 1);
        let [ServerMsg::OpenWindow { workspace }] = told.as_slice() else {
            panic!("{what}: {told:?}");
        };
        let to = WorkspaceId::from(*workspace);
        let there = h.r.model.workspace(to).expect("live").terminals();
        assert!(there.contains(&t), "{what}");
    }

    // A move that is followed: the window shows its destination.
    for mode in [WindowModeView::Switcher, WindowModeView::Single] {
        let (mut h, home) = home(mode);
        let own = shown(&h.r, 1);
        let git = GitContext {
            repo: RepoId::new("/b/.git".to_owned()),
            repo_name: "b".to_owned(),
            worktree: None,
            branch: Branch::Unknown,
        };
        let ctx = TerminalContext { git: Some(git) };
        let _ = h.r.model.set_context(home.pane, ctx);
        pane_to(&mut h, &home, WorkspaceTarget::Repo);
        assert_eq!(told(&mut h, 1), [], "{mode:?}");
        assert_ne!(shown(&h.r, 1), own, "{mode:?}: followed");
    }

    for mode in MODES {
        // Refused: the destination is full, and only that is said.
        let (mut h, home) = home(mode);
        while h.r.model.room(home.detached) > 0 {
            let _ = h.r.model.new_tab(home.detached, None);
        }
        tab_to(
            &mut h,
            &home,
            WorkspaceTarget::Existing(home.detached.into()),
        );
        let told_1 = told(&mut h, 1);
        assert!(
            matches!(told_1.as_slice(), [ServerMsg::Notice { text }] if text.contains("is full")),
            "{mode:?}: {told_1:?}"
        );
        let full = h.r.model.workspace(home.detached).expect("live");
        assert_eq!(full.terminals().len(), MAX_WORKSPACE_TERMINALS);

        // A drop another window claims: the user put it there.
        let (mut h, home) = self::home(mode);
        h.attach(2, NEW);
        h.sent(1);
        let tab = home.tab.into();
        let now = h.r.now;
        h.from(1, ClientMsg::DropTabOutside { tab }, now);
        h.from(2, ClientMsg::ClaimDroppedTab { tab, index: None }, now);
        assert_eq!(told(&mut h, 1), [], "{mode:?}");
        let to = shown(&h.r, 2).expect("window 2's");
        let there = h.r.model.workspace(to).expect("live").terminals();
        assert!(there.contains(&home.in_tab), "{mode:?}");
    }
}

/// Go to Workspace's message, `RaiseWorkspace`, after a move: a workspace no window shows comes to this one, or in
/// window mode to a new one; one another window shows raises that window.
#[test]
fn go_to_workspace_brings_it() {
    for mode in MODES {
        for elsewhere in [false, true] {
            let (mut h, home) = home(mode);
            let own = shown(&h.r, 1);
            let to = if elsewhere {
                h.attach(2, NEW);
                shown(&h.r, 2).expect("window 2's")
            } else {
                home.detached
            };
            tab_to(&mut h, &home, WorkspaceTarget::Existing(to.into()));
            h.sent(1);
            h.sent(2);
            let go = ClientMsg::RaiseWorkspace {
                workspace: to.into(),
                activation_token: None,
            };
            let now = h.r.now;
            h.from(1, go, now);
            let what = format!("{mode:?}, elsewhere: {elsewhere}");
            let told = told(&mut h, 1);
            let here = !elsewhere && mode.switches();
            assert_eq!(shown(&h.r, 1), if here { Some(to) } else { own }, "{what}");
            let opens = !elsewhere && !mode.switches();
            assert_eq!(
                opened(&told),
                if opens { vec![to] } else { vec![] },
                "{what}"
            );
            assert_eq!(told.len(), usize::from(opens), "{what}: {told:?}");
            assert_eq!(raised(&h.sent(2)), elsewhere, "{what}");
        }
    }
}

/// A window that shows only the Overview opens none for a move, in window mode either.
#[test]
fn a_move_out_of_sight_from_an_overview_window_is_told() {
    for mode in MODES {
        let (mut h, home) = home(WindowModeView::Window);
        h.attach(3, AttachTo::Overview);
        says(&mut h, 3, mode);
        h.sent(3);
        let (tab, to) = (home.tab.into(), WorkspaceTarget::New);
        let now = h.r.now;
        h.from(3, ClientMsg::MoveTabToWorkspace { tab, to }, now);
        assert_eq!(
            told(&mut h, 3),
            placed(&h, home.in_tab, PlacedView::Moved, false),
            "{mode:?}"
        );
        assert_eq!(shown(&h.r, 3), None, "{mode:?}: the window shows it");
    }
}

#[test]
fn after_an_abort_detached_repo_tabs_stay_in_the_visible_origin() {
    for mode in MODES {
        for reopen in [false, true] {
            let (mut h, b, session) = beside_repo_b(mode);
            let now = h.r.now;
            h.from(2, ClientMsg::Detach, now);
            let own = shown(&h.r, 1).unwrap();
            let before = h.r.model.workspace(own).unwrap().tabs.len();
            if reopen {
                h.from(
                    1,
                    ClientMsg::ReopenClosed {
                        session: session.into(),
                        rerun: false,
                        launch: None,
                    },
                    now,
                );
            }
            let _peer = h.handoff();
            if reopen {
                // The context reply waits through the upgrade, the tab
                // is placed only after the window learned of the abort.
                answers(&mut h, 2);
            }
            h.fail_handoff();
            if !reopen {
                opens_in_b(&mut h);
                answers(&mut h, 2);
            }
            assert_eq!(shown(&h.r, 1), Some(own), "{mode:?}");
            assert_eq!(h.r.model.workspace(own).unwrap().tabs.len(), before + 1);
            assert_eq!(h.r.model.workspace(b).unwrap().tabs.len(), 1);
            assert_eq!(h.r.model.recently_closed().is_empty(), reopen);
            let sent = told(&mut h, 1);
            assert_eq!(opened(&sent), []);
            assert!(
                sent.iter().any(|m| matches!(m, ServerMsg::Notice { .. })),
                "{sent:?}"
            );
        }
    }
}

#[test]
fn an_aborted_upgrade_does_not_reopen_a_session_unseen_after_its_window_ended() {
    for answered in [false, true] {
        for detach in [false, true] {
            let (mut h, b, session) = beside_repo_b(WindowModeView::Window);
            let now = h.r.now;
            let own = shown(&h.r, 1).unwrap();
            h.from(2, ClientMsg::Detach, now);
            h.from(
                1,
                ClientMsg::ReopenClosed {
                    session: session.into(),
                    rerun: false,
                    launch: None,
                },
                now,
            );
            let _peer = h.handoff();
            if answered {
                answers(&mut h, 2);
            }
            let close = if detach {
                // A detach passes through the overlay, an end waits for replay.
                ClientMsg::Detach
            } else {
                ClientMsg::EndWorkspace {
                    workspace: own.into(),
                }
            };
            h.from(1, close, now);
            h.fail_handoff();
            if !answered {
                answers(&mut h, 2);
            }
            assert_eq!(shown(&h.r, 1), None);
            assert_eq!(h.r.model.workspace(b).unwrap().tabs.len(), 1);
            assert!(h.r.model.recently_closed().iter().any(|r| r.id == session));
        }
    }
}

#[test]
fn the_tray_does_not_consume_a_reopen_it_cannot_show_after_an_abort() {
    let (mut h, _, session) = beside_repo_b(WindowModeView::Single);
    let now = h.r.now;
    h.from(2, ClientMsg::Detach, now);
    h.attach(3, AttachTo::Tray { launch_token: None });
    let _peer = h.handoff();
    h.fail_handoff();
    let own = shown(&h.r, 1);
    h.from(
        3,
        ClientMsg::ReopenClosed {
            session: session.into(),
            rerun: false,
            launch: None,
        },
        now,
    );
    assert!(h.r.model.recently_closed().iter().any(|r| r.id == session));
    assert_eq!(shown(&h.r, 1), own);
}

#[test]
fn a_move_held_before_the_abort_does_not_move_a_tab_out_of_sight() {
    let (mut h, home) = home(WindowModeView::Window);
    let own = shown(&h.r, 1);
    let _peer = h.handoff();
    tab_to(&mut h, &home, WorkspaceTarget::New);
    h.fail_handoff();
    assert_eq!(h.r.model.workspace_of(home.in_tab), own);
}

#[test]
fn after_an_abort_a_repo_that_has_no_workspace_gets_no_detached_tab() {
    let (mut h, b, _) = beside_repo_b(WindowModeView::Switcher);
    let now = h.r.now;
    let own = shown(&h.r, 1).unwrap();
    h.from(
        2,
        ClientMsg::EndWorkspace {
            workspace: b.into(),
        },
        now,
    );
    let _peer = h.handoff();
    h.fail_handoff();
    opens_in_b(&mut h);
    answers(&mut h, 2);
    assert_eq!(h.r.model.workspaces().count(), 1);
    assert_eq!(h.r.model.workspace(own).unwrap().tabs.len(), 2);
}

#[test]
fn an_empty_window_can_reopen_a_session_held_during_the_upgrade() {
    let (mut h, _, session) = beside_repo_b(WindowModeView::Window);
    h.attach(3, AttachTo::Overview);
    let _peer = h.handoff();
    h.from(
        3,
        ClientMsg::ReopenClosed {
            session: session.into(),
            rerun: false,
            launch: None,
        },
        h.r.now,
    );
    h.fail_handoff();
    assert!(shown(&h.r, 3).is_some());
    assert_eq!(h.r.model.recently_closed(), []);
}

#[test]
fn an_empty_window_cannot_hide_another_windows_tab_after_an_abort() {
    let (mut h, home) = home(WindowModeView::Window);
    let own = shown(&h.r, 1);
    h.attach(3, AttachTo::Overview);
    let _peer = h.handoff();
    h.fail_handoff();
    h.from(
        3,
        ClientMsg::MoveTabToNewWindow {
            tab: home.tab.into(),
        },
        h.r.now,
    );
    assert_eq!(h.r.model.workspace_of(home.in_tab), own);
}

#[test]
fn a_directory_workspace_receives_tabs_from_an_external_worktree_with_auto_off() {
    let mut h = RouterHarness::new(config());
    h.attach(1, AttachTo::Default);
    let now = h.r.now;
    h.from(
        1,
        ClientMsg::SetPrefs(ClientPrefs {
            window_mode: WindowModeView::Switcher,
            auto_workspace_per_repo: false,
        }),
        now,
    );
    let own = h.r.connections.workspace_of(1.into()).unwrap();
    h.from(
        1,
        ClientMsg::CreateWorkspaceIn {
            directory: WirePath::new("/b").unwrap(),
            name: Some(WireName::cut("Project")),
            launch: None,
        },
        now,
    );
    let ws = h.r.connections.workspace_of(1.into()).unwrap();
    assert_ne!(ws, own);
    answers(&mut h, 0);
    let wk = h.r.model.workspace(ws).unwrap();
    assert_eq!(wk.directory.as_deref(), Some("/b"));
    let (list, _) =
        super::workspaces::workspace_summaries(&h.r.model, &std::collections::BTreeMap::new());
    let entry = list.iter().find(|entry| entry.id == ws.into()).unwrap();
    assert_eq!(entry.directory.as_deref(), Some("/b"));
    assert_eq!(wk.name, "Project");
    assert_eq!(wk.repo.as_ref().unwrap().as_str(), "/b/.git");
    h.from(
        1,
        ClientMsg::SwitchWorkspace {
            to: AttachTo::Workspace(own.into()),
            launch: None,
        },
        now,
    );
    let path = "/elsewhere/feature/sub";
    h.from(
        1,
        ClientMsg::Launch {
            spec: LaunchSpec {
                cwd: LaunchCwd::Path(WirePath::new(path).unwrap()),
                ..LaunchSpec::default()
            },
            place: LaunchPlace::NewTab,
        },
        now,
    );
    h.msg(
        RouterMsg::Context(ContextAnswer {
            key: ContextKey::Probe(1),
            folder: ContextFolder::as_given(path.to_owned()),
            ctx: TerminalContext {
                git: Some(GitContext {
                    repo: RepoId::new("/b/.git".to_owned()),
                    repo_name: "b".into(),
                    worktree: Some("/elsewhere/feature".into()),
                    branch: Branch::Unknown,
                }),
            },
        }),
        now,
    );
    assert_eq!(h.r.connections.workspace_of(1.into()), Some(ws));
    assert_eq!(h.r.model.workspace(ws).unwrap().tabs.len(), 2);
    assert_eq!(h.r.model.workspace(own).unwrap().tabs.len(), 1);
}
