//! Patch exports scoped to specific status rows or immutable comparisons.
use super::*;
#[test]
fn selected_patch_exports_distinct_index_worktree_and_binary_untracked_files() {
    let repo = Repo::new();
    let (tmp, dir) = (&repo.home, &repo.dir);
    fs::write(dir.join("a"), "base\n").unwrap();
    git(dir, &["add", "a"]);
    git(dir, &["commit", "-m", "base"]);
    fs::write(dir.join("a"), "index\n").unwrap();
    git(dir, &["add", "a"]);
    fs::write(dir.join("a"), "working\n").unwrap();
    fs::write(dir.join("b [1]"), [0, 3, 1, 255]).unwrap();
    fs::write(dir.join("excluded"), "not selected").unwrap();
    for staged in [true, false] {
        let path = tmp.path().join(if staged {
            "index.patch"
        } else {
            "working.patch"
        });
        let req = Action::Export {
            source: Source::Files {
                staged,
                rows: if staged { vec![0] } else { vec![0, 1] },
            },
            path: path.to_str().unwrap().into(),
        };
        repo.run(req.clone()).unwrap();
        assert!(repo.preview(req).is_err());
        let body = fs::read_to_string(&path).unwrap();
        assert_eq!(body.contains("+index"), staged);
        assert_eq!(body.contains("+working"), !staged);
        assert_eq!(body.contains("GIT binary patch"), !staged);
        assert!(!body.contains("excluded"));
        let extra = if staged { "--cached" } else { "--binary" };
        git(
            dir,
            &[
                "apply",
                "--check",
                "--reverse",
                extra,
                path.to_str().unwrap(),
            ],
        );
    }
}

#[test]
fn comparison_patch_uses_both_endpoints_and_never_clobbers() {
    use witty_core::git::Comparison;
    let repo = Repo::new();
    let (tmp, dir) = (&repo.home, &repo.dir);
    let mut ids = vec![];
    for name in ["one", "two", "three"] {
        fs::write(dir.join(name), name).unwrap();
        git(dir, &["add", name]);
        git(dir, &["commit", "-m", name]);
        ids.push(git(dir, &["rev-parse", "HEAD"]));
    }
    let path = tmp.path().join("result.patch");
    let req = Action::Export {
        source: Source::Range(Comparison {
            from: Some(ids[0].clone()),
            to: ids[2].clone(),
            merge_base: false,
        }),
        path: path.to_str().unwrap().into(),
    };
    repo.run(req).unwrap();
    let body = fs::read_to_string(&path).unwrap();
    assert!(body.contains("b/two") && body.contains("b/three") && !body.contains("b/one"));
    git(
        dir,
        &["apply", "--check", "--reverse", path.to_str().unwrap()],
    );
    let target = tmp.path().join("new.patch");
    let single = Action::Export {
        source: Source::Commit(ids[0].clone()),
        path: target.to_str().unwrap().into(),
    };
    repo.run(single).unwrap();
    assert!(fs::read_to_string(target).unwrap().contains("b/one"));
}

#[test]
fn selected_patch_rejects_stale_or_duplicate_files() {
    let repo = Repo::new();
    let (tmp, reader, dir) = (&repo.home, &repo.reader, &repo.dir);
    let path = tmp.path().join("result.patch");
    fs::write(dir.join("x"), "before").unwrap();
    let req = |rows| Action::Export {
        source: Source::Files {
            staged: false,
            rows,
        },
        path: path.to_str().unwrap().into(),
    };
    assert!(repo.preview(req(vec![0, 0])).is_err());
    let (id, s) = snapshot(reader, dir);
    let r = Request::Recovery(Box::new(req(vec![0])));
    let Prepared::Confirm(p) = prepare(reader, &id, &basis(&s), &r).unwrap() else {
        panic!()
    };
    fs::write(dir.join("x"), "after").unwrap();
    assert!(apply(reader, &id, &basis(&s), &r, &p).is_err());
    assert!(!path.exists());
}
