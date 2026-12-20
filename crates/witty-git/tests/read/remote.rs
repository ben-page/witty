//! No real network or credentials. Each test owns its git config and every peer.
use super::*;
use witty_core::git::{
    remote::Request as Remote,
    write::{Prepared, Request},
};

fn preview_action(
    git: &Git,
    id: &Identity,
    s: &Snapshot,
    r: &Request,
) -> witty_core::git::write::Preview {
    let Prepared::Confirm(action) = prepare(git, id, &basis(s), r).unwrap() else {
        panic!()
    };
    action
}

#[test]
fn changing_head_between_confirmation_and_execution_refuses_the_request() {
    let (tmp, adapter) = repo();
    let dir = tmp.path().join("repo");
    let (id, board) = snapshot(&adapter, &dir);
    let request = Request::Remote(Box::new(Remote::Add {
        name: "origin".into(),
        url: tmp.path().join("peer").to_str().unwrap().into(),
    }));
    let action = preview_action(&adapter, &id, &board, &request);
    assert!(git(&dir, &["remote"]).is_empty());
    git(&dir, &["commit", "--allow-empty", "-m", "concurrent"]);
    assert!(apply(&adapter, &id, &basis(&board), &request, &action).is_err());
    assert!(git(&dir, &["remote"]).is_empty());
}
mod checkout_pr;
mod create;
mod hardening;

use std::path::PathBuf;
use witty_core::git::{
    remote::{Mode, Strategy},
    write::{Problem, Success},
};

struct Pair {
    root: TempDir,
    git: Git,
    local: PathBuf,
    remote: PathBuf,
    peer: PathBuf,
}

impl Pair {
    fn new() -> Self {
        let (tmp, adapter) = repo();
        let home = tmp.path();
        fs::write(
            home.join(".gitconfig"),
            "[user]\nname=Writer\nemail=test@example.invalid\n",
        )
        .unwrap();
        let dir = home.join("repo");
        fs::write(dir.join("notes"), "base\n").unwrap();
        git(&dir, &["add", "notes"]);
        git(&dir, &["commit", "-m", "initial"]);
        git(home, &["clone", "--bare", "repo", "origin"]);
        git(
            &dir,
            &[
                "remote",
                "add",
                "origin",
                home.join("origin").to_str().unwrap(),
            ],
        );
        git(&dir, &["fetch", "origin"]);
        git(&dir, &["branch", "--set-upstream-to=origin/main"]);
        git(home, &["clone", "origin", "peer"]);
        Self {
            git: adapter,
            local: dir,
            remote: home.join("origin"),
            peer: home.join("peer"),
            root: tmp,
        }
    }

    fn execute(&self, request: Remote) -> Result<Success, Problem> {
        let (id, s) = snapshot(&self.git, &self.local);
        let request = Request::Remote(Box::new(request));
        let Prepared::Confirm(p) = prepare(&self.git, &id, &basis(&s), &request)? else {
            panic!()
        };
        apply(&self.git, &id, &basis(&s), &request, &p)
    }
    fn commit(dir: &Path, text: &str) -> String {
        fs::write(dir.join("notes"), format!("{text}\n")).unwrap();
        git(dir, &["commit", "-am", text]);
        git(dir, &["rev-parse", "HEAD"])
    }

    fn push(mode: Mode) -> Remote {
        Remote::Push {
            name: "origin".into(),
            source: if mode == Mode::Delete {
                String::new()
            } else {
                "topic".into()
            },
            destination: "published".into(),
            tag: false,
            mode,
            track: mode == Mode::Publish,
        }
    }

    fn publish(&self) -> String {
        git(&self.local, &["switch", "-c", "topic"]);
        let id = Self::commit(&self.local, "publish this");
        self.execute(Self::push(Mode::Publish)).unwrap();
        assert_eq!(git(&self.remote, &["rev-parse", "published"]), id);
        assert_eq!(
            git(&self.local, &["rev-parse", "--abbrev-ref", "@{u}"]),
            "origin/published"
        );
        id
    }

    fn inspect(&self) -> witty_core::git::remote::Details {
        let (id, s) = snapshot(&self.git, &self.local);
        let Prepared::Details(witty_core::git::write::Details::Remote(d)) = prepare(
            &self.git,
            &id,
            &basis(&s),
            &Request::Remote(Box::new(Remote::Inspect)),
        )
        .unwrap() else {
            panic!()
        };
        *d
    }
}

#[test]
fn edit_rechecks_effective_urls_and_confidential_config_never_leaves_the_adapter() {
    let p = Pair::new();
    let path = p.peer.to_str().unwrap();
    p.execute(Remote::Add {
        name: "peer".into(),
        url: path.into(),
    })
    .unwrap();
    assert_eq!(p.inspect().remotes.len(), 2);
    let (id, s) = snapshot(&p.git, &p.local);
    let r = Request::Remote(Box::new(Remote::Edit {
        name: "peer".into(),
        url: p.remote.to_str().unwrap().into(),
    }));
    let plan = preview_action(&p.git, &id, &s, &r);
    git(
        &p.local,
        &[
            "remote",
            "set-url",
            "peer",
            "https://secret:token@host/hidden",
        ],
    );
    assert!(apply(&p.git, &id, &basis(&s), &r, &plan).is_err());
    assert!(!format!("{:?}", p.inspect()).contains("secret"));
    let Prepared::Confirm(replace) = prepare(&p.git, &id, &basis(&s), &r).unwrap() else {
        panic!()
    };
    assert!(!replace.description.contains("secret"));
    apply(&p.git, &id, &basis(&s), &r, &replace).unwrap();
    assert_eq!(
        git(&p.local, &["remote", "get-url", "peer"]),
        p.remote.to_str().unwrap()
    );
    p.execute(Remote::Remove {
        name: "peer".into(),
    })
    .unwrap();
    assert_eq!(git(&p.local, &["remote"]), "origin");
}

