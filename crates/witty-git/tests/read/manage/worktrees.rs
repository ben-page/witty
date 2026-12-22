//! Linked checkouts, locks, ownership and missing folders.

use super::*;

fn dir(repo: &Repo, name: &str) -> String {
    repo.home.path().join(name).to_str().unwrap().to_owned()
}

fn add(repo: &Repo) -> String {
    let path = dir(repo, "linked tree");
    git(&repo.dir, &["branch", "guest"]);
    let row = repo.row(RefKind::Branch, "guest");
    let success = repo
        .run(Action::Add {
            row,
            path: path.clone(),
            local: None,
        })
        .unwrap();
    assert_eq!(success.open.as_ref(), Some(&path));
    path
}

fn edit(action: Tree) -> Action {
    Action::Tree { row: 1, action }
}

#[test]
fn occupancy_lock_move_and_remove_preserve_other_checkouts() {
    let repo = Repo::new();
    let path = add(&repo);
    assert_eq!(repo.board().worktrees[1].branch, "guest");
    let row = repo.row(RefKind::Branch, "guest");
    for action in [
        Action::Switch(row),
        Action::Rename {
            row,
            name: "other".into(),
        },
        Action::Delete(row),
    ] {
        assert!(repo.preview(action).is_err());
    }
    assert!(
        repo.preview(Action::Tree {
            row: 0,
            action: Tree::Remove
        })
        .is_err()
    );
    repo.run(edit(Tree::Lock("travelling".into()))).unwrap();
    assert!(repo.board().worktrees[1].locked);
    assert!(repo.preview(edit(Tree::Remove)).is_err());
    repo.run(edit(Tree::Unlock)).unwrap();
    let to = dir(&repo, "moved");
    let preview = confirmed(repo.preview(edit(Tree::Move(to.clone()))).unwrap());
    assert!(preview.exclusive.contains(&path));
    repo.run(edit(Tree::Move(to.clone()))).unwrap();
    assert_eq!(repo.board().worktrees[1].path, to);
    let preview = confirmed(repo.preview(edit(Tree::Remove)).unwrap());
    assert!(preview.exclusive.contains(&to));
    assert!(preview.destructive);
    repo.run(edit(Tree::Remove)).unwrap();
    assert_eq!(repo.board().worktrees.len(), 1);
    assert!(!std::path::Path::new(&to).exists());
    assert!(
        repo.home
            .path()
            .join(".local/share/Trash/files/moved/a")
            .is_file()
    );
}

#[test]
fn changed_ignored_and_gitlink_files_block_removal() {
    let repo = Repo::new();
    let path = PathBuf::from(add(&repo));
    fs::write(path.join("ignored"), "first\n").unwrap();
    assert!(repo.preview(edit(Tree::Remove)).is_err());
    fs::write(repo.dir.join(".git/info/exclude"), "ignored\n").unwrap();
    assert!(repo.preview(edit(Tree::Remove)).is_err());
    fs::remove_file(path.join("ignored")).unwrap();
    let (id, board) = snapshot(&repo.reader, &repo.dir);
    let base = basis(&board);
    let req = request(edit(Tree::Remove));
    let plan = confirmed(prepare(&repo.reader, &id, &base, &req).unwrap());
    fs::write(path.join("a"), "other work\n").unwrap();
    assert!(apply(&repo.reader, &id, &base, &req, &plan).is_err());
    assert_eq!(fs::read_to_string(path.join("a")).unwrap(), "other work\n");
    git(&path, &["restore", "--", "a"]);
    git(
        &path,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{},module", repo.head()),
        ],
    );
    git(&path, &["commit", "-m", "gitlink"]);
    fs::create_dir(path.join("module")).unwrap();
    assert!(git(&path, &["status", "--porcelain"]).is_empty());
    assert!(repo.preview(edit(Tree::Remove)).is_err());
}

#[test]
fn external_removal_offers_an_explicit_prune_preview() {
    let repo = Repo::new();
    let path = add(&repo);
    let (id, board) = snapshot(&repo.reader, &repo.dir);
    let base = basis(&board);
    let req = request(edit(Tree::Remove));
    let plan = confirmed(prepare(&repo.reader, &id, &base, &req).unwrap());
    fs::remove_dir_all(&path).unwrap();
    assert!(apply(&repo.reader, &id, &base, &req, &plan).is_err());
    assert!(repo.board().worktrees[1].prunable);
    let plan = confirmed(repo.preview(Action::Prune).unwrap());
    assert!(plan.description.contains(&path));
    assert!(repo.board().worktrees[1].prunable);
    repo.run(Action::Prune).unwrap();
    assert_eq!(repo.board().worktrees.len(), 1);
}

#[test]
fn a_remote_tracking_ref_can_seed_a_new_local_checkout_without_fetching() {
    let repo = Repo::new();
    fs::write(
        repo.home.path().join(".gitconfig"),
        "[remote \"example\"]\nfetch = +refs/heads/*:refs/remotes/example/*\n",
    )
    .unwrap();
    git(
        &repo.dir,
        &["update-ref", "refs/remotes/example/topic", &repo.head()],
    );
    let path = dir(&repo, "new");
    let row = repo.row(RefKind::RemoteBranch, "example/topic");
    repo.run(Action::Add {
        row,
        path: path.clone(),
        local: Some("topic".into()),
    })
    .unwrap();
    assert_eq!(
        git(std::path::Path::new(&path), &["symbolic-ref", "HEAD"]),
        "refs/heads/topic"
    );
    assert_eq!(
        git(&repo.dir, &["config", "branch.topic.remote"]),
        "example"
    );
    assert_eq!(
        git(&repo.dir, &["config", "branch.topic.merge"]),
        "refs/heads/topic"
    );
    assert!(
        repo.preview(Action::Add {
            row: repo.row(RefKind::RemoteBranch, "example/topic"),
            path,
            local: Some("other".into())
        })
        .is_err()
    );
}

