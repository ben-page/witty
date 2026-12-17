//! Invariant 7: a full workspace refuses every new terminal and changes nothing, while what adds none still works.

use crate::ids::{SessionId, TabId, TerminalId, WorkspaceId};
use crate::layout::SplitDir;
use crate::lifecycle::test_support::{ctx, first_terminal, spawned, w};
use crate::lifecycle::{Effect, Model, WorkspaceDest};
use crate::model::{Launch, MAX_WORKSPACE_TERMINALS, Workspace};
use crate::session::SessionRecord;
use crate::time::UnixSeconds;

const NOW: UnixSeconds = UnixSeconds(5);

/// A workspace shown in window 1, filled with one-terminal tabs to the cap.
fn full() -> (Model, WorkspaceId) {
    let mut m = Model::new(vec![]);
    let (ws, _) = m.attach_window(w(1)).unwrap();
    for _ in 1..MAX_WORKSPACE_TERMINALS {
        m.new_tab(ws, None);
    }
    assert_eq!(m.room(ws), 0);
    (m, ws)
}

/// Everything a refusal must leave as it was: every workspace, every live terminal, and Recently closed.
fn snapshot(m: &Model) -> (Vec<Workspace>, Vec<TerminalId>, Vec<SessionRecord>) {
    (
        m.workspaces().cloned().collect(),
        m.terminals.keys().copied().collect(),
        m.recently_closed().to_vec(),
    )
}

fn refused(ws: WorkspaceId) -> Vec<Effect> {
    vec![Effect::WorkspaceFull(ws)]
}

fn tab_count(m: &Model, ws: WorkspaceId) -> usize {
    m.workspace(ws).unwrap().tabs.len()
}

/// The id of the last tab of `ws`.
fn last_tab(m: &Model, ws: WorkspaceId) -> TabId {
    m.workspace(ws).unwrap().tabs.last().unwrap().id
}

#[test]
fn a_full_workspace_refuses_every_new_terminal() {
    let (mut m, ws) = full();
    let before = snapshot(&m);
    assert_eq!(m.terminals.len(), MAX_WORKSPACE_TERMINALS);
    assert_eq!(tab_count(&m, ws), MAX_WORKSPACE_TERMINALS);

    assert_eq!(m.new_tab(ws, None), refused(ws));
    let launch = Launch {
        command: vec!["claude".into()],
        ..Launch::default()
    };
    assert_eq!(m.new_tab_with(ws, Some("/p".into()), launch), refused(ws));
    let t = first_terminal(&m, ws);
    assert_eq!(m.split(ws, t, SplitDir::Right, None), refused(ws));
    assert_eq!(m.toggle_scratch(ws, None), refused(ws));

    assert_eq!(snapshot(&m), before);
    assert_eq!(m.terminals.len(), MAX_WORKSPACE_TERMINALS);
    assert_eq!(tab_count(&m, ws), MAX_WORKSPACE_TERMINALS);
}

#[test]
fn a_closed_terminal_makes_room_for_one() {
    let (mut m, ws) = full();
    let t = first_terminal(&m, ws);
    m.close_terminal(t, NOW);
    assert_eq!(m.room(ws), 1);
    assert_eq!(spawned(&m.new_tab(ws, None)).len(), 1);
    assert_eq!(m.new_tab(ws, None), refused(ws));
}

#[test]
fn what_adds_no_terminal_still_works_when_full() {
    // A scratch terminal made before the workspace filled still toggles.
    let mut m = Model::new(vec![]);
    let (ws, _) = m.attach_window(w(1)).unwrap();
    m.toggle_scratch(ws, None);
    let t = first_terminal(&m, ws);
    let pane = spawned(&m.split(ws, t, SplitDir::Right, None))[0];
    while m.room(ws) > 0 {
        m.new_tab(ws, None);
    }
    assert_eq!(m.toggle_scratch(ws, None), [Effect::WorkspaceChanged(ws)]);
    assert!(m.workspace(ws).unwrap().scratch.is_some_and(|s| !s.shown));

    // Promoting a pane or the scratch terminal moves a terminal within the workspace.
    assert_eq!(m.promote_pane(ws, pane), [Effect::WorkspaceChanged(ws)]);
    assert_eq!(m.promote_scratch(ws), [Effect::WorkspaceChanged(ws)]);
    assert_eq!(m.room(ws), 0);
    assert!(m.workspace(ws).unwrap().scratch.is_none());
}

