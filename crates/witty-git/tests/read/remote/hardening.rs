//! An unattended task must keep its approved endpoint. Named transports must never
//! update another peer's namespace, local branches or arbitrary symbolic destinations.

use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use witty_core::git::write::Control;

fn fetch(prune: bool) -> Remote {
    Remote::Fetch {
        name: "origin".into(),
        prune,
    }
}

fn pull() -> Remote {
    Remote::Pull {
        name: "origin".into(),
        branch: "main".into(),
        strategy: Strategy::FastForward,
    }
}

fn push() -> Remote {
    Remote::Push {
        name: "origin".into(),
        source: "main".into(),
        destination: "published".into(),
        tag: false,
        mode: Mode::Publish,
        track: false,
    }
}

struct Watch<'a> {
    permit: Option<&'a str>,
    contacted: AtomicBool,
}

impl Control for Watch<'_> {
    fn background(&self) -> bool {
        true
    }

    fn permitted_peer(&self) -> Option<&str> {
        self.permit
    }

    fn progress(&self, text: &str) {
        if text.contains("advertised") || text.contains("Fetching") {
            self.contacted.store(true, Ordering::Relaxed);
        }
    }
}

fn rejected(p: &Pair, r: Remote) -> Problem {
    let (id, s) = snapshot(&p.git, &p.local);
    prepare(&p.git, &id, &basis(&s), &Request::Remote(Box::new(r))).unwrap_err()
}

fn config(p: &Pair, text: &str) {
    fs::write(p.local.parent().unwrap().join(".gitconfig"), text).unwrap();
}

#[test]
fn watch_requires_the_pinned_endpoint_even_when_pruning() {
    let p = Pair::new();
    let (id, s) = snapshot(&p.git, &p.local);
    let r = Request::Remote(Box::new(fetch(false)));
    let plan = preview_action(&p.git, &id, &s, &r);
    assert_eq!(plan.watch.as_deref(), p.remote.to_str());
    let prune = Request::Remote(Box::new(fetch(true)));
    assert!(preview_action(&p.git, &id, &s, &prune).watch.is_none());

    let watch = Watch {
        permit: plan.watch.as_deref(),
        contacted: AtomicBool::new(false),
    };
    let writer = p.git.writer().unwrap();
    let prepared = writer.prepare(Some(&id), &basis(&s), &r, &watch).unwrap();
    assert_eq!(prepared, Prepared::Confirm(plan.clone()));
    assert!(watch.contacted.swap(false, Ordering::Relaxed));

    assert!(
        writer
            .prepare(Some(&id), &basis(&s), &prune, &watch)
            .is_ok()
    );
    assert!(watch.contacted.swap(false, Ordering::Relaxed));
    git(
        &p.local,
        &["remote", "set-url", "origin", p.peer.to_str().unwrap()],
    );
    assert!(writer.prepare(Some(&id), &basis(&s), &r, &watch).is_err());
    assert!(
        writer
            .apply(Some(&id), &basis(&s), &r, &plan, &watch)
            .is_err()
    );
    assert!(!watch.contacted.load(Ordering::Relaxed));
}

#[test]
fn no_watch_permit_means_no_contact() {
    let p = Pair::new();
    let (id, s) = snapshot(&p.git, &p.local);
    let r = Request::Remote(Box::new(fetch(false)));
    let watch = Watch {
        permit: None,
        contacted: AtomicBool::new(false),
    };
    assert!(
        p.git
            .writer()
            .unwrap()
            .prepare(Some(&id), &basis(&s), &r, &watch)
            .is_err()
    );
    assert!(!watch.contacted.load(Ordering::Relaxed));
}

#[test]
fn chained_address_rewrites_cannot_retarget_the_advertisement() {
    let p = Pair::new();
    let alias = p.local.parent().unwrap().join("shortcut");
    let alias = alias.to_str().unwrap();
    git(&p.local, &["remote", "set-url", "origin", alias]);
    config(
        &p,
        &format!(
            "[url \"{}\"]\n insteadOf={alias}\n[url \"{}\"]\n insteadOf={}\n",
            p.remote.display(),
            p.peer.display(),
            p.remote.display()
        ),
    );
    for r in [
        fetch(false),
        pull(),
        push(),
        Remote::Add {
            name: "other".into(),
            url: alias.into(),
        },
    ] {
        rejected(&p, r);
    }
}

