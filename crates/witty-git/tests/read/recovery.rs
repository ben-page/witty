//! Isolated synthetic checkouts for recovery, splitting, patch transfer and bisect.
//! Extra `guards` exercise restart, failed recovery and collision cases.
//! The `selection` tests cover patch export from the context menus.
mod guards;
mod selection;

use super::{apply, basis, git, prepare, repo, snapshot};
use std::{fs, path::PathBuf};
use tempfile::TempDir;
use witty_core::git::{
    Snapshot,
    recovery::{Details, Mark, Mode, Request as Action, Source},
    write::{self, Prepared, Preview, Problem, Request, Success},
};
use witty_git::Git;

struct Repo {
    home: TempDir,
    dir: PathBuf,
    reader: Git,
}

impl Repo {
    fn new() -> Self {
        let (home, reader) = repo();
        let dir = home.path().join("repo");
        fs::write(
            home.path().join(".gitconfig"),
            "[user]\nname = Witty test\nemail = nobody@example.invalid\n",
        )
        .unwrap();
        fs::write(dir.join("a"), "first\n").unwrap();
        git(&dir, &["add", "--", "a"]);
        git(&dir, &["commit", "-m", "base"]);
        git(&dir, &["switch", "-c", "topic"]);
        Self { home, dir, reader }
    }

    fn board(&self) -> Snapshot {
        snapshot(&self.reader, &self.dir).1
    }

    fn preview(&self, action: Action) -> Result<Prepared, Problem> {
        let (id, board) = snapshot(&self.reader, &self.dir);
        prepare(&self.reader, &id, &basis(&board), &request(action))
    }

    fn run(&self, action: Action) -> Result<Success, Problem> {
        let (id, board) = snapshot(&self.reader, &self.dir);
        let base = basis(&board);
        let req = request(action);
        let plan = confirmed(prepare(&self.reader, &id, &base, &req)?);
        apply(&self.reader, &id, &base, &req, &plan)
    }

    fn change(&self, edit: &str) {
        fs::write(self.dir.join("a"), edit).unwrap();
    }

    fn head(&self) -> String {
        self.board().head.unwrap()
    }
}

fn confirmed(prepared: Prepared) -> Preview {
    let Prepared::Confirm(p) = prepared else {
        panic!("expected a write preview")
    };
    p
}

fn request(action: Action) -> Request {
    Request::Recovery(Box::new(action))
}

impl Repo {
    fn commit(&self, value: &str) -> String {
        self.change(value);
        git(&self.dir, &["commit", "-am", value]);
        self.head()
    }
    fn details(&self, action: Action) -> Details {
        let Prepared::Details(write::Details::Recovery(d)) = self.preview(action).unwrap() else {
            panic!("expected a lookup")
        };
        *d
    }
}

#[test]
fn reset_modes_preserve_tip_and_recover_without_switching() {
    for mode in [Mode::Soft, Mode::Mixed, Mode::Hard] {
        let repo = Repo::new();
        let base = repo.head();
        let tip = repo.commit("next");
        repo.change("local");
        let action = Action::Reset {
            at: base.clone(),
            mode,
        };
        let plan = confirmed(repo.preview(action.clone()).unwrap());
        assert!(plan.destructive);
        assert!(
            plan.description
                .contains(&format!("refs/witty/recovery/{tip}"))
        );
        repo.run(action).unwrap();
        assert_eq!(repo.head(), base);
        assert_eq!(
            fs::read_to_string(repo.dir.join("a")).unwrap(),
            if mode == Mode::Hard {
                "first\n"
            } else {
                "local"
            }
        );
        assert_eq!(
            git(&repo.dir, &["show", ":a"]).trim(),
            if mode == Mode::Soft { "next" } else { "first" }
        );
        let Details::Log(entries) = repo.details(Action::Log) else {
            panic!()
        };
        assert!(entries.iter().any(|e| e.oid == tip));
        let recover = Action::Recover {
            at: tip.clone(),
            name: "found".into(),
        };
        repo.run(recover.clone()).unwrap();
        assert_eq!(git(&repo.dir, &["rev-parse", "found"]).trim(), tip);
        assert!(repo.run(recover).is_err());
        assert_eq!(repo.head(), base);
    }
}

#[test]
fn hard_reset_checks_reviewed_content_and_hidden_changes() {
    let repo = Repo::new();
    let at = repo.head();
    repo.commit("next");
    repo.change("local");
    let (id, board) = snapshot(&repo.reader, &repo.dir);
    let base = basis(&board);
    let req = request(Action::Reset {
        at: at.clone(),
        mode: Mode::Hard,
    });
    let plan = confirmed(prepare(&repo.reader, &id, &base, &req).unwrap());
    repo.change("other");
    assert!(apply(&repo.reader, &id, &base, &req, &plan).is_err());
    git(&repo.dir, &["update-index", "--assume-unchanged", "a"]);
    assert!(
        repo.run(Action::Reset {
            at,
            mode: Mode::Hard
        })
        .is_err()
    );
    assert_eq!(fs::read_to_string(repo.dir.join("a")).unwrap(), "other");
}