#[test]
fn index_locks_or_hidden_changes_block_removal() {
    let repo = Repo::new();
    let path = PathBuf::from(add(&repo));
    let git_dir = git(&path, &["rev-parse", "--absolute-git-dir"]);
    let lock = PathBuf::from(git_dir).join("index.lock");
    fs::write(&lock, "busy").unwrap();
    assert!(repo.preview(edit(Tree::Remove)).is_err());
    assert_eq!(fs::read_to_string(&lock).unwrap(), "busy");
    fs::remove_file(lock).unwrap();
    git(&path, &["update-index", "--assume-unchanged", "--", "a"]);
    fs::write(path.join("a"), "invisible\n").unwrap();
    assert!(git(&path, &["status", "--porcelain"]).is_empty());
    assert!(repo.preview(edit(Tree::Remove)).is_err());
}

#[test]
fn a_second_registration_of_the_current_branch_prevents_renaming_both() {
    let mut repo = Repo::new();
    let branch = "shared";
    git(&repo.dir, &["switch", "-c", branch]);
    let path = dir(&repo, "linked");
    git(
        &repo.dir,
        &["worktree", "add", "--force", "--", &path, branch],
    );
    repo.dir = PathBuf::from(path);
    let row = repo.row(RefKind::Branch, branch);
    assert!(
        repo.preview(Action::Rename {
            row,
            name: "renamed".into()
        })
        .is_err()
    );
}

#[test]
fn worktree_destinations_reject_existing_and_symlinked_folders() {
    let repo = Repo::new();
    git(&repo.dir, &["branch", "guest"]);
    let row = repo.row(RefKind::Branch, "guest");
    let link = repo.home.path().join("alias");
    std::os::unix::fs::symlink(&repo.dir, &link).unwrap();
    for path in [
        dir(&repo, "repo"),
        dir(&repo, "alias/new"),
        dir(&repo, "repo/.git/checkout"),
    ] {
        assert!(
            repo.preview(Action::Add {
                row,
                path,
                local: None
            })
            .is_err()
        );
    }
    assert!(!repo.dir.join("new").exists());
}

#[test]
fn detached_removal_needs_a_branch_or_tag_that_keeps_the_tip() {
    let repo = Repo::new();
    let path = PathBuf::from(add(&repo));
    git(&path, &["switch", "--detach"]);
    git(&path, &["commit", "--allow-empty", "-m", "keep this"]);
    assert!(repo.preview(edit(Tree::Remove)).is_err());
    git(&path, &["branch", "keep"]);
    repo.run(edit(Tree::Remove)).unwrap();
    assert_eq!(
        git(&repo.dir, &["log", "-1", "--format=%s", "keep"]),
        "keep this"
    );
}

#[test]
fn local_base_creates_a_new_branch_at_the_reviewed_commit() {
    let repo = Repo::new();
    let branch = git(&repo.dir, &["branch", "--show-current"]);
    let row = repo.row(RefKind::Branch, &branch);
    let path = dir(&repo, "agent");
    let action = Action::Add {
        row,
        path: path.clone(),
        local: Some("feature/agent".into()),
    };
    let plan = confirmed(repo.preview(action.clone()).unwrap());
    assert!(plan.description.contains(&repo.head()));
    assert!(plan.description.contains(&path));
    assert!(plan.description.contains("feature/agent"));
    assert!(plan.description.contains(&format!("refs/heads/{branch}")));
    assert_eq!(repo.run(action.clone()).unwrap().open, Some(path.clone()));
    let linked = std::path::Path::new(&path);
    assert_eq!(git(linked, &["branch", "--show-current"]), "feature/agent");
    assert_eq!(git(linked, &["rev-parse", "HEAD"]), repo.head());
    assert_eq!(git(&repo.dir, &["branch", "--show-current"]), branch);
    assert!(repo.preview(action).is_err());
    assert!(
        repo.preview(Action::Add {
            row,
            path: dir(&repo, "other"),
            local: Some("feature/agent".into())
        })
        .is_err()
    );
}

#[test]
fn local_base_moving_after_review_prevents_the_checkout() {
    let repo = Repo::new();
    let branch = git(&repo.dir, &["branch", "--show-current"]);
    let path = dir(&repo, "agent");
    let (id, board) = snapshot(&repo.reader, &repo.dir);
    let base = basis(&board);
    let req = request(Action::Add {
        row: row(&board, RefKind::Branch, &branch),
        path: path.clone(),
        local: Some("feature/agent".into()),
    });
    let plan = confirmed(prepare(&repo.reader, &id, &base, &req).unwrap());
    repo.change("new head");
    git(&repo.dir, &["commit", "-am", "changed"]);
    assert!(apply(&repo.reader, &id, &base, &req, &plan).is_err());
    assert!(!std::path::Path::new(&path).exists());
}
