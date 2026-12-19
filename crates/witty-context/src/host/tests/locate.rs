use super::support::{
    ChannelSink, PROBE_DEADLINE, QUIET, Setup, WAIT, answer_for, ctx, fact, fast_poll,
    locate_in_one_drain, scripted_host, temp_file, term, touch,
};
use crate::host::{HostConfig, HostSpawner};
use crate::test_support::{given, resolved};
use crossbeam_channel::{RecvTimeoutError, unbounded};
use std::slice;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use witty_core::{ContextFolder, ContextKey, ContextSpawner, TerminalContext};
use witty_platform::probe::Prober;
use witty_platform::probe::test_support::guard_over;

#[test]
fn host_defaults_for_polling_minimum_refresh_interval_and_probe_timeout() {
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
        .locate(ContextKey::Terminal(term(1)), given("/f/a"));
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
    rig.host.locate(ContextKey::Probe(7), given("/f/p"));
    assert_eq!(rig.call(), "/f/p");
    let probe = ContextKey::Probe(7);
    assert_eq!(rig.whole_answer(), answer_for(probe, "p", ctx("p")));
    // A tracked terminal elsewhere keeps the poll running.
    rig.host
        .locate(ContextKey::Terminal(term(1)), given("/f/t"));
    assert_eq!(rig.call(), "/f/t");
    assert_eq!(rig.answer(), (ContextKey::Terminal(term(1)), ctx("t")));

    touch(&probe_file, 1_000_000);
    rig.no_call();

    // The poll is running: the terminal's file is seen.
    touch(&term_file, 1_000_000);
    assert_eq!(rig.call(), "/f/t");
}

#[test]
fn a_cd_inside_a_repo_is_answered_though_the_context_is_equal() {
    let rig = Setup {
        folders: vec!["a"],
        ..Setup::default()
    }
    .start();
    rig.share_fact("a", "b");
    let t = ContextKey::Terminal(term(1));
    rig.host.locate(t, given("/f/a"));
    assert_eq!(rig.call(), "/f/a");
    assert_eq!(rig.whole_answer(), answer_for(t, "a", ctx("a")));
    rig.host.locate(t, given("/f/b"));
    assert_eq!(rig.call(), "/f/b");
    assert_eq!(rig.whole_answer(), answer_for(t, "b", ctx("a")));

    rig.host.locate(t, given("/f/b"));
    assert_eq!(rig.call(), "/f/b");
    rig.barrier(1); // its answer is the next one: the same folder and context are not sent again
}

#[test]
fn a_logical_folder_that_leads_elsewhere_is_answered() {
    let rig = Setup {
        folders: vec!["a"],
        ..Setup::default()
    }
    .start();
    let t = ContextKey::Terminal(term(1));
    for canonical in [None, Some("/x"), Some("/y")] {
        let folder = ContextFolder {
            canonical: canonical.map(str::to_owned),
            ..given("/f/a")
        };
        rig.host.locate(t, folder.clone());
        assert_eq!(rig.whole_answer().folder, folder);
    }
}

#[test]
fn two_moves_in_one_drain_are_answered_for_the_last() {
    let (mut host, sent) = scripted_host(Ok(Some(fact("r"))));
    locate_in_one_drain(&mut host, &[&given("/f/a"), &given("/f/b")]);
    let t = ContextKey::Terminal(term(1));
    let sent: Vec<_> = sent.try_iter().collect();
    assert_eq!(sent, [answer_for(t, "b", ctx("r"))]);
}

