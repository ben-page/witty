//! Ignored data can otherwise be overwritten even with --no-overwrite-ignore.

use super::*;

fn ignored(path: &str, divergent: bool) -> Fixture {
    let repo = Fixture::new();
    repo.commit("base");
    fs::write(repo.dir.join(".git/info/exclude"), "private\n").unwrap();
    repo.git(&["switch", "-c", "incoming"]);
    let destination = repo.dir.join(path);
    fs::create_dir_all(destination.parent().unwrap()).unwrap();
    fs::write(destination, "incoming").unwrap();
    repo.git(&["add", "-f", "--", path]);
    repo.git(&["commit", "-m", "incoming"]);
    repo.git(&["switch", "-c", "topic", "main"]);
    if divergent {
        repo.commit("local edit");
    }
    repo
}

#[test]
fn ignored_file_survives_merges_rebase_and_pick() {
    for mode in [
        Mode::FastForward,
        Mode::Merge,
        Mode::Squash,
        Mode::Rebase,
        Mode::CherryPick,
    ] {
        let repo = ignored("private", mode != Mode::FastForward);
        let old = repo.git(&["rev-parse", "HEAD"]);
        fs::write(repo.dir.join("private"), "working data").unwrap();
        assert!(repo.board().files.is_empty());
        let err = repo.start(mode, &["incoming"]).unwrap_err();
        assert!(err.message.contains("ignored"), "{mode:?}: {}", err.message);
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), old);
        assert_eq!(fs::read(repo.dir.join("private")).unwrap(), b"working data");
    }
}

#[test]
fn ignored_directory_and_ignored_ancestor_survive_incoming_tree_changes() {
    for (incoming, existing) in [("private", "private/data"), ("private/data", "private")] {
        let repo = ignored(incoming, true);
        let local = repo.dir.join(existing);
        fs::create_dir_all(local.parent().unwrap()).unwrap();
        fs::write(&local, b"keep").unwrap();
        assert!(repo.start(Mode::Merge, &["incoming"]).is_err());
        assert_eq!(fs::read(local).unwrap(), b"keep");
    }
}

#[test]
fn reverting_a_deletion_cannot_overwrite_an_ignored_file() {
    let repo = ignored("private", false);
    repo.git(&["switch", "incoming"]);
    fs::remove_file(repo.dir.join("private")).unwrap();
    repo.git(&["add", "-u"]);
    repo.git(&["commit", "-m", "remove"]);
    fs::write(repo.dir.join("private"), "working data").unwrap();
    assert!(repo.start(Mode::Revert, &["HEAD"]).is_err());
    assert_eq!(fs::read(repo.dir.join("private")).unwrap(), b"working data");
}

fn stacked(name: &str) -> Fixture {
    let repo = Fixture::new();
    repo.commit("base");
    repo.git(&["switch", "-c", "incoming"]);
    repo.commit("upstream");
    repo.git(&["switch", "main"]);
    fs::write(repo.dir.join("other"), "topic").unwrap();
    repo.git(&["add", "--", "other"]);
    repo.git(&["commit", "-m", "middle"]);
    if name != "main" {
        repo.git(&["branch", "-m", name]);
    }
    repo.git(&["switch", "-c", "topic"]);
    repo
}

#[test]
fn configured_update_refs_never_moves_another_branch_for_an_ordinary_rebase() {
    let repo = stacked("main");
    fs::write(
        repo.root.path().join(".gitconfig"),
        "[user]\nname=Test\nemail=test@example.invalid\n[rebase]\nupdateRefs=true\n",
    )
    .unwrap();
    let old = repo.git(&["rev-parse", "main"]);
    repo.start(Mode::Rebase, &["incoming"]).unwrap();
    assert_eq!(repo.git(&["rev-parse", "main"]), old);
    assert_ne!(repo.git(&["rev-parse", "HEAD"]), old);
}