#[test]
fn split_preserves_final_tree_and_original_tip() {
    let repo = Repo::new();
    fs::write(repo.dir.join("b"), "new").unwrap();
    git(&repo.dir, &["add", "b"]);
    let tip = repo.commit("next");
    let Details::Split { paths, .. } = repo.details(Action::InspectSplit) else {
        panic!()
    };
    assert_eq!(paths, ["a", "b"]);
    let split = |rows| Action::Split {
        rows,
        first: "part one".into(),
        second: "part two".into(),
    };
    for bad in [vec![], vec![0, 1], vec![0, 0], vec![9]] {
        assert!(repo.preview(split(bad)).is_err());
    }
    repo.run(split(vec![1])).unwrap();
    assert_eq!(git(&repo.dir, &["show", "HEAD^:a"]).trim(), "first");
    assert_eq!(git(&repo.dir, &["show", "HEAD^:b"]).trim(), "new");
    assert_eq!(
        git(&repo.dir, &["rev-parse", "HEAD^{tree}"]),
        git(&repo.dir, &["rev-parse", &format!("{tip}^{{tree}}")])
    );
    assert_eq!(
        git(
            &repo.dir,
            &["rev-parse", &format!("refs/witty/recovery/{tip}")]
        )
        .trim(),
        tip
    );
    assert!(repo.board().files.is_empty());
}

#[test]
fn patch_roundtrip_checks_contents_before_applying() {
    let repo = Repo::new();
    let check = |working: &[u8], staged: &[u8]| {
        assert_eq!(fs::read(repo.dir.join("a")).unwrap(), working);
        assert_eq!(
            super::git_bytes(&repo.dir, &["cat-file", "blob", ":a"]),
            staged
        );
    };
    let path = repo
        .home
        .path()
        .join("diff.patch")
        .to_str()
        .unwrap()
        .to_owned();
    repo.change("hello");
    let export = Action::Export {
        source: Source::Working,
        path: path.clone(),
    };
    repo.run(export.clone()).unwrap();
    assert!(repo.preview(export).is_err());
    let import = Action::Import { path: path.clone() };
    assert!(repo.preview(import.clone()).is_err());
    check(b"hello", b"first\n");

    // A byte-for-byte rewrite can leave the index stat data out of date.
    // Let Git restore the tracked file before checking the patch with --index.
    git(&repo.dir, &["restore", "--worktree", "--", "a"]);
    check(b"first\n", b"first\n");
    let (id, board) = snapshot(&repo.reader, &repo.dir);
    let base = basis(&board);
    let req = request(import.clone());
    let plan = confirmed(prepare(&repo.reader, &id, &base, &req).unwrap());
    assert!(plan.description.contains("hello"));
    let refuse = |working: &[u8], staged: &[u8]| {
        assert!(apply(&repo.reader, &id, &base, &req, &plan).is_err());
        check(working, staged);
    };

    let content = fs::read_to_string(&path).unwrap();
    fs::write(&path, b"oops").unwrap();
    refuse(b"first\n", b"first\n");
    // A different patch that also applies must not inherit the confirmation.
    fs::write(&path, content.replace("+hello", "+other")).unwrap();
    let other = confirmed(repo.preview(import.clone()).unwrap());
    assert!(other.description.contains("other"));
    refuse(b"first\n", b"first\n");
    fs::write(&path, content).unwrap();

    repo.change("local\n");
    refuse(b"local\n", b"first\n");
    git(&repo.dir, &["add", "--", "a"]);
    git(
        &repo.dir,
        &["restore", "--source=HEAD", "--worktree", "--", "a"],
    );
    refuse(b"first\n", b"local\n");

    git(
        &repo.dir,
        &[
            "restore",
            "--source=HEAD",
            "--staged",
            "--worktree",
            "--",
            "a",
        ],
    );
    check(b"first\n", b"first\n");
    repo.run(import).unwrap();
    check(b"hello", b"hello");
}

#[test]
fn bisect_tracks_good_bad_skip_and_restores_start() {
    let repo = Repo::new();
    let good = repo.head();
    let revisions: Vec<_> = (1..=8).map(|i| repo.commit(&i.to_string())).collect();
    let bad = repo.head();
    repo.run(Action::Start {
        good: good.clone(),
        bad: bad.clone(),
    })
    .unwrap();
    assert!(
        repo.preview(Action::Reset {
            at: good,
            mode: Mode::Hard
        })
        .is_err()
    );
    repo.run(Action::Bisect(Mark::Skip)).unwrap();
    for _ in 0..7 {
        let Details::Bisect { text, done, .. } = repo.details(Action::Status) else {
            panic!()
        };
        if done {
            assert!(text.contains(&revisions[5]));
            break;
        }
        let i = revisions.iter().position(|r| r == &repo.head()).unwrap();
        repo.run(Action::Bisect(if i >= 5 { Mark::Bad } else { Mark::Good }))
            .unwrap();
    }
    assert!(matches!(
        repo.details(Action::Status),
        Details::Bisect { done: true, .. }
    ));
    let log = git(&repo.dir, &["bisect", "log"]);
    assert!(
        log.contains("# first ") && log.contains(&revisions[5]),
        "{log}"
    );
    repo.run(Action::Bisect(Mark::Reset)).unwrap();
    assert_eq!(repo.head(), bad);
    assert_eq!(
        git(&repo.dir, &["branch", "--show-current"]).trim(),
        "topic"
    );
}
