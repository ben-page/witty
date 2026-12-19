//! Stale positions never fall through to a different entry. A conflict must retain the stash.

use super::*;

fn push(message: &str, untracked: bool, files: Vec<u32>) -> Action {
    Action::Save {
        message: message.into(),
        untracked,
        files,
    }
}

fn stash(repo: &Repo, action: Stash) -> Action {
    Action::Stash {
        row: repo.row(RefKind::Stash, "stash@{0}"),
        action,
    }
}

#[test]
fn selected_literal_paths_include_untracked_and_inspect_from_both_checkouts() {
    let mut repo = Repo::new();
    let second = repo.home.path().join("second");
    git(
        &repo.dir,
        &["worktree", "add", "-b", "guest", second.to_str().unwrap()],
    );
    repo.change("tracked edit\n");
    fs::write(repo.dir.join(":(glob)*"), "saved untracked\n").unwrap();
    fs::write(repo.dir.join("untouched"), "leave here\n").unwrap();
    let board = repo.board();
    let rows: Vec<_> = (0u32..)
        .zip(board.files)
        .filter(|(_, f)| f.path != b"untouched")
        .map(|(i, _)| i)
        .collect();
    assert!(repo.preview(push("no", false, rows.clone())).is_err());
    repo.run(push("a named stash", true, rows)).unwrap();
    assert!(!repo.dir.join(":(glob)*").exists());
    assert!(repo.dir.join("untouched").exists());
    assert_eq!(fs::read_to_string(repo.dir.join("a")).unwrap(), "first\n");
    let oid = git(&repo.dir, &["rev-parse", "refs/stash"]);
    for dir in [repo.dir.clone(), second] {
        repo.dir = dir;
        assert!(
            repo.board()
                .references
                .iter()
                .any(|r| r.name.contains("a named stash"))
        );
        let Prepared::Details(write::Details::Manage(d)) = repo
            .preview(stash(
                &repo,
                Stash::Inspect(witty_core::git::DiffOptions::default()),
            ))
            .unwrap()
        else {
            panic!("expected stash details")
        };
        let Details::Stash {
            at,
            text,
            truncated,
        } = *d
        else {
            panic!()
        };
        assert_eq!(at, oid);
        assert!(!truncated);
        assert!(text.contains("+tracked edit") && text.contains("+saved untracked"));
    }
    repo.run(stash(&repo, Stash::Pop(false))).unwrap();
    assert!(repo.dir.join(":(glob)*").exists());
    assert!(git(&repo.dir, &["stash", "list"]).is_empty());
}

#[test]
fn stash_saves_check_selected_content_and_refuse_unselected_staged_edits() {
    let repo = Repo::new();
    repo.change("one\n");
    let (id, board) = snapshot(&repo.reader, &repo.dir);
    let base = basis(&board);
    let req = request(push("reviewed", false, vec![0]));
    let plan = confirmed(prepare(&repo.reader, &id, &base, &req).unwrap());
    repo.change("two\n");
    assert!(apply(&repo.reader, &id, &base, &req, &plan).is_err());
    assert_eq!(fs::read_to_string(repo.dir.join("a")).unwrap(), "two\n");
    fs::write(repo.dir.join("b"), "excluded\n").unwrap();
    git(&repo.dir, &["add", "--", "b"]);
    assert!(repo.preview(push("selection", false, vec![0])).is_err());
    assert!(git(&repo.dir, &["stash", "list"]).is_empty());
}

