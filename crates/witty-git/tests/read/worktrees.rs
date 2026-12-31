//! Discovery boundaries and independent status for attached checkouts.
use super::*;

#[test]
fn two_worktrees_keep_separate_indexes_and_the_graph_follows_the_checked_out_branch() {
    let (tmp, reader) = repo();
    let a = tmp.path().join("repo");
    let b = tmp.path().join("linked");
    let (_, empty) = snapshot(&reader, &a);
    assert_eq!(empty.branch, "main");
    assert!(empty.commits.is_empty());
    assert!(empty.head.is_none());
    fs::write(a.join("hello.txt"), "one\n").unwrap();
    git(&a, &["add", "hello.txt"]);
    git(&a, &["commit", "-m", "First"]);
    git(
        &a,
        &["worktree", "add", "-b", "second", b.to_str().unwrap()],
    );
    fs::write(a.join("hello.txt"), "two\n").unwrap();
    git(&a, &["add", "hello.txt"]);
    fs::write(a.join("hello.txt"), "three\n").unwrap();
    fs::write(b.join("unique"), "four\n").unwrap();
    let (ida, sa) = snapshot(&reader, &a);
    let (idb, sb) = snapshot(&reader, &b);
    assert_eq!(ida.common, idb.common);
    assert_ne!(ida.git_dir, idb.git_dir);
    assert_eq!(sa.branch, "main");
    assert_eq!(sb.branch, "second");
    assert_eq!(sa.worktrees.len(), 2);
    assert!(sa.linked.contains(&idb));
    assert!(sb.linked.contains(&ida));
    assert!(read(&reader, &b, Some(&idb), Query::Snapshot).is_ok());
    assert_eq!(sa.files.len(), 1);
    assert_eq!(sa.files[0].xy, *b"MM");
    assert_eq!(sb.files[0].xy, *b"??");
    assert_eq!(sa.commits[0].subject, "First");
    let index = preview(&reader, &a, &ida, file(Scope::Staged, b"hello.txt"));
    let edits = preview(&reader, &a, &ida, file(Scope::Unstaged, b"hello.txt"));
    let added = preview(&reader, &b, &idb, file(Scope::Untracked, b"unique"));
    assert!(index.contains("-one\n+two"));
    assert!(edits.contains("-two\n+three"));
    assert!(added.contains("+four"));
    let commit = preview(&reader, &a, &ida, Query::Commit(sa.commits[0].oid.clone()));
    assert!(commit.contains("First"));
    assert!(commit.contains("+one"));
    assert_eq!(
        read(&reader, &b, Some(&ida), Query::Snapshot),
        Err(Failure::Replaced)
    );
    assert_eq!(
        read(&reader, &a, Some(&ida), Query::Commit("--help".into())),
        Err(Failure::Invalid)
    );
    assert_eq!(
        read(
            &reader,
            &a,
            Some(&ida),
            file(Scope::Untracked, b"../linked/unique")
        ),
        Err(Failure::Invalid)
    );
}

#[test]
fn bare_history_detached_head_and_replacement() {
    let (tmp, reader) = repo();
    let dir = tmp.path().join("repo");
    git(&dir, &["commit", "--allow-empty", "-m", "one"]);
    git(&dir, &["checkout", "--detach"]);
    let (id, s) = snapshot(&reader, &dir);
    assert!(s.head.is_some());
    assert!(s.branch.starts_with('@'));
    git(tmp.path(), &["clone", "--bare", "repo", "bare"]);
    let (_, bare) = snapshot(&reader, &tmp.path().join("bare"));
    assert!(bare.bare);
    assert!(bare.files.is_empty());
    assert_eq!(bare.commits[0].subject, "one");
    fs::rename(&dir, tmp.path().join("previous")).unwrap();
    git(tmp.path(), &["init", "repo"]);
    assert_eq!(
        read(&reader, &dir, Some(&id), Query::Snapshot),
        Err(Failure::Replaced)
    );
    assert_eq!(
        reader.read(dir.to_str().unwrap(), None, &Query::Snapshot, &|| true),
        Err(Failure::Cancelled)
    );
}

#[test]
fn the_picker_cannot_climb_to_a_parent_and_a_symlink_is_pinned() {
    let (tmp, reader) = repo();
    let dir = tmp.path().join("repo");
    let sub = dir.join("subfolder");
    fs::create_dir(&sub).unwrap();
    assert_eq!(
        read(&reader, &sub, None, Query::Snapshot),
        Err(Failure::Repository)
    );
    let link = tmp.path().join("link");
    std::os::unix::fs::symlink(&dir, &link).unwrap();
    let (id, first) = snapshot(&reader, &link);
    assert_eq!(first.root, dir.canonicalize().unwrap().to_str().unwrap());
    git(&sub, &["init", "-b", "nested"]);
    let (nested, second) = snapshot(&reader, &sub);
    assert_eq!(second.branch, "nested");
    assert_ne!(id.common, nested.common);
    fs::rename(&link, tmp.path().join("old-link")).unwrap();
    std::os::unix::fs::symlink(&sub, &link).unwrap();
    assert_eq!(
        read(&reader, &link, Some(&id), Query::Snapshot),
        Err(Failure::Replaced)
    );
}

