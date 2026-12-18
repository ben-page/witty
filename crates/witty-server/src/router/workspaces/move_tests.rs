//! Moves and raises the server refuses or sends on, where a window can be wrong about what is there: a workspace
//! that is gone, a lone tab or pane, and a window in window mode.

use witty_core::{TabId, TerminalId, WorkspaceId};
use witty_protocol::{AttachTo, ClientMsg, ServerMsg, WindowModeView, WorkspaceTarget};

use crate::router::single_window_tests::{NEW, TRAY, detached, opened, says, shown};
use crate::router::test_support::{RouterHarness, config};

/// Every workspace and the terminals it holds, in id order.
fn held(h: &RouterHarness) -> Vec<(WorkspaceId, Vec<TerminalId>)> {
    let each = |wk: &witty_core::Workspace| (wk.id, wk.terminals());
    h.r.model.workspaces().map(each).collect()
}

/// Workspace `ws` ends, asked for by window `n`.
fn ends(h: &mut RouterHarness, n: u64, ws: WorkspaceId) {
    let now = h.r.now;
    h.from(
        n,
        ClientMsg::EndWorkspace {
            workspace: ws.into(),
        },
        now,
    );
    assert!(h.r.model.workspace(ws).is_none(), "the workspace is open");
}

/// Window 1 in `mode` shows a workspace of one tab and one terminal, beside a detached workspace. What the window was
/// sent so far is taken.
fn alone(mode: WindowModeView) -> (RouterHarness, WorkspaceId, WorkspaceId) {
    let mut h = RouterHarness::new(config());
    let (detached, _) = detached(&mut h);
    h.attach(1, NEW);
    says(&mut h, 1, mode);
    h.sent(1);
    let own = shown(&h.r, 1).expect("a workspace");
    (h, own, detached)
}

/// The one tab of workspace `ws`, and its terminal.
fn only(h: &RouterHarness, ws: WorkspaceId) -> (TabId, TerminalId) {
    let tabs = &h.r.model.workspace(ws).expect("open").tabs;
    assert_eq!(tabs.len(), 1, "one tab");
    (tabs[0].id, tabs[0].terminals()[0])
}

#[test]
fn raising_an_unknown_workspace_does_nothing() {
    let (mut h, _, closed) = alone(WindowModeView::Window);
    ends(&mut h, 1, closed);
    h.attach(2, AttachTo::Overview);
    h.attach(TRAY, AttachTo::Tray { launch_token: None });
    for n in [1, 2, TRAY] {
        h.sent(n);
    }
    let before = (held(&h), shown(&h.r, 1), shown(&h.r, 2));
    let never = WorkspaceId::from(9999);
    for (n, ws) in [1, 2, TRAY]
        .into_iter()
        .flat_map(|n| [(n, never), (n, closed)])
    {
        let raise = ClientMsg::RaiseWorkspace {
            workspace: ws.into(),
            activation_token: None,
        };
        let now = h.r.now;
        h.from(n, raise, now);
        for m in [1, 2, TRAY] {
            assert_eq!(h.sent(m), [], "window {n} raised {ws:?}: window {m}");
        }
        assert_eq!(
            (held(&h), shown(&h.r, 1), shown(&h.r, 2)),
            before,
            "window {n} raised {ws:?}"
        );
    }
}

#[test]
fn moving_the_only_pane_changes_nothing() {
    for mode in [WindowModeView::Window, WindowModeView::Switcher] {
        let (mut h, own, detached) = alone(mode);
        let (_, term) = only(&h, own);
        let before = held(&h);
        let targets = [
            WorkspaceTarget::New,
            WorkspaceTarget::Existing(detached.into()),
        ];
        for to in targets {
            let now = h.r.now;
            let term = term.into();
            h.from(
                1,
                ClientMsg::MoveTerminalToWorkspace {
                    term,
                    to: to.clone(),
                },
                now,
            );
            assert_eq!(held(&h), before, "{mode:?}: {to:?}");
            assert_eq!(h.sent(1), [], "{mode:?}: {to:?}");
        }
    }
}

/// Window 1 shows two tabs: the first and the second's lone terminal; and a detached workspace. The tab and terminal
/// that move, and the window's workspace.
fn two_tabs(mode: WindowModeView) -> (RouterHarness, WorkspaceId, WorkspaceId, TabId, TerminalId) {
    let (mut h, own, detached) = alone(mode);
    let now = h.r.now;
    h.from(1, ClientMsg::NewTab { cwd_from: None }, now);
    h.sent(1);
    let tabs = &h.r.model.workspace(own).expect("open").tabs;
    let (tab, term) = (tabs[1].id, tabs[1].terminals()[0]);
    (h, own, detached, tab, term)
}