#[test]
fn a_single_url_rewrite_records_the_effective_address() {
    let p = Pair::new();
    let alias = p.local.parent().unwrap().join("shortcut");
    let alias = alias.to_str().unwrap();
    git(&p.local, &["remote", "set-url", "origin", alias]);
    config(
        &p,
        &format!("[url \"{}\"]\n insteadOf={alias}\n", p.remote.display()),
    );
    let (id, s) = snapshot(&p.git, &p.local);
    let plan = preview_action(&p.git, &id, &s, &Request::Remote(Box::new(fetch(false))));
    assert_eq!(plan.watch.as_deref(), p.remote.to_str());
    assert!(plan.description.contains(p.remote.to_str().unwrap()));
    p.execute(push()).unwrap();
}

#[test]
fn credential_bearing_rewrites_never_appear_in_previews_errors_or_inspection() {
    let p = Pair::new();
    config(
        &p,
        &format!(
            "[url \"https://user:credential@example.invalid/private\"]\n insteadOf={}\n",
            p.remote.display()
        ),
    );
    for r in [
        fetch(false),
        push(),
        Remote::Edit {
            name: "origin".into(),
            url: p.remote.to_str().unwrap().into(),
        },
    ] {
        assert!(!rejected(&p, r).message.contains("credential@"));
    }
    assert!(!format!("{:?}", p.inspect()).contains("credential@"));
}

#[test]
fn overlapping_peers_cannot_share_a_namespace() {
    let p = Pair::new();
    let extra = Remote::Add {
        name: "origin/nested".into(),
        url: p.peer.to_str().unwrap().into(),
    };
    rejected(&p, extra);
    // New Git versions already refuse this through "remote add". An existing
    // config or an included config can still define the overlapping peer.
    config(
        &p,
        &format!("[remote \"origin/nested\"]\nurl={}\n", p.peer.display()),
    );
    for r in [
        fetch(false),
        fetch(true),
        pull(),
        push(),
        Remote::Remove {
            name: "origin/nested".into(),
        },
    ] {
        rejected(&p, r);
    }
}

#[test]
fn a_custom_tracking_mapping_must_not_move_local_branches() {
    let p = Pair::new();
    config(
        &p,
        "[remote \"origin\"]\nfetch=+refs/heads/*:refs/heads/*\n",
    );
    for r in [
        fetch(false),
        fetch(true),
        pull(),
        push(),
        Remote::Remove {
            name: "origin".into(),
        },
    ] {
        rejected(&p, r);
    }
}

#[test]
fn symbolic_tracking_aliases_cannot_redirect_a_named_transport() {
    let p = Pair::new();
    git(
        &p.local,
        &[
            "symbolic-ref",
            "refs/remotes/origin/published",
            "refs/heads/main",
        ],
    );
    for r in [
        fetch(false),
        fetch(true),
        pull(),
        push(),
        Remote::Remove {
            name: "origin".into(),
        },
    ] {
        rejected(&p, r);
    }
}

#[test]
fn dangling_aliases_cannot_create_local_branches_on_explicit_transfer() {
    let p = Pair::new();
    for name in ["published", "main"] {
        git(
            &p.local,
            &[
                "symbolic-ref",
                &format!("refs/remotes/origin/{name}"),
                "refs/heads/nonexistent",
            ],
        );
    }
    rejected(&p, push());
    rejected(&p, pull());
    assert!(git(&p.local, &["branch", "--list", "nonexistent"]).is_empty());
}

#[test]
fn only_a_normal_same_peer_symbolic_default_branch_is_accepted() {
    let p = Pair::new();
    let head = "refs/remotes/origin/HEAD";
    git(
        &p.local,
        &["symbolic-ref", head, "refs/remotes/origin/main"],
    );
    for r in [fetch(false), fetch(true), pull(), push()] {
        p.execute(r).unwrap();
    }
    assert_eq!(
        git(&p.local, &["symbolic-ref", head]),
        "refs/remotes/origin/main"
    );
    git(&p.local, &["symbolic-ref", head, "refs/heads/main"]);
    rejected(&p, fetch(true));
}