#[test]
fn paused_operations_belong_to_their_own_checkout() {
    use witty_core::git::Operation;
    for (cmd, expected) in [
        ("merge", Operation::Merge),
        ("rebase", Operation::Rebase),
        ("cherry-pick", Operation::CherryPick),
        ("revert", Operation::Revert),
    ] {
        let (tmp, reader) = repo();
        let root = tmp.path().join("repo");
        let linked = tmp.path().join("clean");
        fs::write(root.join("file"), "base\n").unwrap();
        git(&root, &["add", "file"]);
        git(&root, &["commit", "-m", "base"]);
        git(&root, &["checkout", "-b", "topic"]);
        fs::write(root.join("file"), "edit on topic\n").unwrap();
        git(&root, &["commit", "-am", "topic"]);
        git(&root, &["checkout", "main"]);
        fs::write(root.join("file"), "main branch edit\n").unwrap();
        git(&root, &["commit", "-am", "main"]);
        git(
            &root,
            &["worktree", "add", "-b", "clean", linked.to_str().unwrap()],
        );
        let result = Command::new("git")
            .current_dir(&root)
            .env_clear()
            .envs(environment(tmp.path()))
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                cmd,
                "topic",
            ])
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(1), "conflicting {cmd}");
        let (_, paused) = snapshot(&reader, &root);
        let (_, clean) = snapshot(&reader, &linked);
        assert_eq!(paused.operation, Some(expected));
        assert_eq!(clean.operation, None);
        assert!(clean.files.is_empty());
        git(&root, &[cmd, "--abort"]);
        assert_eq!(snapshot(&reader, &root).1.operation, None);
    }
}

#[test]
fn a_branch_switch_and_diverged_upstream_refresh_the_same_pin() {
    let (tmp, reader) = repo();
    let root = tmp.path().join("repo");
    git(&root, &["commit", "--allow-empty", "-m", "base"]);
    let (id, main) = snapshot(&reader, &root);
    assert_eq!(main.branch, "main");
    git(&root, &["branch", "topic"]);
    git(&root, &["commit", "--allow-empty", "-m", "upstream"]);
    git(&root, &["checkout", "topic"]);
    git(&root, &["branch", "--set-upstream-to=main"]);
    git(&root, &["commit", "--allow-empty", "-m", "local"]);
    let (after, Data::Snapshot(topic)) = read(&reader, &root, Some(&id), Query::Snapshot).unwrap()
    else {
        panic!()
    };
    assert_eq!(after, id);
    assert_eq!(topic.branch, "topic");
    assert_eq!(topic.upstream, Some(("main".into(), 1, 1)));
    assert_ne!(topic.head, main.head);
    assert!(
        topic
            .commits
            .iter()
            .any(|c| c.subject == "local" && Some(&c.oid) == topic.head.as_ref())
    );
}

#[test]
fn submodule_history_and_the_parent_pointer_use_different_repositories() {
    let (tmp, reader) = repo();
    let root = tmp.path().join("repo");
    let source = tmp.path().join("source");
    git(tmp.path(), &["init", "-b", "main", "source"]);
    git(&source, &["commit", "--allow-empty", "-m", "child"]);
    git(
        &root,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            source.to_str().unwrap(),
            "module",
        ],
    );
    git(&root, &["commit", "-m", "parent"]);
    let child = root.join("module");
    git(&child, &["commit", "--allow-empty", "-m", "second"]);
    let (inner, history) = snapshot(&reader, &child);
    let (outer, status) = snapshot(&reader, &root);
    assert_ne!(inner.common, outer.common);
    assert_eq!(history.commits[0].subject, "second");
    assert_eq!(status.commits[0].subject, "parent");
    assert_eq!(status.files[0].path, b"module");
    let patch = preview(&reader, &root, &outer, file(Scope::Unstaged, b"module"));
    assert!(patch.contains("+Subproject commit"));
    assert!(patch.contains(history.head.as_deref().unwrap()));
}

#[test]
fn a_read_past_its_limit_reports_a_timeout() {
    let (tmp, reader) = repo();
    let root = tmp.path().join("repo");
    let reader = reader.with_read_limit(std::time::Duration::ZERO);
    assert_eq!(
        read(&reader, &root, None, Query::Snapshot),
        Err(Failure::Timeout)
    );
}

