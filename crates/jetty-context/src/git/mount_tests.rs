//! Which of the provider's stuck calls refuse their mount: those on the git dir, which git prints canonical; never
//! the shell's folder, which may go through a symlink.

use std::time::Instant;

use super::*;
use crate::test_support::given;
use jetty_platform::probe::test_support::{TIMEOUT, WAIT, guard_over};

/// A git dir on its own mount, `/jt-git`; the folder lies on `/`.
const MOUNT: &str = "/jt-git";
const GIT_DIR: &str = "/jt-git/r/.git";
const CWD: &str = "/jt-w/r";

/// A provider on `guard` whose probes give up after [`TIMEOUT`], whose `git` is missing and whose clock stands still.
fn provider_on(guard: ProbeGuard) -> GitProvider {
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
