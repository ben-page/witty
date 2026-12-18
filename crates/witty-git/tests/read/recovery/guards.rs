//! Additional isolated recovery checks for unusual paths and interrupted searches.
use super::*;
use witty_core::git::{integration, rewrite};

#[test]
fn find_lost_branch_tip_and_restore_its_tree() {
    let repo = Repo::new();
    git(&repo.dir, &["switch", "-c", "lost"]);
    let tip = repo.commit("missing");
    git(&repo.dir, &["switch", "topic"]);
    git(&repo.dir, &["branch", "-D", "lost"]);
    let Details::Log(entries) = repo.details(Action::Lost) else {
        panic!()
    };
    assert!(
        entries
            .iter()
            .any(|e| e.oid == tip && e.label.contains("missing"))
    );
    repo.run(Action::Recover {
        at: tip,
        name: "restored".into(),
    })
    .unwrap();
    assert_eq!(git(&repo.dir, &["show", "restored:a"]), "missing");
}

#[test]
fn hard_reset_preserves_untracked_and_ignored_collisions() {
    for ignore in [false, true] {
        let repo = Repo::new();
        let name = repo.dir.join("b");
        fs::write(&name, "committed").unwrap();
        git(&repo.dir, &["add", "b"]);
        let at = repo.commit("more");
        git(&repo.dir, &["rm", "b"]);
        repo.commit("again");
        if ignore {
            fs::write(repo.dir.join(".git/info/exclude"), "b\n").unwrap();
        }
        fs::write(&name, "private").unwrap();
        assert!(
            repo.run(Action::Reset {
                at,
                mode: Mode::Hard
            })
            .is_err()
        );
        assert_eq!(fs::read_to_string(name).unwrap(), "private");
    }
}

#[test]
fn a_conflicting_backup_ref_cannot_be_replaced() {
    let repo = Repo::new();
    let at = repo.head();
    let tip = repo.commit("next");
    let name = format!("refs/witty/recovery/{tip}");
    git(&repo.dir, &["update-ref", &name, &at]);
    assert!(
        repo.run(Action::Reset {
            at: at.clone(),
            mode: Mode::Hard
        })
        .is_err()
    );
    assert_eq!(git(&repo.dir, &["rev-parse", &name]), at);
    assert_eq!(repo.head(), tip);
}

#[test]
fn binary_commit_patch_exports_to_a_new_file_only() {
    let repo = Repo::new();
    let file = repo.dir.join("-binary");
    let blob = [0, 0, 254, 255, 1, 2];
    fs::write(&file, blob).unwrap();
    git(&repo.dir, &["add", "--", "-binary"]);
    git(&repo.dir, &["commit", "-m", "blob"]);
    let path = repo
        .home
        .path()
        .join("diff.patch")
        .to_str()
        .unwrap()
        .to_owned();
    repo.run(Action::Export {
        path: path.clone(),
        source: Source::Commit(repo.head()),
    })
    .unwrap();
    git(&repo.dir, &["revert", "--no-edit", "HEAD"]);
    repo.run(Action::Import { path }).unwrap();
    assert_eq!(fs::read(file).unwrap(), blob);
    assert!(
        repo.preview(Action::Export {
            path: repo.dir.join("a").to_str().unwrap().into(),
            source: Source::Staged
        })
        .is_err()
    );
}

#[test]
fn bisect_reports_ambiguous_skips_and_can_reset() {
    let repo = Repo::new();
    let good = repo.head();
    let skipped = repo.commit("cannot test");
    let bad = repo.commit("broken");
    repo.run(Action::Start {
        good,
        bad: bad.clone(),
    })
    .unwrap();
    repo.run(Action::Bisect(Mark::Skip)).unwrap();
    let Details::Bisect { text, done, .. } = repo.details(Action::Status) else {
        panic!()
    };
    assert!(
        done && text.contains(&skipped) && text.contains(&bad),
        "{text}"
    );
    assert!(repo.preview(Action::Bisect(Mark::Good)).is_err());
    repo.run(Action::Bisect(Mark::Reset)).unwrap();
    assert_eq!(repo.head(), bad);
}