#[test]
fn moving_to_a_workspace_that_closed_changes_nothing() {
    let (mut h, _, closed, tab, term) = two_tabs(WindowModeView::Switcher);
    ends(&mut h, 1, closed);
    h.sent(1);
    let before = held(&h);
    let to = WorkspaceTarget::Existing(closed.into());
    let now = h.r.now;
    h.from(
        1,
        ClientMsg::MoveTabToWorkspace {
            tab: tab.into(),
            to: to.clone(),
        },
        now,
    );
    h.from(
        1,
        ClientMsg::MoveTerminalToWorkspace {
            term: term.into(),
            to,
        },
        now,
    );
    assert_eq!(held(&h), before, "the tab left");
    let sent = h.sent(1);
    assert!(
        !sent.iter().any(|m| matches!(m, ServerMsg::Placed { .. })),
        "{sent:?}"
    );
}

#[test]
fn a_move_to_a_detached_workspace_in_window_mode_opens_it() {
    for tab_moves in [true, false] {
        let (mut h, _, detached, tab, term) = two_tabs(WindowModeView::Window);
        let to = WorkspaceTarget::Existing(detached.into());
        let now = h.r.now;
        if tab_moves {
            h.from(
                1,
                ClientMsg::MoveTabToWorkspace {
                    tab: tab.into(),
                    to,
                },
                now,
            );
        } else {
            let term = term.into();
            h.from(1, ClientMsg::MoveTerminalToWorkspace { term, to }, now);
        }
        let sent = h.sent(1);
        assert_eq!(opened(&sent), [detached], "a tab: {tab_moves}: {sent:?}");
        assert!(
            !sent.iter().any(|m| matches!(m, ServerMsg::Placed { .. })),
            "a tab: {tab_moves}: {sent:?}"
        );
        let there = h.r.model.workspace(detached).expect("open").terminals();
        assert!(there.contains(&term), "a tab: {tab_moves}: it did not move");
    }
}

#[test]
fn moving_the_last_tab_to_a_parked_workspace_shows_the_destination() {
    for mode in [
        WindowModeView::Single,
        WindowModeView::Switcher,
        WindowModeView::Window,
    ] {
        let (mut h, own, to) = alone(mode);
        let (tab, term) = only(&h, own);
        let now = h.r.now;
        h.from(
            1,
            ClientMsg::MoveTabToWorkspace {
                tab: tab.into(),
                to: WorkspaceTarget::Existing(to.into()),
            },
            now,
        );
        assert!(h.r.model.workspace(own).is_none());
        assert_eq!(shown(&h.r, 1), Some(to));
        assert!(h.r.model.workspace(to).unwrap().terminals().contains(&term));
    }
}

#[test]
fn freeform_switches_keep_membership_and_move_without_swapping() {
    let mut h = RouterHarness::new(config());
    for n in [1, 2] {
        h.attach(n, NEW);
        says(&mut h, n, WindowModeView::Switcher);
    }
    let now = h.r.now;
    let first = shown(&h.r, 1).unwrap();
    let second = shown(&h.r, 2).unwrap();
    h.from(
        1,
        ClientMsg::SwitchWorkspace {
            to: NEW,
            launch: None,
        },
        now,
    );
    let third = shown(&h.r, 1).unwrap();
    let before = held(&h);
    assert_eq!(
        h.r.model.workspace(first).unwrap().parked_in,
        Some(1.into())
    );
    assert_eq!(h.r.model.available_workspace(2.into()), None);
    h.from(
        2,
        ClientMsg::MoveWorkspace {
            workspace: third.into(),
            new_window: false,
        },
        now,
    );
    assert_eq!(shown(&h.r, 1), Some(first));
    assert_eq!(shown(&h.r, 2), Some(third));
    assert_eq!(
        h.r.model.workspace(second).unwrap().parked_in,
        Some(2.into())
    );
    assert_eq!(held(&h), before);
    h.from(
        2,
        ClientMsg::MoveWorkspace {
            workspace: third.into(),
            new_window: true,
        },
        now,
    );
    assert_eq!(opened(&h.sent(2)), [third]);
    assert_eq!(shown(&h.r, 2), Some(second));
    h.attach(3, AttachTo::Workspace(third.into()));
    assert_eq!(shown(&h.r, 3), Some(third));
    assert_eq!(held(&h), before);
}

#[test]
fn mode_changes_group_then_separate_existing_workspaces() {
    let mut h = RouterHarness::new(config());
    for n in [1, 2] {
        h.attach(n, NEW);
        says(&mut h, n, WindowModeView::Switcher);
    }
    let before = held(&h);
    for n in [1, 2] {
        says(&mut h, n, WindowModeView::Single);
    }
    let windows = h.r.connections.window_ids();
    assert_eq!(windows.len(), 1);
    let w = windows[0];
    assert!(
        h.r.model
            .workspaces()
            .all(|wk| wk.shown_in.or(wk.parked_in) == Some(w))
    );
    says(&mut h, w.get(), WindowModeView::Window);
    assert_eq!(opened(&h.sent(w.get())).len(), 1);
    assert_eq!(held(&h), before);
}