#[test]
fn a_new_stash_between_review_and_drop_is_never_deleted() {
    let repo = Repo::new();
    repo.change("first stash\n");
    git(&repo.dir, &["stash", "push", "-m", "reviewed"]);
    let (id, board) = snapshot(&repo.reader, &repo.dir);
    let base = basis(&board);
    let req = request(stash(&repo, Stash::Drop));
    let plan = confirmed(prepare(&repo.reader, &id, &base, &req).unwrap());
    repo.change("second stash\n");
    git(&repo.dir, &["stash", "push", "-m", "interloper"]);
    let prior = git(&repo.dir, &["stash", "list", "--format=%H"]);
    assert!(apply(&repo.reader, &id, &base, &req, &plan).is_err());
    assert!(prepare(&repo.reader, &id, &base, &req).is_err());
    assert_eq!(git(&repo.dir, &["stash", "list", "--format=%H"]), prior);
    repo.run(Action::Stash {
        row: repo.row(RefKind::Stash, "stash@{1}"),
        action: Stash::Drop,
    })
    .unwrap();
    assert_eq!(
        git(&repo.dir, &["stash", "list", "--format=%H"]),
        prior.lines().next().unwrap()
    );
}

#[test]
fn conflict_on_pop_preserves_the_stash_and_branch_uses_the_original_base() {
    let repo = Repo::new();
    let at = repo.head();
    repo.change("stash side\n");
    git(&repo.dir, &["stash", "push"]);
    let oid = git(&repo.dir, &["rev-parse", "refs/stash"]);
    repo.change("main side\n");
    git(&repo.dir, &["commit", "-am", "main line"]);
    assert!(repo.run(stash(&repo, Stash::Pop(false))).is_err());
    let board = repo.board();
    assert!(board.files.iter().any(|f| f.conflict));
    assert!(
        board
            .ongoing
            .is_some_and(|state| state.kind == witty_core::git::integration::Kind::Stash)
    );
    assert_eq!(git(&repo.dir, &["rev-parse", "refs/stash"]), oid);
    git(&repo.dir, &["restore", "--staged", "--worktree", "--", "a"]);
    repo.run(stash(&repo, Stash::Branch("recovered".into())))
        .unwrap();
    assert_eq!(repo.board().branch, "recovered");
    assert_eq!(repo.head(), at);
    assert_eq!(
        fs::read_to_string(repo.dir.join("a")).unwrap(),
        "stash side\n"
    );
    assert!(git(&repo.dir, &["stash", "list"]).is_empty());
}

#[test]
fn staged_rename_is_saved_once_with_both_sides_and_leaves_no_staged_deletion() {
    let repo = Repo::new();
    git(&repo.dir, &["mv", "--", "a", "renamed"]);
    repo.run(push("rename", false, vec![0])).unwrap();
    assert!(repo.board().files.is_empty());
    repo.run(stash(&repo, Stash::Apply(true))).unwrap();
    let board = repo.board();
    assert_eq!(board.files.len(), 1);
    assert_eq!(board.files[0].original.as_deref(), Some(b"a".as_slice()));
    assert_eq!(board.files[0].path, b"renamed");
    assert_eq!(git(&repo.dir, &["stash", "list"]).lines().count(), 1);
}

#[test]
fn an_ignored_collision_blocks_stash_restore_before_switching_or_dropping() {
    for tracked in [true, false] {
        let repo = Repo::new();
        fs::write(repo.dir.join("personal"), "stashed\n").unwrap();
        if tracked {
            git(&repo.dir, &["add", "personal"]);
        }
        git(&repo.dir, &["stash", "push", "-u"]);
        let at = git(&repo.dir, &["rev-parse", "refs/stash"]);
        fs::write(repo.dir.join(".git/info/exclude"), "personal\n").unwrap();
        fs::write(repo.dir.join("personal"), "private\n").unwrap();
        for action in [
            Stash::Apply(false),
            Stash::Apply(true),
            Stash::Pop(false),
            Stash::Branch("recover".into()),
        ] {
            assert!(repo.preview(stash(&repo, action)).is_err());
        }
        assert_eq!(git(&repo.dir, &["rev-parse", "refs/stash"]), at);
        assert_eq!(repo.board().branch, "main");
        assert_eq!(
            fs::read_to_string(repo.dir.join("personal")).unwrap(),
            "private\n"
        );
    }
}

