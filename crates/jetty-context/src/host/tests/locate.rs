use super::support::{
    ChannelSink, PROBE_DEADLINE, QUIET, Setup, WAIT, ctx, fast_poll, temp_file, term, touch,
};
use crate::host::{HostConfig, HostSpawner};
use crossbeam_channel::{RecvTimeoutError, unbounded};
use jetty_core::{ContextKey, ContextSpawner, TerminalContext};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

#[test]
fn host_config_defaults_to_the_plan_values() {
    let cfg = HostConfig::default();
    assert_eq!(cfg.watch_poll, Duration::from_secs(2));
    assert_eq!(cfg.refresh_min, Duration::from_secs(1));
    assert_eq!(cfg.probe_timeout, Duration::from_secs(1));
}

#[test]
fn locate_reports_the_providers_fact() {
    let rig = Setup {
        folders: vec!["a"],
        ..Setup::default()
    }
    .start();
    rig.host
        .locate(ContextKey::Terminal(term(1)), "/f/a".to_owned());
    assert_eq!(rig.call(), "/f/a");
    assert_eq!(rig.answer(), (ContextKey::Terminal(term(1)), ctx("a")));
}

#[test]
fn locate_for_a_probe_is_answered_once_and_not_tracked() {
    let dir = tempfile::tempdir().unwrap();
    let probe_file = temp_file(&dir, "probe-head");
    let term_file = temp_file(&dir, "term-head");
    let rig = Setup {
        folders: vec!["p", "t"],
        watches: vec![("p", probe_file.clone()), ("t", term_file.clone())],
        cfg: Some(fast_poll()),
        ..Setup::default()
    }
    .start();
    rig.host.locate(ContextKey::Probe(7), "/f/p".to_owned());
    assert_eq!(rig.call(), "/f/p");
    assert_eq!(rig.answer(), (ContextKey::Probe(7), ctx("p")));
    // A tracked terminal elsewhere keeps the poll running.
    rig.host
        .locate(ContextKey::Terminal(term(1)), "/f/t".to_owned());
    assert_eq!(rig.call(), "/f/t");
    assert_eq!(rig.answer(), (ContextKey::Terminal(term(1)), ctx("t")));

    touch(&probe_file, 1_000_000);
    rig.no_call();

    // The poll is running: the terminal's file is seen.
    touch(&term_file, 1_000_000);
    assert_eq!(rig.call(), "/f/t");
}

#[test]
fn same_folder_burst_resolves_once() {
    let mut rig = Setup {
        folders: vec!["w"],
        gated: true,
        ..Setup::default()
    }
    .start();
    rig.host
        .locate(ContextKey::Terminal(term(0)), "/f/w".to_owned());
    assert_eq!(rig.call(), "/f/w"); // held at the gate
    for n in 1..=30 {
        rig.host
            .locate(ContextKey::Terminal(term(n)), "/f/w".to_owned());
    }
    drop(rig.gate.take()); // release every resolve
    let mut answered = Vec::new();
    for _ in 0..31 {
        let (key, got) = rig.answer();
        assert_eq!(got, ctx("w"));
        answered.push(key);
    }
    answered.sort_by_key(|k| match k {
        ContextKey::Terminal(t) => t.get(),
        ContextKey::Probe(_) => u64::MAX,
    });
    let want: Vec<_> = (0..=30).map(|n| ContextKey::Terminal(term(n))).collect();
    assert_eq!(answered, want);
    assert_eq!(rig.call(), "/f/w"); // the second and last resolve
    rig.no_call();
}

#[test]
fn resolves_never_overlap() {
    let names = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"];
    let mut rig = Setup {
        folders: names.to_vec(),
        gated: true,
        ..Setup::default()
    }
    .start();
    for (n, name) in (1..).zip(names) {
        rig.host
            .locate(ContextKey::Terminal(term(n)), format!("/f/{name}"));
    }
    rig.call(); // the first resolve, held at the gate
    rig.no_call(); // no second one starts meanwhile
    drop(rig.gate.take());
    for _ in 0..names.len() {
        rig.answer();
    }
    assert_eq!(rig.most_in_flight.load(Ordering::SeqCst), 1);
}

#[test]
fn a_stuck_folder_does_not_stop_other_terminals() {
    let dir = tempfile::tempdir().unwrap();
    let d1 = dir.path().join("d1");
    std::fs::create_dir(&d1).unwrap();
    let d1 = d1.to_str().unwrap().to_owned();
    let missing = dir.path().join("missing").to_str().unwrap().to_owned();
    let mut cfg = crate::GitConfig::from_env();
    cfg.probe_timeout = PROBE_DEADLINE;
    cfg.program = dir.path().join("no-git");
    let mut git = crate::GitProvider::with_config(cfg);
    let gate = git.stall_probes_under(&d1);
    let (tx, rx) = unbounded();
    let host = Box::new(HostSpawner::new(vec![Box::new(git)], HostConfig::default()))
        .start(Arc::new(ChannelSink(tx)));
    host.locate(ContextKey::Terminal(term(1)), d1);
    host.locate(ContextKey::Terminal(term(2)), missing);
    let (key, got) = rx.recv_timeout(WAIT).expect("the second terminal's answer");
    assert_eq!(key, ContextKey::Terminal(term(2)));
    assert_eq!(got, TerminalContext::default());
    assert!(
        matches!(rx.recv_timeout(QUIET), Err(RecvTimeoutError::Timeout)),
        "the stuck folder gets no answer"
    );
    drop(gate);
}
