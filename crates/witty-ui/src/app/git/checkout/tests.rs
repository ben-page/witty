use super::*;
use witty_config::ProfileCwd;
use witty_protocol::{
    GitReference, GitWorktree, WireText,
    write::{Outcome, manage::Name},
};

fn profile() -> Profile {
    let mut p = Profile::default();
    p.name = "Editor".into();
    p.cwd = ProfileCwd::Fixed("~/project".into());
    p.command = Some(vec!["editor".into(), "--review".into()]);
    p
}

fn path() -> WirePath {
    WirePath::new("/work/agent").unwrap()
}

fn board() -> GitSnapshot {
    GitSnapshot {
        root: WirePath::new("/work/repo").unwrap(),
        repo: WirePath::new("/work/repo/.git").unwrap(),
        references: ["main", "feature"]
            .map(|name| GitReference {
                name: WireText::cut(name),
                kind: GitRefKind::Branch,
                oid: Some(WireText::cut("a".repeat(40))),
            })
            .into(),
        worktrees: [GitWorktree {
            path: path(),
            branch: WireText::cut("feature"),
            locked: false,
            prunable: false,
        }]
        .into(),
        ..GitSnapshot::default()
    }
}

fn prepared() -> Launch {
    let mut draft = Draft::default();
    draft.profile = Some(profile());
    draft.consent = Some(path());
    draft
        .prepare(
            &board(),
            &Request::Add {
                path: path(),
                row: 0,
                local: Some(Name::try_new("feature").unwrap()),
            },
        )
        .unwrap()
}

fn success() -> Outcome {
    Outcome {
        success: true,
        refresh: true,
        open: Some(path()),
        ..Outcome::default()
    }
}

#[test]
fn a_fixed_folder_requires_consent_for_the_exact_destination() {
    let mut draft = Draft::default();
    draft.profile = Some(profile());
    assert!(!draft.allowed(&path(), Some("/home/me")));
    assert!(draft.allowed(
        &WirePath::new("/home/me/project").unwrap(),
        Some("/home/me")
    ));
    draft.consent = Some(path());
    assert!(draft.allowed(&path(), Some("/home/me")));
    assert!(!draft.allowed(&WirePath::new("/work/other").unwrap(), Some("/home/me")));
}

#[test]
fn creation_and_retry_each_require_a_fresh_matching_checkout_and_submit_once() {
    let mut launch = prepared();
    launch.confirm();
    launch.finish(&success());
    let live = board();
    let profiles = [profile()];
    assert!(launch.take(&profiles, true).is_none());
    for _ in 0..2 {
        launch.checked(&live);
        let spec = launch.take(&profiles, true).unwrap();
        assert_eq!(spec.cwd, LaunchCwd::Path(path()));
        assert_eq!(spec.command[1].as_str(), "--review");
        assert_eq!(profiles[0].cwd, ProfileCwd::Fixed("~/project".into()));
        launch.checked(&live);
        assert!(launch.take(&profiles, true).is_none());
        launch.retry();
        assert!(launch.take(&profiles, true).is_none());
    }
}

#[test]
fn cancellation_failed_creation_or_a_changed_checkout_never_launches() {
    let mut launch = prepared();
    launch.finish(&success());
    launch.checked(&board());
    assert!(launch.take(&[profile()], true).is_none());

    for problem in 0..3 {
        let mut outcome = success();
        let mut launch = prepared();
        launch.confirm();
        match problem {
            0 => outcome.uncertain = true,
            1 => outcome.success = false,
            _ => outcome.open = WirePath::new("/wrong"),
        }
        launch.finish(&outcome);
        launch.checked(&board());
        assert!(launch.take(&[profile()], true).is_none());
    }

    for change in 0..6 {
        let mut launch = prepared();
        launch.confirm();
        launch.finish(&success());
        let mut current = board();
        let mut profiles = [profile()];
        match change {
            0 => current.repo = WirePath::new("/elsewhere").unwrap(),
            1 => current.worktrees = [].into(),
            2 => current.references = [].into(),
            3 => current.root = WirePath::new("/elsewhere").unwrap(),
            4 => profiles[0].command = Some(vec!["other".into()]),
            _ => launch.leave(),
        }
        launch.checked(&current);
        assert!(launch.take(&profiles, true).is_none());
    }
}

#[test]
fn a_newer_snapshot_can_invalidate_a_ready_checkout_before_dispatch() {
    let mut launch = prepared();
    launch.confirm();
    assert!(launch.finish(&success()));
    let mut snapshot = board();
    launch.checked(&snapshot);
    snapshot.worktrees = [].into();
    launch.checked(&snapshot);
    assert!(launch.take(&[profile()], true).is_none());
}

#[test]
fn a_fixed_profile_cannot_be_prepared_for_an_unapproved_folder() {
    let mut draft = Draft::default();
    draft.choose(&profile(), Some("/home/me"));
    draft.consent = WirePath::new("/work/previous");
    let request = Request::Add {
        path: path(),
        row: 0,
        local: Some(Name::try_new("feature").unwrap()),
    };
    assert!(draft.prepare(&board(), &request).is_none());
    let equal = Request::Add {
        path: WirePath::new("/home/me/project").unwrap(),
        row: 0,
        local: Some(Name::try_new("feature").unwrap()),
    };
    assert!(draft.prepare(&board(), &equal).is_some());
}
