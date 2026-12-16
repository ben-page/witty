//! Only a canonical path's stuck call takes its mount. The shell reports its folder logically (symlinks kept), so a
//! stuck call on it, when its canonical path is not known, or on the `git` program, refuses only its path; a watched
//! file, which a provider names canonical, refuses its whole mount.

use std::sync::Arc;

use jetty_core::ContextProvider;

use super::guard_tests::{MISSING_GIT, Quiet, WAIT, host_config, stuck_provider};
use super::{Host, probe_modified};
use crate::test_support::given;
use jetty_platform::probe::ProbeError;
use jetty_platform::probe::test_support::guard_over;

/// A temp dir's canonical path.
fn canonical(dir: &tempfile::TempDir) -> String {
    std::fs::canonicalize(dir.path())
        .unwrap()
        .into_os_string()
        .into_string()
        .unwrap()
}

/// A host with no provider, refusing through `guard`.
fn bare_host(guard: jetty_platform::probe::ProbeGuard) -> Host {
    Host::with_guard(Vec::new(), Arc::new(Quiet), host_config(), guard)
}

#[test]
fn a_stuck_folder_reached_through_a_symlink_leaves_the_other_mounts_alone() {
    let dir = tempfile::tempdir().unwrap();
    let root = canonical(&dir);
    let (target, link) = (format!("{root}/target"), format!("{root}/link"));
    std::fs::create_dir_all(format!("{target}/proj")).unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();
    // As the shell reports it: through the link, which by its string lies on `/`, though the call hangs in
    // `target`'s mount.
    let cwd = format!("{link}/proj");
    let guard = guard_over(&["/", &target]);
    let mut provider = stuck_provider(guard.clone());
    let gate = provider.stall_probes_under(&link);
    assert!(
        provider.resolve(&given(&cwd)).is_err(),
        "the stuck folder is unknown"
    );
    assert_eq!(provider.stuck_probes(), 1);
    let mut host = bare_host(guard);

    let elsewhere = format!("{root}/elsewhere/.git/HEAD");
    let r = probe_modified(&mut host.prober, &elsewhere);
    assert!(matches!(r, Ok(None)), "a path on `/` answers: {r:?}");
    let r = probe_modified(&mut host.prober, &format!("{cwd}/.git/HEAD"));
    assert!(
        matches!(&r, Err(ProbeError::Blocked(p)) if *p == cwd),
        "the stuck folder itself is still refused: {r:?}"
    );

    drop(gate);
    assert!(host.prober.settle(WAIT), "the stuck call ended");
}

#[test]
fn a_stalled_spawn_of_an_absolute_program_takes_no_mount() {
    let dir = tempfile::tempdir().unwrap();
    let d = canonical(&dir);
    let guard = guard_over(&["/"]);
    let mut provider = stuck_provider(guard.clone());
    let gate = provider.stall_probes_under(MISSING_GIT);
    assert!(
        provider.resolve(&given(&d)).is_err(),
        "a stalled spawn is unknown"
    );
    assert_eq!(provider.stuck_probes(), 1, "the spawn is stuck");
    let mut host = bare_host(guard);

    let r = probe_modified(&mut host.prober, &format!("{d}/.git/HEAD"));
    assert!(matches!(r, Ok(None)), "a path on `/` answers: {r:?}");

    drop(gate);
    assert!(host.prober.settle(WAIT), "the stuck spawn ended");
}

#[test]
fn a_stuck_watched_file_refuses_its_mount() {
    let mut host = bare_host(guard_over(&["/", "/m"]));
    let gate = host.prober.stall_under("/m/r/.git/HEAD");
    let r = probe_modified(&mut host.prober, "/m/r/.git/HEAD");
    assert!(matches!(r, Err(ProbeError::TimedOut(_))), "{r:?}");

    let r = probe_modified(&mut host.prober, "/m/s/.git/HEAD");
    assert!(
        matches!(&r, Err(ProbeError::MountBlocked(p)) if p == "/m"),
        "another file on the mount is refused: {r:?}"
    );
    let r = probe_modified(&mut host.prober, "/n/.git/HEAD");
    assert!(matches!(r, Ok(None)), "a file on `/` answers: {r:?}");

    drop(gate);
    assert!(host.prober.settle(WAIT), "the stuck call ended");
}
