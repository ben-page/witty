//! The sidebar is independent of commit decorations and doesn't follow remote URLs.
use super::*;
use witty_core::git::RefKind;

#[test]
fn the_sidebar_includes_local_remote_annotated_and_lightweight_tags_and_every_stash() {
    let (tmp, reader) = repo();
    let a = tmp.path().join("repo");
    fs::write(a.join("hello"), "one\n").unwrap();
    git(&a, &["add", "hello"]);
    git(&a, &["commit", "-m", "Root"]);
    let head = git(&a, &["rev-parse", "HEAD"]);
    git(&a, &["branch", "topic/nested"]);
    git(&a, &["remote", "add", "upstream", "/unused"]);
    git(&a, &["remote", "add", "empty", "/unused"]);
    git(&a, &["update-ref", "refs/remotes/upstream/main", "HEAD"]);
    git(
        &a,
        &[
            "symbolic-ref",
            "refs/remotes/upstream/HEAD",
            "refs/remotes/upstream/main",
        ],
    );
    git(&a, &["tag", "plain"]);
    git(&a, &["tag", "-a", "release", "-m", "Annotated"]);
    git(&a, &["tag", "tree", "HEAD^{tree}"]);
    for name in ["one", "two"] {
        fs::write(a.join("hello"), name).unwrap();
        git(&a, &["stash", "push", "-m", name]);
    }
    let (_, s) = snapshot(&reader, &a);
    assert!(!s.incomplete, "{s:?}");
    for (kind, name) in [
        (RefKind::Branch, "main"),
        (RefKind::Branch, "topic/nested"),
        (RefKind::RemoteBranch, "upstream/main"),
        (RefKind::Tag, "plain"),
        (RefKind::Tag, "release"),
    ] {
        assert!(
            s.references
                .iter()
                .any(|r| r.kind == kind && r.name == name && r.oid.as_ref() == Some(&head)),
            "{name} in {:?}",
            s.references
        );
    }
    assert!(!s.references.iter().any(|r| r.name == "upstream/HEAD"));
    assert!(
        s.references
            .iter()
            .any(|r| r.kind == RefKind::Remote && r.name == "empty" && r.oid.is_none())
    );
    assert!(
        s.references
            .iter()
            .any(|r| r.kind == RefKind::Tag && r.name == "tree" && r.oid.is_none())
    );
    let stashes = s
        .references
        .iter()
        .filter(|r| r.kind == RefKind::Stash)
        .collect::<Vec<_>>();
    assert_eq!(stashes.len(), 2);
    for (i, name) in ["two", "one"].into_iter().enumerate() {
        let stash = stashes[i];
        assert!(stash.name.ends_with(name), "{stash:?}");
        assert_eq!(
            stash.oid.as_deref(),
            Some(git(&a, &["rev-parse", &format!("stash@{{{i}}}")]).as_str())
        );
    }
    assert_eq!(git(&a, &["rev-parse", "HEAD"]), head);
    assert!(git(&a, &["status", "--porcelain"]).is_empty());
}

#[test]
fn submodule_navigation_uses_indexed_relative_paths_without_following_includes() {
    let (tmp, reader) = repo();
    let a = tmp.path().join("repo");
    fs::write(
        a.join(".gitmodules"),
        "[submodule \"lib\"]\n path = third party/lib\n[include]\n path = extra\n",
    )
    .unwrap();
    fs::write(a.join("extra"), "[submodule \"other\"]\n path = other\n").unwrap();
    git(&a, &["add", ".gitmodules"]);
    let (_, s) = snapshot(&reader, &a);
    assert_eq!(
        s.submodules,
        vec![a.join("third party/lib").to_str().unwrap()]
    );
    assert!(!s.incomplete);
    fs::write(
        a.join(".gitmodules"),
        "[submodule \"evil\"]\n path = ../bad\n",
    )
    .unwrap();
    git(&a, &["add", ".gitmodules"]);
    let (_, s) = snapshot(&reader, &a);
    assert!(s.incomplete);
    assert!(s.submodules.is_empty());
}

#[test]
fn remote_heads_name_only_their_own_default_branch() {
    let (tmp, reader) = repo();
    let a = tmp.path().join("repo");
    git(&a, &["commit", "--allow-empty", "-m", "Root"]);
    for remote in ["origin", "fork"] {
        git(&a, &["remote", "add", remote, "/unused"]);
    }
    let target = "refs/remotes/origin/release/stable";
    git(&a, &["update-ref", target, "HEAD"]);
    git(&a, &["symbolic-ref", "refs/remotes/origin/HEAD", target]);
    git(&a, &["symbolic-ref", "refs/remotes/fork/HEAD", target]);
    let (_, s) = snapshot(&reader, &a);
    assert_eq!(
        s.remote_heads,
        [("origin".to_owned(), "release/stable".to_owned())]
    );
    assert!(!s.references.iter().any(|r| r.name.ends_with("/HEAD")));
}