#[test]
fn a_hidden_peer_can_still_overlap_the_tracking_namespace() {
    let p = Pair::new();
    config(
        &p,
        &format!(
            "[remote \"origin/hidden\u{202e}\"]\nurl={}\n",
            p.peer.display()
        ),
    );
    rejected(&p, fetch(true));
    let d = p.inspect();
    assert!(d.partial);
    assert_eq!(d.remotes.len(), 1);
}

#[test]
fn missing_upstream_keeps_inspection_of_local_remote_settings_available() {
    let p = Pair::new();
    git(&p.local, &["update-ref", "-d", "refs/remotes/origin/main"]);
    let d = p.inspect();
    assert_eq!(d.remotes.len(), 1);
}

#[test]
fn pull_preserves_ignored_files_that_conflict_with_an_incoming_file() {
    check_ignored_collision(Strategy::FastForward);
}

#[test]
fn pull_rebase_cannot_implicitly_rewrite_a_second_local_branch() {
    let p = Pair::new();
    git(&p.local, &["switch", "-c", "topic"]);
    let old = Pair::commit(&p.local, "local only");
    git(&p.local, &["branch", "reviewed"]);
    fs::write(p.peer.join("other"), "incoming\n").unwrap();
    git(&p.peer, &["add", "other"]);
    git(&p.peer, &["commit", "-m", "other path"]);
    git(&p.peer, &["push", "origin", "main"]);
    config(
        &p,
        "[user]\nname=Writer\nemail=test@example.invalid\n[rebase]\nupdateRefs=true\n",
    );
    p.execute(Remote::Pull {
        name: "origin".into(),
        branch: "main".into(),
        strategy: Strategy::Rebase,
    })
    .unwrap();
    assert_eq!(git(&p.local, &["rev-parse", "reviewed"]), old);
    assert_ne!(git(&p.local, &["rev-parse", "topic"]), old);
}

#[test]
fn divergent_pull_protects_ignored_paths_for_both_integration_strategies() {
    check_ignored_collision(Strategy::Merge);
    check_ignored_collision(Strategy::Rebase);
}

fn check_ignored_collision(strategy: Strategy) {
    let p = Pair::new();
    git(&p.local, &["switch", "-c", "topic"]);
    let old = if strategy == Strategy::FastForward {
        git(&p.local, &["rev-parse", "HEAD"])
    } else {
        Pair::commit(&p.local, "local only")
    };
    fs::write(p.local.join(".git/info/exclude"), "personal\n").unwrap();
    fs::write(p.local.join("personal"), "private\n").unwrap();
    fs::write(p.peer.join("personal"), "incoming\n").unwrap();
    git(&p.peer, &["add", "personal"]);
    git(&p.peer, &["commit", "-m", "other path"]);
    git(&p.peer, &["push", "origin", "main"]);
    assert!(
        p.execute(Remote::Pull {
            name: "origin".into(),
            branch: "main".into(),
            strategy
        })
        .is_err()
    );
    assert_eq!(git(&p.local, &["rev-parse", "HEAD"]), old);
    assert_eq!(
        fs::read_to_string(p.local.join("personal")).unwrap(),
        "private\n"
    );
}

#[test]
fn a_remote_symbolic_destination_cannot_retarget_a_push_to_a_protected_branch() {
    let p = Pair::new();
    git(
        &p.remote,
        &["symbolic-ref", "refs/heads/published", "refs/heads/main"],
    );
    let old = git(&p.remote, &["rev-parse", "refs/heads/main"]);
    git(&p.local, &["switch", "-c", "topic"]);
    Pair::commit(&p.local, "advance local");
    for mode in [Mode::Publish, Mode::Lease, Mode::Delete] {
        rejected(&p, Pair::push(mode));
    }
    assert_eq!(git(&p.remote, &["rev-parse", "refs/heads/main"]), old);
}
