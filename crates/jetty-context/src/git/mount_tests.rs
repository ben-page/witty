//! Which of the provider's stuck calls refuse their mount: those on the git dir, which git prints canonical, on the
//! folder's canonical path, and on a folder the `.git` walk names; never those on the reported folder, which may go
//! through a symlink.

use std::os::unix::fs::symlink;
use std::time::Instant;

use super::*;
use crate::test_support::{given, resolved};
use jetty_platform::probe::test_support::{TIMEOUT, WAIT, guard_over};

/// A git dir on its own mount, `/jt-git`; the folder lies on `/`.
const MOUNT: &str = "/jt-git";
const GIT_DIR: &str = "/jt-git/r/.git";
const CWD: &str = "/jt-w/r";

/// A provider on `guard` whose probes give up after [`TIMEOUT`], whose `git` is missing and whose clock stands still.
pub(super) fn provider_on(guard: ProbeGuard) -> GitProvider {
    let mut cfg = GitConfig::from_env();
    cfg.probe_timeout = TIMEOUT;
    cfg.program = PathBuf::from("/nonexistent/jetty-test/git");
    let now = Instant::now();
    cfg.now = Arc::new(move || now);
    GitProvider::with_config(cfg.with_probe_guard(guard))
}

/// Seeds `p`'s cache with [`CWD`] in the repo whose git dir is [`GIT_DIR`], as a discovery would, with nothing to
/// walk.
fn seed(p: &mut GitProvider) {
    p.discoveries.insert(
        CWD.to_owned(),
        Cached {
            discovery: Discovery {
                git_dir: GIT_DIR.to_owned(),
                common_dir: GIT_DIR.to_owned(),
                worktree: Some(CWD.to_owned()),
            },
            walk_from: None,
            entries: None,
        },
    );
}

#[test]
fn a_stuck_head_read_refuses_the_git_dirs_mount() {
    let guard = guard_over(&["/", MOUNT]);
    let mut p = provider_on(guard.clone());
    seed(&mut p);
    let gate = p.stall_probes_under(GIT_DIR);
    assert!(
        p.resolve(&given(CWD)).is_err(),
        "a stuck HEAD read is unknown"
    );
    assert_eq!(p.stuck_probes(), 1);

    let mut other = Prober::with_guard(TIMEOUT, guard);
    let r = other.run("/jt-git/s/.git/HEAD", || ());
    assert!(
        matches!(&r, Err(ProbeError::MountBlocked(m)) if m == MOUNT),
        "another repo on the git dir's mount is refused: {r:?}"
    );
    other.run("/jt-w/s", || ()).expect("a path on `/` answers");

    drop(gate);
    assert!(p.settle_probes(WAIT), "the stuck call ended");
}

/// Folders on two mounts, `/` and `<root>/target`: `target/p1`, `target/p2` and `here/r`, and `link`, a symlink to
/// `target`.
struct Folders {
    _tmp: tempfile::TempDir,
    root: String,
}

impl Folders {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(tmp.path()).unwrap();
        for dir in ["target/p1", "target/p2", "here/r"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        symlink(root.join("target"), root.join("link")).unwrap();
        Self {
            root: root.into_os_string().into_string().unwrap(),
            _tmp: tmp,
        }
    }

    /// The path of `name` in the root.
    fn at(&self, name: &str) -> String {
        format!("{}/{name}", self.root)
    }

    fn guard(&self) -> ProbeGuard {
        guard_over(&["/", &self.at("target")])
    }
}

#[test]
fn a_dead_mount_behind_symlinks_costs_one_deadline() {
    let dirs = Folders::new();
    let guard = dirs.guard();
    let mut p = provider_on(guard.clone());
    let gate = p.stall_probes_under(&dirs.at("target"));

    let first = resolved(&dirs.at("link/p1"), &dirs.at("target/p1"));
    assert!(p.resolve(&first).is_err(), "a stuck folder is unknown");
    assert_eq!(p.stuck_probes(), 1);
    let second = resolved(&dirs.at("link/p2"), &dirs.at("target/p2"));
    assert!(p.resolve(&second).is_err(), "its neighbour is unknown");
    assert_eq!(
        p.stuck_probes(),
        1,
        "refused, without a deadline of its own"
    );
    let mut other = Prober::with_guard(TIMEOUT, guard);
    other
        .run(&dirs.at("here/r"), || ())
        .expect("a path on `/` answers");

    drop(gate);
    assert!(p.settle_probes(WAIT), "the stuck call ended");
}

