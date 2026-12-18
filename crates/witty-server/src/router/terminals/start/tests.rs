//! Drive the pending start directly. The worker never answers, so progress
//! depends on servicing messages and enforcing the limits.

use super::*;
use crate::router::test_support::{RouterHarness, config};
use witty_protocol::AttachTo;

fn pending() -> (RouterHarness, TerminalId) {
    let mut h = RouterHarness::new(config());
    h.attach(1, AttachTo::Default);
    h.attach(2, AttachTo::Default);
    let id = h.specs()[0].0;
    h.r.starts.begin(h.r.intervals.start_wait);
    (h, id)
}

fn held(h: &mut RouterHarness, id: TerminalId, messages: Vec<RouterMsg>) -> String {
    let (send, rx) = bounded(messages.len());
    h.r.rx = rx;
    for msg in messages {
        send.send(msg).unwrap();
    }
    match h.r.wait_for_start(id, &never()) {
        Ok(_) => panic!("a held start cannot succeed"),
        Err(e) => e.to_string(),
    }
}

fn command(w: u64, msg: ClientMsg) -> RouterMsg {
    RouterMsg::FromClient(WindowId::from(w), msg)
}

#[test]
fn only_a_window_can_cancel_a_start() {
    let (mut h, id) = pending();
    h.attach(3, AttachTo::Tray { launch_token: None });
    let mut messages = Vec::new();
    for w in [3, 4] {
        messages.push(command(w, ClientMsg::QuitAll));
        messages.push(command(w, ClientMsg::CloseTerminal { term: id.into() }));
    }
    messages.push(command(1, ClientMsg::Detach));
    assert!(held(&mut h, id, messages).contains("cancelled"));
    assert_eq!(h.r.starts.deferred.len(), 5);
}

#[test]
fn sync_cannot_overtake_its_windows_deferred_command() {
    let (mut h, id) = pending();
    let messages = vec![
        command(2, ClientMsg::NewTab { cwd_from: None }),
        command(2, ClientMsg::Sync { id: 42 }),
        command(1, ClientMsg::QuitAll),
    ];
    assert!(held(&mut h, id, messages).contains("cancelled"));
    assert!(matches!(
        h.r.starts.deferred.get(1),
        Some(RouterMsg::FromClient(_, ClientMsg::Sync { id: 42 }))
    ));
}

#[test]
fn a_flood_releases_the_router_without_taking_an_unbounded_queue() {
    let (mut h, id) = pending();
    let messages = (0..=MAX_DEFERRED)
        .map(|_| command(1, ClientMsg::Sync { id: 42 }))
        .collect();
    assert!(held(&mut h, id, messages).contains("too many waiting"));
    assert_eq!(h.r.starts.deferred.len(), MAX_DEFERRED);
    assert_eq!(h.r.rx.len(), 1);
}

#[test]
fn shutdown_abandons_a_start_and_reaches_the_normal_stop_path() {
    let (mut h, id) = pending();
    let (tx, rx) = bounded(1);
    h.r.shutdown = rx;
    tx.send(()).unwrap();
    assert!(held(&mut h, id, vec![]).contains("server is stopping"));
    assert!(matches!(
        h.r.next(h.r.now.at),
        crate::router::Wake::Shutdown
    ));
}

#[test]
fn abandoned_workers_count_against_the_bound_until_they_return() {
    let (mut h, id) = pending();
    let (running, ended) = bounded(0);
    h.r.starts.workers = vec![ended; MAX_WORKERS];
    let before = h.specs().len();
    let err = h.r.start_attempt(id, SpawnSpec::default()).err().unwrap();
    assert!(err.to_string().contains("too many blocked"));
    assert_eq!(h.specs().len(), before);
    h.r.starts.begin_restore(Duration::from_secs(1));
    assert!(h.r.starts.hold_restore());
    drop(running);
    assert!(h.r.starts.available());
}
