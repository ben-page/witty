#![allow(clippy::assert_is_empty)]
use super::*;
use crate::lifecycle::test_support::{first_terminal, spawned, two_windows, w};
use crate::{GitPage, UnixSeconds};

const NOW: UnixSeconds = UnixSeconds(11);

#[test]
fn open_git_is_local_to_the_workspace_and_creates_no_terminal() {
    let (mut m, a, b) = two_windows();
    m.select_tab(a, 0);
    let source = first_terminal(&m, a);
    let before = m.workspace(a).unwrap().terminals();
    let target = GitTab::new(Some("/one".into()), Some(source));
    assert_eq!(
        m.open_git(a, target.clone(), false),
        [Effect::WorkspaceChanged(a)]
    );
    let wk = m.workspace(a).unwrap();
    assert_eq!(wk.terminals(), before);
    assert_eq!(wk.active_tab, 1);
    let tab = wk.tabs[1].id;
    assert_eq!(wk.tabs[1].git(), Some(&target));
    assert_eq!(wk.tabs[1].focused(), None);
    m.rename_tab(a, tab, Some("Review".into()));
    m.set_git_page(a, tab, GitPage::History);
    m.select_tab(a, 2);
    m.open_git(a, target.clone(), false);
    let wk = m.workspace(a).unwrap();
    assert_eq!(wk.active_tab, 1);
    assert_eq!(wk.tabs.len(), 3);
    assert_eq!(wk.tabs[1].id, tab);
    assert_eq!(wk.tabs[1].git().unwrap().page, GitPage::History);
    assert_eq!(wk.tabs[1].custom_title.as_deref(), Some("Review"));
    m.open_git(a, target.clone(), true);
    assert_eq!(m.workspace(a).unwrap().tabs.len(), 4);
    m.open_git(b, target, false);
    assert_eq!(m.workspace(b).unwrap().tabs.len(), 2);
    assert!(m.set_git_page(b, tab, GitPage::Changes).is_empty());
    assert!(m.recently_closed().is_empty());
}

#[test]
fn moved_git_tab_survives_last_exit_and_restore_without_a_shell() {
    let (mut m, a, b) = two_windows();
    let shell = first_terminal(&m, b);
    m.open_git(a, GitTab::new(Some("/two".into()), None), false);
    let tab = m.workspace(a).unwrap().tabs.last().unwrap().id;
    m.move_tab_to_workspace(a, tab, b, None, NOW);
    m.terminal_exited(shell, NOW);
    let wk = m.workspace(b).unwrap();
    assert!(wk.terminals().is_empty());
    assert_eq!(wk.tabs[0].id, tab);
    assert_eq!(wk.active_tab, 0);
    m.end_workspace(a, NOW);
    m.detach_window(w(2), NOW);
    assert!(m.should_exit(0));
    let saved = m.saved_layout();
    let mut r = Model::new(vec![]);
    let fx = r.restore(saved, &[], &|_, _| None, NOW);
    assert!(spawned(&fx).is_empty());
    assert_eq!(r.attach_window(w(3)).unwrap().0, b);
    let restored = &r.workspace(b).unwrap().tabs[0];
    assert_eq!(restored.id, tab);
    assert_eq!(restored.git().unwrap().folder.as_deref(), Some("/two"));
    let fx = r.close_tab(b, tab, NOW);
    assert!(fx.contains(&Effect::WorkspaceEnded {
        workspace: b,
        window: w(3)
    }));
    assert!(!fx.contains(&Effect::PersistRecentlyClosed));
    assert!(r.recently_closed().is_empty());
    assert!(r.workspace(b).is_none());
}

#[test]
fn ending_mixed_workspace_removes_git_tabs_and_ends_only_real_processes() {
    let (mut m, a, _) = two_windows();
    m.open_git(a, GitTab::new(None, None), false);
    m.toggle_scratch(a, None);
    let terminals = m.workspace(a).unwrap().terminals();
    let fx = m.end_workspace(a, NOW);
    assert!(m.workspace(a).is_none());
    assert_eq!(m.recently_closed().len(), terminals.len());
    for t in terminals {
        assert_eq!(
            fx.iter().filter(|e| **e == Effect::KillTerminal(t)).count(),
            1
        );
    }
}

