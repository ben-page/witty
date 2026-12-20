use super::*;

fn setup_pr_ref(pair: &Pair, remote_ref: &str, text: &str) -> String {
    git(&pair.peer, &["switch", "-C", "review-head"]);
    let oid = Pair::commit(&pair.peer, text);
    git(
        &pair.peer,
        &["push", "origin", &format!("HEAD:{remote_ref}")],
    );
    assert_eq!(git(&pair.remote, &["rev-parse", remote_ref]), oid);
    oid
}

#[test]
fn checkout_pr_branch_fetches_exact_commit_and_refuses_dirty_or_occupied_worktrees() {
    let pair = Pair::new();
    let pr_oid = setup_pr_ref(&pair, "refs/pull/42/head", "pr 42 change");

    // Clean checkout succeeds and lands HEAD on exact PR commit OID.
    pair.execute(Remote::CheckoutPullRequest {
        name: "origin".into(),
        remote_ref: "refs/pull/42/head".into(),
        branch: "pr/42".into(),
        worktree_path: None,
    })
    .unwrap();
    assert_eq!(git(&pair.local, &["rev-parse", "HEAD"]), pr_oid);
    assert_eq!(
        git(&pair.local, &["rev-parse", "--abbrev-ref", "HEAD"]),
        "pr/42"
    );

    // Dirty tracked file refuses branch checkout without modifying working bytes.
    git(&pair.local, &["switch", "main"]);
    fs::write(pair.local.join("notes"), "unsaved local edit\n").unwrap();
    let dirty_err = pair.execute(Remote::CheckoutPullRequest {
        name: "origin".into(),
        remote_ref: "refs/pull/42/head".into(),
        branch: "pr/42-dirty".into(),
        worktree_path: None,
    });
    assert!(dirty_err.is_err());
    assert_eq!(
        fs::read_to_string(pair.local.join("notes")).unwrap(),
        "unsaved local edit\n"
    );

    // Clean up dirty edit, then occupy `pr/42` in a sibling linked worktree.
    git(&pair.local, &["checkout", "--", "notes"]);
    let sibling = pair.root.path().join("sibling-wt");
    git(
        &pair.local,
        &["worktree", "add", sibling.to_str().unwrap(), "pr/42"],
    );
    let occupied_err = pair.execute(Remote::CheckoutPullRequest {
        name: "origin".into(),
        remote_ref: "refs/pull/42/head".into(),
        branch: "pr/42".into(),
        worktree_path: None,
    });
    assert!(occupied_err.is_err());
}

#[test]
fn checkout_mr_in_new_worktree_preserves_original_checkout_and_rejects_bad_destinations() {
    let pair = Pair::new();
    let mr_oid = setup_pr_ref(&pair, "refs/merge-requests/17/head", "mr 17 change");
    let orig_head = git(&pair.local, &["rev-parse", "HEAD"]);

    // Leave uncommitted changes in original checkout to prove worktree checkout preserves them.
    fs::write(pair.local.join("notes"), "keep my edits\n").unwrap();

    let dest = pair.root.path().join("mr-17-review");
    let success = pair
        .execute(Remote::CheckoutPullRequest {
            name: "origin".into(),
            remote_ref: "refs/merge-requests/17/head".into(),
            branch: "mr/17".into(),
            worktree_path: Some(dest.to_str().unwrap().into()),
        })
        .unwrap();
    assert_eq!(success.open.as_deref(), dest.to_str());
    assert_eq!(git(&dest, &["rev-parse", "HEAD"]), mr_oid);
    assert_eq!(git(&dest, &["rev-parse", "--abbrev-ref", "HEAD"]), "mr/17");

    // Original worktree HEAD and uncommitted bytes remain untouched.
    assert_eq!(git(&pair.local, &["rev-parse", "HEAD"]), orig_head);
    assert_eq!(
        fs::read_to_string(pair.local.join("notes")).unwrap(),
        "keep my edits\n"
    );

    // Existing non-empty destination is refused.
    let existing = pair.root.path().join("already-here");
    fs::create_dir(&existing).unwrap();
    fs::write(existing.join("file"), "data").unwrap();
    assert!(
        pair.execute(Remote::CheckoutPullRequest {
            name: "origin".into(),
            remote_ref: "refs/merge-requests/17/head".into(),
            branch: "mr/17-dup".into(),
            worktree_path: Some(existing.to_str().unwrap().into()),
        })
        .is_err()
    );

    // Destination inside `.git` is refused.
    let inside_git = pair.local.join(".git").join("escape");
    assert!(
        pair.execute(Remote::CheckoutPullRequest {
            name: "origin".into(),
            remote_ref: "refs/merge-requests/17/head".into(),
            branch: "mr/17-git".into(),
            worktree_path: Some(inside_git.to_str().unwrap().into()),
        })
        .is_err()
    );
}

#[test]
fn checkout_pr_rejects_non_pr_refs_and_remote_remove_clarifies_hosted_repo_is_untouched() {
    let pair = Pair::new();
    for bad_ref in [
        "refs/heads/main",
        "refs/pull/42/merge",
        "refs/pull/abc/head",
        "refs/pull/0/head",
        "--upload-pack=evil",
        "../foo",
        "",
    ] {
        assert!(
            pair.execute(Remote::CheckoutPullRequest {
                name: "origin".into(),
                remote_ref: bad_ref.into(),
                branch: "pr/bad".into(),
                worktree_path: None,
            })
            .is_err(),
            "should reject ref {bad_ref:?}"
        );
    }

    // Remote removal preview must explicitly state the hosted repository is not deleted,
    // and removing the local remote leaves the bare remote intact.
    let (id, s) = snapshot(&pair.git, &pair.local);
    let remove_req = Request::Remote(Box::new(Remote::Remove {
        name: "origin".into(),
    }));
    let plan = preview_action(&pair.git, &id, &s, &remove_req);
    let lower = plan.description.to_ascii_lowercase();
    assert!(
        lower.contains("hosted repository") && lower.contains("not"),
        "expected hosted repo clarity in preview: {}",
        plan.description
    );
    apply(&pair.git, &id, &basis(&s), &remove_req, &plan).unwrap();
    assert!(pair.remote.exists());
    assert!(!git(&pair.remote, &["rev-parse", "HEAD"]).is_empty());
}