#[test]
fn a_stuck_canonical_folder_refuses_its_mount() {
    let dirs = Folders::new();
    let guard = dirs.guard();
    let mut p = provider_on(guard.clone());
    let gate = p.stall_probes_under(&dirs.at("target"));

    let folder = ContextFolder::canonical(dirs.at("target/p1"));
    assert!(p.resolve(&folder).is_err(), "a stuck folder is unknown");
    let mut other = Prober::with_guard(TIMEOUT, guard);
    let r = other.run(&dirs.at("target/p2"), || ());
    assert!(
        matches!(&r, Err(ProbeError::MountBlocked(m)) if *m == dirs.at("target")),
        "{r:?}"
    );

    drop(gate);
    assert!(p.settle_probes(WAIT), "the stuck call ended");
}

#[test]
fn a_stuck_reported_folder_takes_no_mount() {
    let dirs = Folders::new();
    let guard = dirs.guard();
    let mut p = provider_on(guard.clone());
    let gate = p.stall_probes_under(&dirs.at("link"));

    let folder = resolved(&dirs.at("link/p1"), &dirs.at("here/r"));
    assert!(p.resolve(&folder).is_err(), "a stuck folder is unknown");
    assert_eq!(p.stuck_probes(), 1);
    let mut other = Prober::with_guard(TIMEOUT, guard);
    other
        .run(&dirs.at("elsewhere"), || ())
        .expect("a path on `/` answers");

    drop(gate);
    assert!(p.settle_probes(WAIT), "the stuck call ended");
}

/// Makes the `.git` file of `dir`, old enough for the walk to trust it.
fn make_stray(dir: &str) {
    let file = std::fs::File::create(format!("{dir}/.git")).unwrap();
    let then = SystemTime::now() - Duration::from_secs(3600);
    file.set_modified(then).unwrap();
}

#[test]
fn the_walk_names_each_folder_before_it_looks() {
    let tmp = tempfile::tempdir().unwrap();
    let top = tmp.path().to_str().unwrap().to_owned();
    let [a, b, c] = ["a", "a/b", "a/b/c"].map(|d| format!("{top}/{d}"));
    std::fs::create_dir_all(&c).unwrap();

    // The middle folder gets its `.git` when it is named: the walk finds it only if it looks after that.
    let mut named = Vec::new();
    let found = git_entries_between(&c, &top, SystemTime::now(), &mut |dir| {
        if dir == b {
            make_stray(dir);
        }
        named.push(dir.to_owned());
        Ok(())
    });
    assert_eq!(named, [c.clone(), b.clone(), a]);
    let found = found.expect("no step refused").expect("a trusted walk");
    assert_eq!(found.len(), 1, "{found:?}");

    let mut named = Vec::new();
    let refused = git_entries_between(&c, &top, SystemTime::now(), &mut |dir| {
        named.push(dir.to_owned());
        if dir == b {
            return Err(ProbeError::Blocked(dir.to_owned()));
        }
        Ok(())
    });
    assert!(
        matches!(&refused, Err(ProbeError::Blocked(at)) if *at == b),
        "{refused:?}"
    );
    assert_eq!(named, [c, b], "nothing is named past the refusal");
}

#[test]
fn only_a_folder_as_given_is_resolved_before_the_walk() {
    let dirs = Folders::new();
    let top = dirs.at("target");
    let walk = |cwd: &str, kind| {
        let mut named = Vec::new();
        let mut step = |dir: &str| {
            named.push(dir.to_owned());
            Ok(())
        };
        let (from, _) =
            walk_at_discovery(cwd, kind, Some(&top), SystemTime::now(), &mut step).unwrap();
        (from, named)
    };
    let p1 = dirs.at("target/p1");
    let resolved = (Some(p1.clone()), vec![p1]);
    assert_eq!(walk(&dirs.at("link/p1"), PathKind::AsGiven), resolved);
    // Taken at its word, this one is not under the worktree, so there is nothing to walk.
    assert_eq!(
        walk(&dirs.at("link/p1"), PathKind::Canonical),
        (None, Vec::new())
    );
}