#[test]
fn a_changed_remote_and_concurrent_fetch_cannot_overwrite_the_competing_push() {
    let p = Pair::new();
    let old = p.publish();
    git(&p.peer, &["fetch", "origin"]);
    git(&p.peer, &["switch", "--track", "origin/published"]);
    let other = Pair::commit(&p.peer, "other writer");
    git(&p.local, &["commit", "--amend", "-m", "rewritten"]);
    let (id, s) = snapshot(&p.git, &p.local);
    let r = Request::Remote(Box::new(Pair::push(Mode::Lease)));
    let plan = preview_action(&p.git, &id, &s, &r);
    assert!(plan.destructive && plan.description.contains(&old));
    git(&p.peer, &["push", "origin", "published"]);
    git(&p.local, &["fetch", "origin"]);
    assert!(apply(&p.git, &id, &basis(&s), &r, &plan).is_err());
    assert_eq!(git(&p.remote, &["rev-parse", "published"]), other);
    assert!(p.execute(Pair::push(Mode::Publish)).is_err());
    p.execute(Pair::push(Mode::Lease)).unwrap();
    assert_eq!(
        git(&p.remote, &["rev-parse", "published"]),
        git(&p.local, &["rev-parse", "HEAD"])
    );
    p.execute(Pair::push(Mode::Delete)).unwrap();
    assert!(git(&p.remote, &["branch", "--list", "published"]).is_empty());
}

#[test]
fn fetch_tracks_only_that_namespace_and_prune_requires_a_fresh_plan() {
    let p = Pair::new();
    git(&p.remote, &["branch", "old"]);
    git(&p.remote, &["tag", "unrelated"]);
    p.execute(Remote::Fetch {
        name: "origin".into(),
        prune: false,
    })
    .unwrap();
    assert_eq!(
        git(&p.local, &["rev-parse", "origin/old"]),
        git(&p.remote, &["rev-parse", "old"])
    );
    assert!(git(&p.local, &["tag", "--list"]).is_empty());
    git(&p.remote, &["branch", "-d", "old"]);
    let (id, s) = snapshot(&p.git, &p.local);
    let r = Request::Remote(Box::new(Remote::Fetch {
        name: "origin".into(),
        prune: true,
    }));
    let plan = preview_action(&p.git, &id, &s, &r);
    assert!(plan.description.contains("origin/old") && plan.destructive);
    git(&p.remote, &["branch", "fresh"]);
    assert!(apply(&p.git, &id, &basis(&s), &r, &plan).is_err());
    p.execute(Remote::Fetch {
        name: "origin".into(),
        prune: true,
    })
    .unwrap();
    assert!(git(&p.local, &["branch", "-r", "--list", "origin/old"]).is_empty());
}

#[test]
fn fetch_inspect_pull_conflict_resolve_and_push() {
    let p = Pair::new();
    let local = Pair::commit(&p.local, "our line");
    let incoming = Pair::commit(&p.peer, "their line");
    git(&p.peer, &["push", "origin", "main"]);
    p.execute(Remote::Fetch {
        name: "origin".into(),
        prune: false,
    })
    .unwrap();
    let d = p.inspect();
    assert_eq!(d.incoming[0].oid, incoming);
    assert_eq!(d.outgoing[0].oid, local);
    let pull = |strategy| Remote::Pull {
        name: "origin".into(),
        branch: "main".into(),
        strategy,
    };
    assert!(p.execute(pull(Strategy::FastForward)).is_err());
    assert_eq!(git(&p.local, &["rev-parse", "HEAD"]), local);
    assert!(p.execute(pull(Strategy::Merge)).is_err());
    let (_, s) = snapshot(&p.git, &p.local);
    assert!(s.ongoing.is_some() && s.files[0].conflict);
    fs::write(p.local.join("notes"), "their line\nour line\n").unwrap();
    git(&p.local, &["commit", "-am", "resolved"]);
    p.execute(Remote::Push {
        name: "origin".into(),
        source: "main".into(),
        destination: "main".into(),
        tag: false,
        mode: Mode::Publish,
        track: false,
    })
    .unwrap();
    assert_eq!(
        git(&p.remote, &["show", "main:notes"]),
        "their line\nour line"
    );
}

#[test]
fn push_only_the_selected_tag_even_when_configured_to_follow_all_tags() {
    let p = Pair::new();
    git(&p.local, &["tag", "-a", "-m", "release", "v1"]);
    git(&p.local, &["tag", "-a", "-m", "private", "draft"]);
    fs::write(
        p.root.path().join(".gitconfig"),
        "[push]\nfollowTags=true\n",
    )
    .unwrap();
    p.execute(Remote::Push {
        name: "origin".into(),
        source: "v1".into(),
        destination: "v1".into(),
        tag: true,
        mode: Mode::Publish,
        track: false,
    })
    .unwrap();
    assert_eq!(git(&p.remote, &["tag"]), "v1");
    assert_eq!(
        git(&p.remote, &["rev-parse", "v1"]),
        git(&p.local, &["rev-parse", "v1"])
    );
}
