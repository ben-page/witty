//! Background fetch must have a reviewed destination and keep its rate limit.
use super::*;

#[test]
fn background_fetch_requires_a_reviewed_remote_and_does_not_run_early_or_after_stop() {
    let mut w = Checkout::new();
    let repo = w.dir.parent().expect("home").join("origin.git");
    let path = repo.to_str().expect("path");
    git(&w.dir, &["clone", "-q", "--bare", ".", path]);
    git(&w.dir, &["remote", "add", "origin", path]);
    w.refresh(2);
    w.action(3, 2, Action::Tick);
    let unapproved = w.result(3);
    assert!(!unapproved.success && !unapproved.refresh);
    let origin = WireText::cut("origin");
    w.action(4, 2, Action::Watch(origin.clone()));
    let op = w.review(4);
    assert_eq!(w.inspect(&["branch", "-r"]), "");
    w.action(4, 2, Action::Confirm(op));
    let fetched = w.result(4);
    assert!(fetched.success && fetched.refresh, "{}", fetched.message);
    assert_eq!(fetched.watch, Some(origin));
    assert_eq!(
        w.inspect(&["rev-parse", "origin/main"]),
        w.inspect(&["rev-parse", "HEAD"])
    );
    w.refresh(5);
    w.action(6, 5, Action::Tick);
    let early = w.result(6);
    assert!(!early.success && !early.refresh);
    assert_ne!(unapproved.message, early.message);
    w.action(7, 5, Action::Stop);
    w.action(8, 5, Action::Tick);
    assert_eq!(unapproved.message, w.result(8).message);
    w.action(9, 0, Action::Recover);
    assert!(
        w.result(9).watch.is_none(),
        "recovery cannot silently opt in"
    );
}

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
fn forgetting_from_a_second_window_stops_the_first_windows_fetch_grant() {
    let mut w = Checkout::new();
    let repo = w.dir.parent().expect("home").join("origin.git");
    let path = repo.to_str().expect("path");
    git(&w.dir, &["clone", "-q", "--bare", ".", path]);
    git(&w.dir, &["remote", "add", "origin", path]);
    w.refresh(2);
    w.action(3, 2, Action::Tick);
    let unapproved = w.result(3);
    w.action(4, 2, Action::Watch(WireText::cut("origin")));
    let op = w.review(4);
    w.action(4, 2, Action::Confirm(op));
    assert!(w.result(4).watch.is_some());
    let (mut other, _) = attach(&w.server);
    let ws = other.workspace.as_ref().expect("workspace").id;
    let linked = w.dir.parent().expect("root").join("docs");
    let path = linked.to_str().expect("path");
    let (tab, _) = open(
        &mut other,
        ws,
        path,
        GitOpen::Folder(WirePath::new(path).expect("path")),
        1,
    );
    ask(&other, ws, tab, 2, 1, GitQuery::Forget);
    assert!(matches!(answer(&mut other, 2), GitAnswer::Approval(_)));
    // Approving the checkout again must not silently restore contact with a peer.
    ask(
        &w.client,
        w.ws,
        w.tab,
        5,
        0,
        GitQuery::Approve(WirePath::new(w.dir.to_str().expect("path")).expect("fits")),
    );
    assert!(matches!(answer(&mut w.client, 5), GitAnswer::Snapshot(_)));
    w.action(6, 5, Action::Tick);
    assert_eq!(w.result(6).message, unapproved.message);
}