#[test]
fn a_return_to_a_folder_in_one_drain_is_answered_again() {
    let (mut host, sent) = scripted_host(Ok(Some(fact("r"))));
    let (a, b) = (given("/f/a"), given("/f/b"));
    let for_a = answer_for(ContextKey::Terminal(term(1)), "a", ctx("r"));
    locate_in_one_drain(&mut host, &[&a]);
    assert_eq!(sent.try_iter().collect::<Vec<_>>(), slice::from_ref(&for_a));

    locate_in_one_drain(&mut host, &[&b, &a]);
    assert_eq!(sent.try_iter().collect::<Vec<_>>(), [for_a]);

    // Nothing is owed now: the same folder asked for again gets nothing.
    locate_in_one_drain(&mut host, &[&a]);
    assert_eq!(sent.try_iter().collect::<Vec<_>>(), []);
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
        .locate(ContextKey::Terminal(term(0)), given("/f/w"));
    assert_eq!(rig.call(), "/f/w"); // held at the gate
    for n in 1..=30 {
        rig.host
            .locate(ContextKey::Terminal(term(n)), given("/f/w"));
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
            .locate(ContextKey::Terminal(term(n)), given(&format!("/f/{name}")));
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
    host.locate(ContextKey::Terminal(term(1)), given(&d1));
    host.locate(ContextKey::Terminal(term(2)), given(&missing));
    let got = rx.recv_timeout(WAIT).expect("the second terminal's answer");
    assert_eq!(got.key, ContextKey::Terminal(term(2)));
    assert_eq!(got.ctx, TerminalContext::default());
    assert!(
        matches!(rx.recv_timeout(QUIET), Err(RecvTimeoutError::Timeout)),
        "the stuck folder gets no answer"
    );
    drop(gate);
}

/// Shells that reached two folders on one dead mount through a symlink, and a third in a healthy repo: the mount is
/// waited for once, and the healthy terminal has its answer.
#[test]
fn a_dead_mount_behind_a_symlink_is_waited_for_once() {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let at = |name: &str| root.join(name).to_str().unwrap().to_owned();
    for name in ["dead/p1", "dead/p2"] {
        std::fs::create_dir_all(at(name)).unwrap();
    }
    std::os::unix::fs::symlink(at("dead"), at("link")).unwrap();
    // No `GIT_*` variable of the caller: with a hook's `GIT_DIR`, `git init` works on that repo.
    let env = std::env::vars_os().filter(|(k, _)| !k.to_string_lossy().starts_with("GIT_"));
    let init = std::process::Command::new("git")
        .env_clear()
        .envs(env)
        .args(["init", "-q", &at("repo")])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .status()
        .unwrap();
    assert!(init.success());

    let guard = guard_over(&["/", &at("dead")]);
    let cfg = crate::GitConfig::from_env().with_probe_guard(guard.clone());
    let mut git = crate::GitProvider::with_config(cfg);
    // On a dead mount a call hangs by either name.
    let gates = [at("dead"), at("link")].map(|path| git.stall_probes_under(&path));
    let (tx, rx) = unbounded();
    let spawner = HostSpawner::new(vec![Box::new(git)], HostConfig::default());
    let host = Box::new(spawner.with_probe_guard(guard.clone())).start(Arc::new(ChannelSink(tx)));
    let folders = [
        resolved(&at("link/p1"), &at("dead/p1")),
        resolved(&at("link/p2"), &at("dead/p2")),
        ContextFolder::canonical(at("repo")),
    ];
    for (n, folder) in (1..).zip(folders) {
        host.locate(ContextKey::Terminal(term(n)), folder);
    }

    // The host looks folders up in the order asked, so both dead ones are done when the third is answered.
    let got = rx
        .recv_timeout(WAIT)
        .expect("the healthy terminal's answer");
    assert_eq!(got.key, ContextKey::Terminal(term(3)));
    let repo = got.ctx.git.expect("its repo").repo;
    assert_eq!(repo.as_str(), at("repo/.git"));
    let mut prober = Prober::with_guard(PROBE_DEADLINE, guard);
    assert_eq!(prober.stuck(), 1, "one stuck call for both folders");
    assert!(rx.try_recv().is_err(), "a stuck folder gets no answer");

    drop(gates);
    assert!(prober.settle(WAIT), "the stuck call ended");
}

#[test]
fn the_host_meets_the_context_service_contract() {
    let rig = Setup {
        cfg: Some(fast_poll()),
        ..Setup::default()
    }
    .start();
    witty_core::conformance::context_service_conformance(
        &*rig.host,
        || rig.whole_answer(),
        |path| {
            rig.answers
                .lock()
                .unwrap()
                .insert(path.into(), fact("project"));
            ctx("project")
        },
    );
}
