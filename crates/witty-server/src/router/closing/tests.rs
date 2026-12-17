//! `CloseUnlessRunning`: what it looks at (the terminals now, the scratch terminal with the last tab, all of its tabs
//! together), where it reaches, and what each kind of connection gets.

use witty_core::{TabId, TerminalId, WindowId, WorkspaceId};
use witty_protocol::{AttachTo, ClientMsg, CloseTarget, ServerMsg, WireVec, WorkspaceTarget};

use crate::router::status::running_tests::{one_shell, poll};
use crate::router::test_support::{RouterHarness, config};

/// The workspace window `n` shows.
fn workspace_of(h: &RouterHarness, n: u64) -> WorkspaceId {
    let shown = h.r.connections.workspace_of(WindowId::from(n));
    shown.expect("a window with a workspace")
}

/// Workspace `ws`'s tabs, each with its first terminal, in order; empty when it is gone.
fn tabs(h: &RouterHarness, ws: WorkspaceId) -> Vec<(TabId, TerminalId)> {
    h.r.model.workspace(ws).map_or_default(|wk| {
        let first = |t: &witty_core::Tab| (t.id, t.layout.terminals()[0]);
        wk.tabs.iter().map(first).collect()
    })
}

/// Window `n` sends `msg`, in a turn with no poll: at the last turn's `now`.
fn send(h: &mut RouterHarness, n: u64, msg: ClientMsg) {
    let now = h.r.now;
    h.from(n, msg, now);
}

/// Puts a program in front of `t`'s shell, or the shell again.
fn runs(h: &RouterHarness, t: TerminalId, program: bool) {
    let shell = h.r.terminals.get(t).expect("its terminal").shell_pid();
    h.terminal(t)
        .set_foreground(Some(shell + u32::from(program)));
}

fn terminal(t: TerminalId) -> CloseTarget {
    CloseTarget::Terminal(t.into())
}

fn tab_list(tabs: &[TabId]) -> CloseTarget {
    CloseTarget::Tabs(WireVec::cut(tabs.iter().map(|&t| t.into()).collect()))
}

/// Window `n` asks to close `target`: the answer, `(own, scratch)`, or `None` when none came. An answer names the
/// target as asked.
fn close(h: &mut RouterHarness, n: u64, target: &CloseTarget) -> Option<(bool, bool)> {
    let _ = h.sent(n);
    send(h, n, ClientMsg::CloseUnlessRunning(target.clone()));
    let mut answers = h.sent(n).into_iter().filter_map(|m| match m {
        ServerMsg::CloseAsks {
            target: named,
            own,
            scratch,
        } => {
            assert_eq!(&named, target);
            Some((own, scratch))
        }
        _ => None,
    });
    let answer = answers.next();
    assert_eq!(answers.next(), None, "one answer");
    answer
}

#[test]
fn a_program_started_since_the_last_poll_is_asked_about() {
    for by_tab in [true, false] {
        let (mut h, t) = one_shell();
        let ws = workspace_of(&h, 1);
        let before = tabs(&h, ws);
        poll(&mut h);
        runs(&h, t, true);
        assert!(!h.r.running(t), "the last poll saw the shell");

        let target = if by_tab {
            tab_list(&[before[0].0])
        } else {
            terminal(t)
        };
        assert_eq!(close(&mut h, 1, &target), Some((true, false)), "{target:?}");
        assert_eq!(tabs(&h, ws), before, "{target:?}: it stays");
    }
}

#[test]
fn a_program_that_just_ended_is_not_asked_about() {
    for by_tab in [true, false] {
        let (mut h, t) = one_shell();
        let ws = workspace_of(&h, 1);
        let tab = tabs(&h, ws)[0].0;
        send(&mut h, 1, ClientMsg::NewTab { cwd_from: None });
        runs(&h, t, true);
        poll(&mut h);
        runs(&h, t, false);
        assert!(h.r.running(t), "the last poll saw the program");

        let target = if by_tab {
            tab_list(&[tab])
        } else {
            terminal(t)
        };
        assert_eq!(close(&mut h, 1, &target), None, "{target:?}");
        assert!(h.r.model.terminal(t).is_none(), "{target:?}: it closed");
        assert_eq!(tabs(&h, ws).len(), 1, "{target:?}: only it");
    }
}

/// The last tab takes the scratch terminal with it, so both are looked at; with another tab left, the scratch terminal
/// stays and is not.
#[test]
fn closing_the_last_tab_asks_for_the_scratch_terminal() {
    for another_tab in [false, true] {
        for (own, scratch) in [(false, false), (true, false), (false, true), (true, true)] {
            for by_tab in [true, false] {
                let case = format!("{another_tab} {own} {scratch} {by_tab}");
                let (mut h, t) = one_shell();
                let ws = workspace_of(&h, 1);
                let tab = tabs(&h, ws)[0].0;
                if another_tab {
                    send(&mut h, 1, ClientMsg::NewTab { cwd_from: None });
                }
                send(&mut h, 1, ClientMsg::ToggleScratch);
                let s = h.r.model.workspace(ws).and_then(|wk| wk.scratch);
                let s = s.expect("a scratch terminal").terminal;
                runs(&h, t, own);
                runs(&h, s, scratch);

                let target = if by_tab {
                    tab_list(&[tab])
                } else {
                    terminal(t)
                };
                let ended = scratch && !another_tab;
                let asks = (own || ended).then_some((own, ended));
                assert_eq!(close(&mut h, 1, &target), asks, "{case}");
                assert_eq!(h.r.model.terminal(t).is_some(), asks.is_some(), "{case}");
                let stays = asks.is_some() || another_tab;
                assert_eq!(h.r.model.terminal(s).is_some(), stays, "{case}");
            }
        }
    }
}