#[test]
fn stash_remains_available_if_a_collision_appears_after_confirmation() {
    let repo = Repo::new();
    fs::write(repo.dir.join("personal"), "stashed\n").unwrap();
    git(&repo.dir, &["add", "personal"]);
    git(&repo.dir, &["stash", "push"]);
    let (id, s) = snapshot(&repo.reader, &repo.dir);
    let req = request(stash(&repo, Stash::Pop(false)));
    let at = git(&repo.dir, &["rev-parse", "refs/stash"]);
    let plan = confirmed(prepare(&repo.reader, &id, &basis(&s), &req).unwrap());
    fs::write(repo.dir.join(".git/info/exclude"), "personal\n").unwrap();
    fs::write(repo.dir.join("personal"), "private\n").unwrap();
    assert!(apply(&repo.reader, &id, &basis(&s), &req, &plan).is_err());
    assert_eq!(git(&repo.dir, &["rev-parse", "refs/stash"]), at);
    assert_eq!(
        fs::read_to_string(repo.dir.join("personal")).unwrap(),
        "private\n"
    );
}

#[test]
fn stash_can_save_the_final_tracked_deletion_with_an_empty_index() {
    let repo = Repo::new();
    git(&repo.dir, &["rm", "a"]);
    repo.run(push("the last file", false, vec![0])).unwrap();
    assert_eq!(fs::read_to_string(repo.dir.join("a")).unwrap(), "first\n");
    assert!(repo.board().files.is_empty());
    repo.run(stash(&repo, Stash::Apply(true))).unwrap();
    assert!(!repo.dir.join("a").exists());
}

#[test]
fn selected_stash_excludes_unrelated_index_entries_and_keeps_both_sides() {
    let repo = Repo::new();
    repo.change("selected index\n");
    fs::write(repo.dir.join("b"), "unrelated index\n").unwrap();
    git(&repo.dir, &["add", "a", "b"]);
    repo.change("selected working\n");
    fs::write(repo.dir.join("b"), "unrelated working\n").unwrap();
    fs::write(repo.dir.join("c"), "untracked\n").unwrap();
    repo.run(Action::SelectedStash {
        message: "specific".into(),
        files: vec![0, 2],
    })
    .unwrap();
    assert_eq!(git(&repo.dir, &["show", "stash:a"]), "selected working");
    assert_eq!(git(&repo.dir, &["show", "stash^2:a"]), "selected index");
    assert_eq!(git(&repo.dir, &["show", "stash^3:c"]), "untracked");
    assert_eq!(git(&repo.dir, &["ls-tree", "--name-only", "stash"]), "a");
    assert_eq!(git(&repo.dir, &["ls-tree", "--name-only", "stash^2"]), "a");
    assert_eq!(git(&repo.dir, &["show", ":b"]), "unrelated index");
    assert_eq!(
        fs::read_to_string(repo.dir.join("b")).unwrap(),
        "unrelated working\n"
    );
    assert_eq!(git(&repo.dir, &["status", "--porcelain"]), "AM b");
}

#[test]
fn selected_copy_stash_leaves_the_changed_source_alone() {
    let repo = Repo::new();
    git(&repo.dir, &["config", "status.renames", "copies"]);
    fs::copy(repo.dir.join("a"), repo.dir.join("copy")).unwrap();
    repo.change("source changed independently\n");
    git(&repo.dir, &["add", "a", "copy"]);
    let board = repo.board();
    assert_eq!(board.files[1].xy[0], b'C');
    repo.run(Action::SelectedStash {
        message: "copy".into(),
        files: vec![1],
    })
    .unwrap();
    assert_eq!(git(&repo.dir, &["show", "stash:copy"]), "first");
    assert_eq!(git(&repo.dir, &["show", "stash:a"]), "first");
    assert_eq!(git(&repo.dir, &["status", "--porcelain"]), "M  a");
    assert_eq!(
        git(&repo.dir, &["show", ":a"]),
        "source changed independently"
    );
}
