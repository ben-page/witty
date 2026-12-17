use super::support::{
    Setup, fact, fast_poll, host_with_located_terminal, provider, quiet_sink, temp_file, term,
    touch,
};
use crate::host::{Host, HostConfig, Job, MAX_INTERVAL, MIN_REFRESH, Msg};
use crate::test_support::given;
use std::time::{Duration, Instant};
use witty_core::ContextKey;

#[test]
fn refreshes_are_coalesced_to_one_per_interval() {
    let rig = Setup {
        folders: vec!["a"],
        cfg: Some(fast_poll()),
        ..Setup::default()
    }
    .start();
    rig.host
        .locate(ContextKey::Terminal(term(1)), given("/f/a"));
    assert_eq!(rig.call(), "/f/a");
    rig.answer();
    rig.no_call(); // longer than refresh_min: the next refresh may run at once

    for _ in 0..5 {
        rig.host.refresh(term(1));
    }
    let start = std::time::Instant::now();
    assert_eq!(rig.call(), "/f/a"); // at once
    assert_eq!(rig.call(), "/f/a"); // trailing, at the end of the interval
    assert!(start.elapsed() < Duration::from_secs(1));
    assert!(start.elapsed() >= Duration::from_millis(150));
    rig.no_call();
}

#[test]
fn a_zero_refresh_interval_is_floored() {
    let cfg = HostConfig::new(Duration::ZERO, Duration::ZERO);
    let host = Host::new(Vec::new(), quiet_sink(), cfg);
    assert_eq!(host.cfg.refresh_min, MIN_REFRESH);
    assert_eq!(host.cfg.watch_poll, MIN_REFRESH);
}

#[test]
fn a_trailing_refresh_waits_refresh_min_after_its_resolve() {
    let now = Instant::now().checked_sub(Duration::from_secs(10)).unwrap();
    let host = host_with_located_terminal(fast_poll(), now);
    let tracked = &host.terminals[&term(1)];
    let last = tracked.last_resolve.unwrap();
    assert!(tracked.due.unwrap() >= last + host.cfg.refresh_min);
}

#[test]
fn a_locate_and_refresh_in_one_drain_resolve_once_then_trail() {
    let now = Instant::now();
    let mut host = Host::new(
        vec![provider(Ok(Some(fact("a"))))],
        quiet_sink(),
        fast_poll(),
    );
    let mut jobs = Vec::new();
    let locate = Msg::Locate(ContextKey::Terminal(term(1)), given("/f/a"));
    host.apply(locate, now, &mut jobs);
    host.apply(Msg::Refresh(term(1)), now, &mut jobs);
    assert!(jobs == [Job::Terminal(term(1))]);
    assert_eq!(
        host.terminals[&term(1)].due,
        Some(now + host.cfg.refresh_min)
    );
    host.resolve_all(jobs);
    let due = host.terminals[&term(1)].due.unwrap();
    let mut owed = Vec::new();
    host.take_due(due, &mut owed);
    assert!(owed == [Job::Terminal(term(1))]);
    let mut again = Vec::new();
    host.take_due(due, &mut again);
    assert!(again.is_empty());
}

#[test]
fn a_trailing_refresh_survives_a_poll_resolve() {
    let dir = tempfile::tempdir().unwrap();
    let file = temp_file(&dir, "w");
    let now = Instant::now();
    let mut host = host_with_located_terminal(fast_poll(), now);
    host.terminals.get_mut(&term(1)).unwrap().watch = vec![file.clone()];
    host.mtimes
        .insert(file.clone(), crate::host::modified(&file));
    host.next_poll = Some(now);
    touch(&file, 7);
    let mut jobs = Vec::new();
    host.poll(now, &mut jobs);
    assert!(jobs == [Job::Terminal(term(1))]);
    host.resolve_all(jobs);
    let tracked = &host.terminals[&term(1)];
    let last = tracked.last_resolve.unwrap();
    assert!(tracked.due.unwrap() >= last + host.cfg.refresh_min);
}

#[test]
fn a_huge_interval_is_capped() {
    let dir = tempfile::tempdir().unwrap();
    let file = temp_file(&dir, "w");
    let cfg = HostConfig::new(Duration::MAX, Duration::MAX);
    let now = Instant::now();
    let mut host = host_with_located_terminal(cfg, now);
    assert_eq!(host.cfg.watch_poll, MAX_INTERVAL);
    assert_eq!(host.cfg.refresh_min, MAX_INTERVAL);
    let mut jobs = Vec::new();
    host.apply(Msg::Refresh(term(1)), now, &mut jobs);
    host.terminals.get_mut(&term(1)).unwrap().watch = vec![file.clone()];
    host.mtimes
        .insert(file.clone(), crate::host::modified(&file));
    host.next_poll = Some(now);
    touch(&file, 7);
    host.poll(now, &mut jobs);
    host.resolve_all(jobs);
}