#[test]
fn close_other_tabs_closes_all_or_none() {
    let (mut h, _) = one_shell();
    let ws = workspace_of(&h, 1);
    for _ in 0..2 {
        send(&mut h, 1, ClientMsg::NewTab { cwd_from: None });
    }
    let before = tabs(&h, ws);
    let (kept, others) = (before[0], [before[1].0, before[2].0]);
    runs(&h, before[2].1, true);
    assert_eq!(
        close(&mut h, 1, &tab_list(&others)),
        Some((true, false)),
        "the third is busy"
    );
    assert_eq!(tabs(&h, ws), before, "none closed");

    runs(&h, before[2].1, false);
    assert_eq!(close(&mut h, 1, &tab_list(&others)), None);
    assert_eq!(tabs(&h, ws), [kept], "all closed");
}

/// Windows 1 (one tab) and 2 (two tabs), and window 3, which shows only the Overview.
fn three_windows() -> RouterHarness {
    let mut h = RouterHarness::new(config());
    h.attach(1, AttachTo::Default);
    h.attach(2, AttachTo::Default);
    h.attach(3, AttachTo::Overview);
    send(&mut h, 2, ClientMsg::NewTab { cwd_from: None });
    h
}

/// A row of the Overview names a terminal in any workspace, from a window and from an empty one.
#[test]
fn a_terminal_of_another_windows_workspace_is_checked() {
    for from in [1, 3] {
        let mut h = three_windows();
        let theirs = workspace_of(&h, 2);
        let before = tabs(&h, theirs);
        let t = before[0].1;
        runs(&h, t, true);
        assert_eq!(close(&mut h, from, &terminal(t)), Some((true, false)));
        assert_eq!(tabs(&h, theirs), before, "from window {from}");
        runs(&h, t, false);
        assert_eq!(close(&mut h, from, &terminal(t)), None);
        assert_eq!(tabs(&h, theirs), before[1..], "from window {from}");
    }
}

/// The window drew its tabs, then one moved to another window before the close arrived: the tab is still checked, and
/// closed, where it is now; what it leaves there decides about the scratch terminal.
#[test]
fn a_tab_that_moved_is_checked_where_it_is() {
    let mut h = three_windows();
    let (ours, theirs) = (workspace_of(&h, 1), workspace_of(&h, 2));
    let drawn = tabs(&h, theirs);
    let close_both = tab_list(&[drawn[0].0, drawn[1].0]);
    let moves = ClientMsg::MoveTabToWorkspace {
        tab: drawn[0].0.into(),
        to: WorkspaceTarget::Existing(ours.into()),
    };
    send(&mut h, 2, moves);
    assert_eq!(h.r.model.workspace_of_tab(drawn[0].0), Some(ours));

    runs(&h, drawn[0].1, true);
    assert_eq!(close(&mut h, 2, &close_both), Some((true, false)));
    assert_eq!(tabs(&h, theirs), drawn[1..], "none closed");

    runs(&h, drawn[0].1, false);
    assert_eq!(close(&mut h, 2, &close_both), None);
    assert_eq!(tabs(&h, theirs), [], "the workspace it left ended");
    assert_eq!(tabs(&h, ours).len(), 1, "the moved tab closed");
}

/// A target gone meanwhile (another window closed it) is skipped; the rest is checked and closed.
#[test]
fn an_unknown_target_changes_nothing() {
    let mut h = three_windows();
    let ws = workspace_of(&h, 2);
    let before = tabs(&h, ws);
    let gone = TabId::from(700);
    for target in [
        terminal(TerminalId::from(700)),
        tab_list(&[gone]),
        tab_list(&[]),
    ] {
        assert_eq!(close(&mut h, 2, &target), None, "{target:?}");
        assert_eq!(tabs(&h, ws), before, "{target:?}");
    }

    let with_gone = tab_list(&[gone, before[0].0]);
    runs(&h, before[0].1, true);
    assert_eq!(close(&mut h, 2, &with_gone), Some((true, false)));
    runs(&h, before[0].1, false);
    assert_eq!(close(&mut h, 2, &with_gone), None);
    assert_eq!(tabs(&h, ws), before[1..]);
}

#[test]
fn the_tray_cannot_close() {
    let mut h = three_windows();
    h.attach(4, AttachTo::Tray { launch_token: None });
    let ws = workspace_of(&h, 2);
    let before = tabs(&h, ws);
    for busy in [false, true] {
        runs(&h, before[0].1, busy);
        for target in [terminal(before[0].1), tab_list(&[before[0].0])] {
            assert_eq!(close(&mut h, 4, &target), None, "{target:?}");
            assert_eq!(tabs(&h, ws), before, "{target:?}");
        }
    }
}