#[test]
fn reopening_into_a_full_workspace_keeps_the_record() {
    let (mut m, ws) = full();
    m.close_terminal(first_terminal(&m, ws), NOW);
    m.new_tab(ws, None);
    let sid: SessionId = m.recently_closed()[0].id;
    let before = snapshot(&m);
    assert_eq!(m.reopen_closed(ws, sid, true, None), refused(ws));
    assert_eq!(snapshot(&m), before);
    assert!(m.recently_closed().iter().any(|r| r.id == sid));
}

#[test]
fn a_tab_moves_only_into_room_for_all_its_terminals() {
    let (mut m, a) = full();
    m.close_terminal(first_terminal(&m, a), NOW);
    assert_eq!(m.room(a), 1);
    // `b`: a two-pane tab, then a one-pane tab.
    let (b, _) = m.attach_window(w(2)).unwrap();
    let t = first_terminal(&m, b);
    m.split(b, t, SplitDir::Down, None);
    let two_panes = m.workspace(b).unwrap().tabs[0].id;
    m.new_tab(b, None);
    let one_pane = last_tab(&m, b);

    let before = snapshot(&m);
    assert_eq!(
        m.move_tab_to_workspace(b, two_panes, a, None, NOW),
        refused(a)
    );
    assert_eq!(snapshot(&m), before);
    assert_eq!(
        m.move_tab_to(b, two_panes, WorkspaceDest::Existing(a), NOW),
        Some((a, refused(a)))
    );
    assert_eq!(snapshot(&m), before);

    let fx = m.move_tab_to_workspace(b, one_pane, a, None, NOW);
    assert!(fx.contains(&Effect::WorkspaceChanged(a)), "{fx:?}");
    assert_eq!(last_tab(&m, a), one_pane);
    assert_eq!(m.room(a), 0);
}

/// A detached workspace of repo `/r/witty`, filled to the cap.
fn full_repo_workspace(m: &mut Model) -> WorkspaceId {
    let git = ctx("/r/witty").git.unwrap();
    let (ws, _) = m.new_tab_in_repo(&git, None, Launch::default(), NOW);
    while m.room(ws) > 0 {
        m.new_tab(ws, None);
    }
    ws
}

#[test]
fn a_terminal_moved_to_a_full_repo_workspace_stays_put() {
    let mut m = Model::new(vec![]);
    let (a, _) = m.attach_window(w(1)).unwrap();
    let t = spawned(&m.new_tab(a, None))[0];
    let repo = full_repo_workspace(&mut m);
    assert!(m.set_context(t, ctx("/r/witty")).is_some());
    let before = snapshot(&m);
    assert_eq!(
        m.move_terminal_to_workspace(t, WorkspaceDest::Repo, NOW),
        Some((repo, refused(repo)))
    );
    assert_eq!(snapshot(&m), before);
}

#[test]
fn a_new_or_reopened_tab_in_a_full_repo_workspace_is_refused() {
    let mut m = Model::new(vec![]);
    let (a, _) = m.attach_window(w(1)).unwrap();
    let t = spawned(&m.new_tab(a, None))[0];
    m.close_terminal(t, NOW);
    let sid = m.recently_closed()[0].id;
    let repo = full_repo_workspace(&mut m);
    let git = ctx("/r/witty").git.unwrap();
    let before = snapshot(&m);
    assert_eq!(
        m.new_tab_in_repo(&git, None, Launch::default(), NOW),
        (repo, refused(repo))
    );
    assert_eq!(
        m.reopen_closed_in_repo(&git, sid, false, None, NOW),
        Some((repo, refused(repo)))
    );
    assert_eq!(snapshot(&m), before);
}