#[test]
fn git_capacity_blocks_open_and_move_but_keeps_terminal_room() {
    let (mut m, a, b) = two_windows();
    let before = m.room(b);
    for _ in 0..MAX_GIT_TABS {
        m.open_git(b, GitTab::new(None, None), true);
    }
    assert_eq!(m.room(b), before);
    assert_eq!(
        m.open_git(b, GitTab::new(None, None), true),
        [Effect::GitTabsFull(b)]
    );
    m.open_git(a, GitTab::new(None, None), false);
    let id = m.workspace(a).unwrap().tabs.last().unwrap().id;
    assert_eq!(
        m.move_tab_to_workspace(a, id, b, None, NOW),
        [Effect::GitTabsFull(b)]
    );
    assert!(m.workspace(a).unwrap().tabs.iter().any(|t| t.id == id));
    let mut r = Model::new(vec![]);
    let mut saved = m.saved_layout();
    let full = saved
        .workspaces
        .iter_mut()
        .find(|wk| wk.id == Some(b))
        .unwrap();
    full.tabs.push(full.tabs.last().unwrap().clone());
    r.restore(saved, &[], &|_, _| None, NOW);
    assert_eq!(r.workspace(b).unwrap().tabs.len(), MAX_GIT_TABS + 1);
}

#[test]
fn accept_only_absolute_displayable_git_roots() {
    let (mut m, a, _) = two_windows();
    for path in ["", "repo", "/repo\nother", "/repo\u{202e}other", "/a/../b"] {
        let target = GitTab::new(Some(path.to_owned()), None);
        assert!(m.open_git(a, target, false).is_empty(), "{path:?}");
    }
    for path in ["/local/folder/", "/local/folder"] {
        let target = GitTab::new(Some(path.to_owned()), None);
        m.open_git(a, target, false);
    }
    assert_eq!(m.workspace(a).unwrap().git_count(), 1);
}

#[test]
fn switching_a_worktree_reuses_the_active_tab_even_when_the_target_is_open() {
    let (mut m, a, _) = two_windows();
    m.select_tab(a, 0);
    let source = first_terminal(&m, a);
    m.open_git(a, GitTab::new(Some("/linked".into()), None), false);
    m.open_git(a, GitTab::new(Some("/repo".into()), Some(source)), false);
    let wk = m.workspace(a).unwrap();
    let original = wk.tabs[2].id;
    let existing = wk.tabs[1].id;
    let terminals = wk.terminals();
    let count = wk.tabs.len();
    m.rename_tab(a, original, Some("Compare".into()));
    m.set_git_page(a, original, GitPage::History);
    assert!(
        m.switch_git_worktree(a, existing, "/wrong".into())
            .is_empty()
    );
    assert!(
        m.switch_git_worktree(a, original, "relative".into())
            .is_empty()
    );
    assert_eq!(
        m.switch_git_worktree(a, original, "/linked/".into()),
        [Effect::WorkspaceChanged(a)]
    );
    assert!(
        m.switch_git_worktree(a, original, "/linked".into())
            .is_empty()
    );
    let wk = m.workspace(a).unwrap();
    assert_eq!((wk.active_tab, wk.tabs.len()), (2, count));
    assert_eq!(wk.terminals(), terminals);
    assert_eq!(wk.tabs[1].id, existing);
    let tab = &wk.tabs[2];
    assert_eq!(tab.id, original);
    assert_eq!(tab.custom_title.as_deref(), Some("Compare"));
    let git = tab.git().unwrap();
    assert_eq!(git.folder.as_deref(), Some("/linked"));
    assert_eq!(git.page, GitPage::History);
    assert_eq!(git.source, Some(source));
    m.select_tab(a, 0);
    let terminal_tab = m.workspace(a).unwrap().tabs[0].id;
    assert!(
        m.switch_git_worktree(a, terminal_tab, "/repo".into())
            .is_empty()
    );
}
