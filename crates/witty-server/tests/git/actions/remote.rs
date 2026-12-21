//! Background fetch runs for attached, approved Git tabs with shared settings.
use super::*;

#[test]
fn a_request_that_crossed_an_active_tab_change_releases_its_sender() {
    let mut w = Checkout::new();
    let before = w.inspect(&["show", ":file"]);
    let terminal = w.client.workspace.as_ref().expect("workspace").tabs[0].id;
    w.client.send(&ClientMsg::SelectTab { tab: terminal });
    w.client
        .wait_workspace(|ws| ws.tabs[ws.active_tab as usize].id == terminal);
    w.stage(2, 1);
    let result = w.result(2);
    assert!(!result.refresh && !result.success);
    assert_eq!(w.inspect(&["show", ":file"]), before);
}

#[test]
fn approved_repository_fetches_and_prunes_while_the_terminal_is_active() {
    let mut w = Checkout::new();
    let peer = w.dir.parent().unwrap().join("peer.git");
    git(
        &w.dir,
        &["clone", "-q", "--bare", ".", peer.to_str().unwrap()],
    );
    git(&w.dir, &["remote", "add", "origin", peer.to_str().unwrap()]);
    git(&w.dir, &["branch", "local-only"]);
    git(&w.dir, &["tag", "local-tag"]);
    git(&w.dir, &["update-ref", "refs/remotes/origin/gone", "HEAD"]);
    let before = w.inspect(&["status", "--short", "--branch"]);
    w.refresh(2);
    let terminal = w.client.workspace.as_ref().unwrap().tabs[0].id;
    w.client.send(&ClientMsg::SelectTab { tab: terminal });
    w.client
        .wait_workspace(|ws| ws.tabs[ws.active_tab as usize].id == terminal);
    common::poll_until("updated tracking refs", || {
        let refs = w.inspect(&["branch", "-r"]);
        refs.contains("origin/main") && !refs.contains("origin/gone")
    });
    assert_eq!(w.inspect(&["status", "--short", "--branch"]), before);
    assert_eq!(
        w.inspect(&["rev-parse", "local-only"]),
        w.inspect(&["rev-parse", "local-tag"])
    );
}

#[test]
fn a_non_pruning_override_updates_branches_but_keeps_deleted_tracking_names() {
    use witty_protocol::write::remote::{Preferences, Request as Remote};
    let mut w = Checkout::new();
    let mut settings = Preferences {
        custom: true,
        ..Preferences::default()
    };
    settings.local.prune = false;
    w.action(
        2,
        1,
        Action::Prepare(Request::Remote(Box::new(Remote::Preferences(settings)))),
    );
    let (operation, review) = w.reply(2);
    assert!(matches!(review, Event::Review(_)));
    w.action(2, 1, Action::Confirm(operation));
    assert!(w.result(2).success);
    let peer = w.dir.parent().unwrap().join("peer.git");
    git(
        &w.dir,
        &["clone", "-q", "--bare", ".", peer.to_str().unwrap()],
    );
    git(&w.dir, &["remote", "add", "origin", peer.to_str().unwrap()]);
    git(&w.dir, &["update-ref", "refs/remotes/origin/gone", "HEAD"]);
    w.refresh(3);
    common::poll_until("updated tracking refs", || {
        w.inspect(&["branch", "-r"]).contains("origin/main")
    });
    assert!(w.inspect(&["branch", "-r"]).contains("origin/gone"));
}

#[test]
fn viewing_a_linked_worktree_keeps_both_indexes_heads_and_the_fetch_clock() {
    let mut w = Checkout::new();
    let peer = w.dir.parent().unwrap().join("peer.git");
    git(
        &w.dir,
        &["clone", "-q", "--bare", ".", peer.to_str().unwrap()],
    );
    git(&w.dir, &["remote", "add", "origin", peer.to_str().unwrap()]);
    let status = |checkout: &Checkout| {
        [".", "../docs"]
            .map(|folder| checkout.inspect(&["-C", folder, "status", "--porcelain=v2", "--branch"]))
    };
    let before = status(&w);
    w.refresh(2);
    let mut request = 3;
    common::poll_until("successful fetch", || {
        request += 1;
        ask(&w.client, w.ws, w.tab, request, 2, GitQuery::Refresh);
        matches!(answer(&mut w.client,request),GitAnswer::Snapshot(s) if s.fetch_age.is_some())
    });
    let docs = w.dir.parent().unwrap().join("docs");
    let folder = docs.to_str().unwrap();
    let (tab, board) = open(
        &mut w.client,
        w.ws,
        folder,
        GitOpen::Worktree {
            tab: w.tab,
            path: WirePath::new(folder).unwrap(),
        },
        request + 1,
    );
    assert_eq!(tab, w.tab);
    assert_eq!(board.branch.as_str(), "docs");
    assert_eq!(status(&w), before);
    assert!(
        board.fetch_age.is_some(),
        "switching worktrees reset the fetch clock"
    );
}