#[test]
fn a_missing_executable_is_distinct_from_a_missing_repository() {
    let (tmp, _) = repo();
    let git = Git::new([("PATH".into(), tmp.path().into())]);
    let root = tmp.path().join("repo");
    assert_eq!(
        read(&git, &root, None, Query::Snapshot),
        Err(Failure::Unavailable)
    );
    assert_eq!(
        read(&git, &tmp.path().join("missing"), None, Query::Snapshot),
        Err(Failure::Repository)
    );
}

#[test]
fn linked_identity_checks_both_directions_before_invoking_git() {
    let (tmp, adapter) = repo();
    let a = tmp.path().join("repo");
    let b = tmp.path().join("docs");
    git(&a, &["commit", "--allow-empty", "-m", "first"]);
    git(&a, &["worktree", "add", "-b", "docs", b.to_str().unwrap()]);
    let (id, _) = snapshot(&adapter, &b);
    let link = b.join(".git");
    let original = fs::read(&link).unwrap();
    fs::write(&link, format!("gitdir: {}/.git\n", a.display())).unwrap();
    let missing = Git::new([("PATH".into(), "/nowhere".into())]);
    assert_eq!(
        read(&missing, &b, Some(&id), Query::Snapshot),
        Err(Failure::Replaced)
    );
    fs::write(link, original).unwrap();
    fs::write(
        Path::new(&id.git_dir.path).join("gitdir"),
        format!("{}/.git\n", a.display()),
    )
    .unwrap();
    assert_eq!(
        read(&missing, &b, Some(&id), Query::Snapshot),
        Err(Failure::Replaced)
    );
    assert!(!snapshot(&adapter, &a).1.linked.contains(&id));
}

#[test]
fn remembering_a_sibling_preserves_previously_approved_aliases() {
    let (tmp, reader) = repo();
    let root = tmp.path().join("repo");
    let alias = tmp.path().join("alias");
    std::os::unix::fs::symlink(&root, &alias).unwrap();
    git(&root, &["commit", "--allow-empty", "-m", "base"]);
    let sibling = tmp.path().join("sibling");
    git(
        &root,
        &["worktree", "add", "-b", "docs", sibling.to_str().unwrap()],
    );
    let (original, _) = snapshot(&reader, &alias);
    let (other, _) = snapshot(&reader, &sibling);
    let recall = || reader.access(alias.to_str().unwrap(), None).unwrap().id;
    assert_eq!(recall(), Some(original));
    reader
        .access(sibling.to_str().unwrap(), Some(&other))
        .unwrap();
    assert_eq!(recall(), None);
}

#[test]
fn a_damaged_nested_checkout_is_not_recalled_even_inside_an_approved_repository() {
    let (tmp, reader) = repo();
    let outer = tmp.path().join("repo");
    let inner = outer.join("nested");
    git(&outer, &["init", "-b", "child", "nested"]);
    snapshot(&reader, &outer);
    let (pin, _) = snapshot(&reader, &inner);
    fs::rename(inner.join(".git/HEAD"), inner.join(".git/saved-head")).unwrap();
    assert!(
        reader
            .access(inner.to_str().unwrap(), None)
            .unwrap()
            .id
            .is_none()
    );
    assert_eq!(
        read(&reader, &inner, Some(&pin), Query::Snapshot),
        Err(Failure::Replaced)
    );
}

#[test]
fn history_notices_a_detached_checkout_without_new_refs() {
    let (tmp, reader) = repo();
    let dir = tmp.path().join("repo");
    git(&dir, &["commit", "--allow-empty", "-m", "base"]);
    let (id, s) = snapshot(&reader, &dir);
    git(&dir, &["worktree", "add", "--detach", "../other"]);
    assert_eq!(
        read(&reader, &dir, Some(&id), Query::CheckWalk(Box::new(s.walk)))
            .unwrap()
            .1,
        Data::Moved(true)
    );
}

#[test]
fn a_deleted_upstream_has_no_comparison_counts() {
    let (tmp, reader) = repo();
    let dir = tmp.path().join("repo");
    git(&dir, &["commit", "--allow-empty", "-m", "base"]);
    git(&dir, &["branch", "topic"]);
    git(tmp.path(), &["clone", "-b", "topic", "repo", "client"]);
    let client = tmp.path().join("client");
    assert!(snapshot(&reader, &client).1.upstream.is_some());
    git(&dir, &["branch", "-d", "topic"]);
    git(&client, &["fetch", "--prune", "origin"]);
    let board = snapshot(&reader, &client).1;
    assert!(board.upstream.is_none());
    assert_eq!(board.gone.as_deref(), Some("origin/topic"));
}
