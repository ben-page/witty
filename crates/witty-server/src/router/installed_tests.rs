//! Drive the router while a scan is held on the worker.

use std::time::Instant;

use crossbeam_channel::{Receiver, Sender, bounded};
use witty_platform::{Found, FoundShell, ProgramFinder};
use witty_protocol::{AttachTo, ClientMsg, ServerMsg};

use super::test_support::{LIVENESS, RouterHarness, config};
use crate::Discovery;

struct Held(Receiver<&'static str>);

impl ProgramFinder for Held {
    fn find(&self, _: &[String], _: Instant) -> Found {
        let path = self.0.recv_timeout(LIVENESS).expect("release scan");
        Found {
            commands: vec![],
            shells: vec![FoundShell {
                name: "zsh",
                display: "Zsh",
                path: path.into(),
            }],
        }
    }
}

fn start() -> (RouterHarness, Sender<&'static str>) {
    let (release, wait) = bounded(0);
    let mut cfg = config();
    cfg.discovery = Some(Discovery::new(Box::new(Held(wait)), &[]));
    (RouterHarness::new(cfg), release)
}

fn finish(h: &mut RouterHarness, release: &Sender<&'static str>, path: &'static str) {
    release.send_timeout(path, LIVENESS).expect("scan underway");
    let result = h.r.rx.recv_timeout(LIVENESS).expect("scan result");
    h.msg(result, RouterHarness::at(0));
}

fn paths(h: &mut RouterHarness, w: u64) -> Vec<String> {
    h.sent(w)
        .into_iter()
        .filter_map(|msg| match msg {
            ServerMsg::Installed { shells, .. } => Some(shells[0].path.as_str().to_owned()),
            _ => None,
        })
        .collect()
}

#[test]
fn rescan_requests_merge_while_scanning() {
    let (mut h, release) = start();
    h.attach(1, AttachTo::Default);
    h.attach(2, AttachTo::Overview);
    finish(&mut h, &release, "/bin/zsh");
    for w in [1, 2] {
        assert_eq!(paths(&mut h, w), ["/bin/zsh"]);
        h.from(w, ClientMsg::RescanInstalled, RouterHarness::at(0));
    }
    finish(&mut h, &release, "/usr/bin/zsh");
    for w in [1, 2] {
        assert_eq!(paths(&mut h, w), ["/usr/bin/zsh"]);
    }
}

#[test]
fn a_client_attaching_gets_the_cached_result() {
    let (mut h, release) = start();
    finish(&mut h, &release, "/bin/zsh");
    h.attach(1, AttachTo::Overview);
    assert_eq!(paths(&mut h, 1), ["/bin/zsh"]);
    h.from(1, ClientMsg::RescanInstalled, RouterHarness::at(0));
    h.attach(2, AttachTo::Default);
    assert_eq!(paths(&mut h, 2), ["/bin/zsh"]);
    finish(&mut h, &release, "/usr/bin/zsh");
    h.attach(3, AttachTo::Default);
    assert_eq!(paths(&mut h, 3), ["/usr/bin/zsh"]);
}

#[test]
fn profiles_only_waits_for_the_scan_then_closes_without_a_window() {
    let (mut h, release) = start();
    h.attach(1, AttachTo::Profiles);
    assert_eq!(h.sent(1), []);
    finish(&mut h, &release, "/bin/zsh");
    assert!(matches!(
        h.sent(1).as_slice(),
        [ServerMsg::Installed { .. }]
    ));
    h.attach(2, AttachTo::Profiles);
    assert!(matches!(
        h.sent(2).as_slice(),
        [ServerMsg::Installed { .. }]
    ));
    assert!(!h.r.connections.had_client());
    assert_eq!(h.r.keeping_alive(), 0);
    assert!(h.specs().is_empty());
}

#[test]
fn profile_lookups_are_bounded_and_disconnected_clients_release_their_slots() {
    let (mut h, release) = start();
    for w in 1..=32 {
        h.attach(w, AttachTo::Profiles);
        assert_eq!(h.sent(w), []);
    }
    h.attach(33, AttachTo::Profiles);
    assert!(
        matches!(h.sent(33).as_slice(), [ServerMsg::Installed { shells, .. }] if shells.is_empty())
    );
    h.msg(
        super::RouterMsg::ClientGone(witty_core::WindowId::from(1)),
        RouterHarness::at(0),
    );
    h.from(2, ClientMsg::Detach, RouterHarness::at(0));
    h.attach(34, AttachTo::Profiles);
    h.attach(35, AttachTo::Profiles);
    finish(&mut h, &release, "/bin/zsh");
    for w in [1, 2, 33] {
        assert_eq!(h.sent(w), []);
    }
    for w in [3, 34, 35] {
        assert_eq!(paths(&mut h, w), ["/bin/zsh"]);
    }
    assert!(!h.r.connections.had_client());
}

#[test]
fn a_shell_change_invalidates_cached_and_in_flight_results() {
    let (mut h, release) = start();
    h.attach(1, AttachTo::Overview);
    finish(&mut h, &release, "/bin/zsh");
    assert_eq!(paths(&mut h, 1), ["/bin/zsh"]);
    h.from(1, ClientMsg::RescanInstalled, RouterHarness::at(0));
    h.reload(
        crate::LiveSettings::new(vec!["zsh".into()]),
        RouterHarness::at(0),
    );
    h.attach(2, AttachTo::Profiles);
    h.attach(3, AttachTo::Default);
    assert_eq!(h.sent(2), []);
    assert_eq!(paths(&mut h, 3), Vec::<String>::new());
    finish(&mut h, &release, "/stale/zsh");
    assert_eq!(paths(&mut h, 1), Vec::<String>::new());
    assert_eq!(h.sent(2), []);
    finish(&mut h, &release, "/bin/bash");
    for w in [1, 2, 3] {
        assert_eq!(paths(&mut h, w), ["/bin/bash"]);
    }
}

#[test]
fn a_fallback_shell_replaces_the_completed_scan() {
    let (release, wait) = bounded(0);
    let mut cfg = config();
    cfg.settings.shell.clear();
    cfg.settings.fallback_shells = vec![vec!["zsh".to_owned()]];
    cfg.discovery = Some(Discovery::new(Box::new(Held(wait)), &[]));
    let mut h = RouterHarness::new(cfg);
    finish(&mut h, &release, "/bin/zsh");
    h.attach(1, AttachTo::Default);
    assert_eq!(paths(&mut h, 1), [] as [String; 0]);
    assert_eq!(h.r.terminals.shell_program(), Some("zsh"));
    h.attach(2, AttachTo::Profiles);
    assert_eq!(h.sent(2), []);
    finish(&mut h, &release, "/bin/bash");
    assert_eq!(paths(&mut h, 1), ["/bin/bash"]);
    assert_eq!(paths(&mut h, 2), ["/bin/bash"]);
}
