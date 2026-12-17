//! One [`ProbeGuard`] shared by the host's poll prober and the git provider's prober: a folder stuck in one is
//! refused by the other.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use witty_core::{ContextAnswer, ContextProvider, ContextSink};
use witty_platform::NoMountTable;

use super::{Host, HostConfig, HostSpawner, probe_modified};
use crate::git::{GitConfig, GitProvider};
use crate::test_support::given;
use witty_platform::probe::test_support::test_clock;
use witty_platform::probe::{ProbeError, ProbeGuard};

/// The probe deadline: a gated stall times out at any deadline, and a loaded machine must not make the mount table
/// read on a fresh worker miss this one.
pub(super) const DEADLINE: Duration = Duration::from_millis(250);
/// Long enough that a stuck worker that does not end is a bug, not a slow machine.
pub(super) const WAIT: Duration = Duration::from_secs(5);

/// Drops every answer.
pub(super) struct Quiet;

impl ContextSink for Quiet {
    fn context(&self, _: ContextAnswer) {}
}

/// A guard over no mounts, on a clock the test sets.
fn shared_guard() -> ProbeGuard {
    ProbeGuard::with_clock(Arc::new(NoMountTable), test_clock().0)
}

/// The missing `git` of [`stuck_provider`]: an absolute path, so a stalled spawn shows whether the program takes a
/// mount.
pub(super) const MISSING_GIT: &str = "/nonexistent/witty-test/git";

/// A git provider on `guard` whose probes give up after [`DEADLINE`], whose `git` is missing (a spawn would back off
/// for `recheck`, 60 s) and whose clock stands still.
pub(super) fn stuck_provider(guard: ProbeGuard) -> GitProvider {
    let mut cfg = GitConfig::from_env();
    cfg.probe_timeout = DEADLINE;
    cfg.program = PathBuf::from(MISSING_GIT);
    let now = Instant::now();
    cfg.now = Arc::new(move || now);
    GitProvider::with_config(cfg.with_probe_guard(guard))
}

pub(super) fn host_config() -> HostConfig {
    HostConfig::new(Duration::from_millis(5), Duration::from_millis(1)).with_probe_timeout(DEADLINE)
}

/// Stalls `provider` in `d` and resolves it: the guard then holds one stuck call, on `d`.
fn stall_in_provider(provider: &mut GitProvider, d: &str) -> crossbeam_channel::Sender<()> {
    let gate = provider.stall_probes_under(d);
    assert!(
        provider.resolve(&given(d)).is_err(),
        "a stuck folder is unknown"
    );
    assert_eq!(provider.stuck_probes(), 1);
    gate
}

/// The host's poll of `<d>/.git/HEAD` is refused for `d`, without a stuck call of its own.
fn assert_poll_refused(host: &mut Host, d: &str) {
    let head = format!("{d}/.git/HEAD");
    let r = probe_modified(&mut host.prober, &head);
    assert!(
        matches!(&r, Err(ProbeError::Blocked(p)) if p == d),
        "the poll is refused for the folder stuck in the provider: {r:?}"
    );
    assert_eq!(host.prober.stuck(), 1, "the refusal made no stuck call");
}

#[test]
fn a_folder_stuck_in_the_git_provider_is_refused_by_the_poll() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path().to_str().unwrap().to_owned();
    let guard = shared_guard();
    let mut provider = stuck_provider(guard.clone());
    let gate = stall_in_provider(&mut provider, &d);
    let providers: Vec<Box<dyn ContextProvider>> = vec![Box::new(provider)];
    let mut host = Host::with_guard(providers, Arc::new(Quiet), host_config(), guard);

    assert_poll_refused(&mut host, &d);

    drop(gate);
    assert!(host.prober.settle(WAIT), "the stuck call ended");
}

#[test]
fn the_hosts_probe_thread_is_named_for_the_context_host() {
    let mut host = HostSpawner::new(Vec::new(), host_config()).into_host(Arc::new(Quiet));
    let name = host
        .prober
        .run("/a", || std::thread::current().name().map(str::to_owned));
    assert_eq!(
        name.expect("name probe").as_deref(),
        Some("witty-ctx-probe")
    );
}

#[test]
fn the_spawner_gives_its_guard_to_its_host() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path().to_str().unwrap().to_owned();
    let guard = shared_guard();
    let mut provider = stuck_provider(guard.clone());
    let gate = stall_in_provider(&mut provider, &d);
    let spawner = HostSpawner::new(vec![Box::new(provider)], host_config()).with_probe_guard(guard);
    let mut host = spawner.into_host(Arc::new(Quiet));

    assert_poll_refused(&mut host, &d);

    drop(gate);
    assert!(host.prober.settle(WAIT), "the stuck call ended");
}