#[test]
fn externally_requested_secondary_updates_are_reviewed_and_protected() {
    for name in ["main", "saved"] {
        let repo = stacked(name);
        let original = repo.git(&["rev-parse", name]);
        repo.commit("local");
        repo.conflict(&["rebase", "--update-refs", "incoming"]);
        let (id, board) = snapshot(&repo.reader, &repo.dir);
        let request = wire(Request::Transition(Action::Skip));
        let result = prepare(&repo.reader, &id, &basis(&board), &request);
        if name == "main" {
            assert!(matches!(result,Err(e) if e.message.contains("protected")));
        } else {
            let Prepared::Confirm(plan) = result.unwrap() else {
                panic!()
            };
            assert!(plan.description.contains("refs/heads/saved"));
            assert!(plan.description.contains(&original));
        }
        repo.execute(Request::Transition(Action::Abort)).unwrap();
        assert_eq!(repo.git(&["rev-parse", name]), original);
    }
}

#[test]
fn rebase_checks_paths_touched_only_by_intermediate_commits() {
    let repo = stacked("saved");
    fs::write(repo.dir.join(".git/info/exclude"), "private\n").unwrap();
    fs::write(repo.dir.join("private"), "temp").unwrap();
    repo.git(&["add", "-f", "private"]);
    repo.git(&["commit", "-m", "add"]);
    fs::remove_file(repo.dir.join("private")).unwrap();
    repo.git(&["add", "-u"]);
    repo.git(&["commit", "-m", "remove"]);
    fs::write(repo.dir.join("private"), "keep").unwrap();
    assert!(repo.start(Mode::Rebase, &["incoming"]).is_err());
    assert_eq!(fs::read(repo.dir.join("private")).unwrap(), b"keep");
}

#[test]
fn resuming_a_sequence_rechecks_ignored_files_against_pending_changes() {
    let repo = Fixture::diverged();
    fs::write(repo.dir.join(".git/info/exclude"), "private\n").unwrap();
    repo.git(&["switch", "incoming"]);
    fs::write(repo.dir.join("private"), "incoming").unwrap();
    repo.git(&["add", "-f", "private"]);
    repo.git(&["commit", "-m", "add"]);
    repo.git(&["switch", "main"]);
    repo.conflict(&["cherry-pick", "incoming~1", "incoming"]);
    fs::write(repo.dir.join("private"), "keep").unwrap();
    assert!(repo.execute(Request::Transition(Action::Skip)).is_err());
    assert_eq!(fs::read(repo.dir.join("private")).unwrap(), b"keep");
    repo.execute(Request::Transition(Action::Abort)).unwrap();
}

#[test]
fn an_ignored_sibling_is_harmless_but_a_late_collision_stales_the_review() {
    let repo = ignored("private/target", true);
    let directory = repo.dir.join("private");
    fs::create_dir_all(&directory).unwrap();
    fs::write(directory.join("keep"), b"unrelated").unwrap();
    let (id, board) = snapshot(&repo.reader, &repo.dir);
    let request = wire(Request::Start(Start {
        mode: Mode::Merge,
        targets: vec![repo.git(&["rev-parse", "incoming"])],
        mainline: None,
    }));
    let Prepared::Confirm(plan) = prepare(&repo.reader, &id, &basis(&board), &request).unwrap()
    else {
        panic!()
    };
    fs::write(directory.join("target"), "appeared").unwrap();
    assert!(apply(&repo.reader, &id, &basis(&board), &request, &plan).is_err());
    assert_eq!(fs::read(directory.join("target")).unwrap(), b"appeared");
    fs::remove_file(directory.join("target")).unwrap();
    repo.start(Mode::Merge, &["incoming"]).unwrap();
    assert_eq!(fs::read(directory.join("keep")).unwrap(), b"unrelated");
    assert_eq!(fs::read(directory.join("target")).unwrap(), b"incoming");
}