#[test]
fn split_at_rebase_edit_and_continue_with_identical_tree() {
    let repo = Repo::new();
    fs::write(repo.dir.join("b"), "present").unwrap();
    git(&repo.dir, &["add", "b"]);
    let first = repo.commit("both");
    let tip = repo.commit("later");
    let change = |request: Request| {
        let (id, s) = snapshot(&repo.reader, &repo.dir);
        let base = basis(&s);
        let plan = confirmed(prepare(&repo.reader, &id, &base, &request).unwrap());
        apply(&repo.reader, &id, &base, &request, &plan).unwrap();
    };
    let steps = vec![
        rewrite::Step {
            oid: first.clone(),
            action: rewrite::Action::Edit,
            message: String::new(),
        },
        rewrite::Step {
            oid: tip.clone(),
            action: rewrite::Action::Pick,
            message: String::new(),
        },
    ];
    change(Request::Rewrite(Box::new(rewrite::Request::Start(
        rewrite::Plan {
            first,
            head: tip.clone(),
            onto: None,
            steps,
        },
    ))));
    repo.run(Action::Split {
        rows: vec![1],
        first: "add b".into(),
        second: "update a".into(),
    })
    .unwrap();
    change(Request::Integration(Box::new(
        integration::Request::Transition(integration::Action::Continue),
    )));
    assert_eq!(git(&repo.dir, &["branch", "--show-current"]), "topic");
    assert_eq!(git(&repo.dir, &["rev-list", "--count", "HEAD"]), "4");
    assert_eq!(
        git(&repo.dir, &["rev-parse", "HEAD^{tree}"]),
        git(&repo.dir, &["rev-parse", &format!("{tip}^{{tree}}")])
    );
}

#[test]
fn a_dangling_symbolic_backup_is_never_replaced() {
    let repo = Repo::new();
    let at = repo.head();
    let tip = repo.commit("next");
    let name = format!("refs/witty/recovery/{tip}");
    git(&repo.dir, &["symbolic-ref", &name, "refs/heads/dangling"]);
    assert!(
        repo.run(Action::Reset {
            at,
            mode: Mode::Hard
        })
        .is_err()
    );
    assert_eq!(
        git(&repo.dir, &["symbolic-ref", &name]),
        "refs/heads/dangling"
    );
    assert_eq!(repo.head(), tip);
}

#[test]
fn recovery_is_available_even_on_an_unborn_branch() {
    let repo = Repo::new();
    let tip = repo.commit("rescued");
    git(&repo.dir, &["switch", "--orphan", "empty"]);
    let Details::Log(entries) = repo.details(Action::Log) else {
        panic!()
    };
    assert!(entries.iter().any(|e| e.oid == tip));
    repo.run(Action::Recover {
        at: tip,
        name: "recover".into(),
    })
    .unwrap();
    assert_eq!(git(&repo.dir, &["show", "recover:a"]), "rescued");
}

#[test]
fn staged_binary_export_and_import_preserve_newline_paths() {
    let repo = Repo::new();
    let path = repo
        .home
        .path()
        .join("staged.patch")
        .to_str()
        .unwrap()
        .to_owned();
    let file = repo.dir.join(":\n[*]");
    fs::write(&file, [0, 1, 2, 3]).unwrap();
    git(&repo.dir, &["add", "--all"]);
    repo.run(Action::Export {
        source: Source::Staged,
        path: path.clone(),
    })
    .unwrap();
    git(&repo.dir, &["restore", "--staged", "--worktree", "--", "."]);
    repo.run(Action::Import { path }).unwrap();
    assert_eq!(fs::read(file).unwrap(), [0, 1, 2, 3]);
}

#[test]
fn hard_reset_to_same_head_refuses_an_ignored_directory_in_the_way() {
    let repo = Repo::new();
    let at = repo.head();
    fs::rename(repo.dir.join("a"), repo.home.path().join("saved")).unwrap();
    fs::create_dir(repo.dir.join("a")).unwrap();
    fs::write(repo.dir.join(".git/info/exclude"), "a/\n").unwrap();
    fs::write(repo.dir.join("a/secret"), "keep").unwrap();
    assert!(
        repo.preview(Action::Reset {
            at,
            mode: Mode::Hard
        })
        .is_err()
    );
}

#[test]
fn untracked_siblings_survive_a_hard_reset() {
    let repo = Repo::new();
    let at = repo.head();
    repo.commit("next");
    fs::write(repo.dir.join("b"), "keep").unwrap();
    repo.run(Action::Reset {
        at,
        mode: Mode::Hard,
    })
    .unwrap();
    assert_eq!(fs::read_to_string(repo.dir.join("b")).unwrap(), "keep");
}
