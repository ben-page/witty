use super::support::{
    PROBE_DEADLINE, Setup, WAIT, ctx, fact, fast_poll, provider, quiet_sink, temp_file, term, touch,
};
use crate::host::{Host, Job, Msg};
use crate::test_support::given;
use crossbeam_channel::TryRecvError;
use std::fs::File;
use std::time::Instant;
use witty_core::ContextKey;
use witty_platform::probe::COOL_DOWN_START;

#[test]
fn changed_watch_file_triggers_a_resolve() {
    let dir = tempfile::tempdir().unwrap();
    let head = temp_file(&dir, "HEAD");
    let rig = Setup {
        folders: vec!["a"],
        watches: vec![("a", head.clone())],
        cfg: Some(fast_poll()),
        ..Setup::default()
    }
    .start();
    rig.host
        .locate(ContextKey::Terminal(term(1)), given("/f/a"));
    assert_eq!(rig.call(), "/f/a");
    assert_eq!(rig.answer(), (ContextKey::Terminal(term(1)), ctx("a")));

    rig.answers
        .lock()
        .unwrap()
        .insert("/f/a".to_owned(), fact("a2"));
    touch(&head, 1_000_000);
    assert_eq!(rig.call(), "/f/a");
    assert_eq!(rig.answer(), (ContextKey::Terminal(term(1)), ctx("a2")));
    rig.no_call();
    assert_eq!(rig.sent.try_recv(), Err(TryRecvError::Empty));
}

#[test]
fn a_vanishing_watch_file_triggers_a_resolve() {
    let dir = tempfile::tempdir().unwrap();
    let head = temp_file(&dir, "HEAD");
    let rig = Setup {
        folders: vec!["a"],
        watches: vec![("a", head.clone())],
        cfg: Some(fast_poll()),
        ..Setup::default()
    }
    .start();
    rig.host
        .locate(ContextKey::Terminal(term(1)), given("/f/a"));
    assert_eq!(rig.call(), "/f/a");
    rig.answer();
    std::fs::remove_file(&head).unwrap();
    assert_eq!(rig.call(), "/f/a");
    File::create(&head).unwrap();
    assert_eq!(rig.call(), "/f/a");
}

#[test]
fn unchanged_results_are_not_resent() {
    let rig = Setup {
        folders: vec!["a", "b"],
        ..Setup::default()
    }
    .start();
    let t = ContextKey::Terminal(term(1));
    rig.host.locate(t, given("/f/a"));
    assert_eq!(rig.call(), "/f/a");
    assert_eq!(rig.answer(), (t, ctx("a")));

    rig.host.locate(t, given("/f/a"));
    assert_eq!(rig.call(), "/f/a");
    rig.barrier(1); // its answer is the next one: nothing was resent

    rig.host.locate(t, given("/f/b"));
    assert_eq!(rig.call(), "/f/b");
    assert_eq!(rig.answer(), (t, ctx("b")));
}

#[test]
fn forget_stops_polling() {
    let dir = tempfile::tempdir().unwrap();
    let head = temp_file(&dir, "HEAD");
    let rig = Setup {
        folders: vec!["a"],
        watches: vec![("a", head.clone())],
        cfg: Some(fast_poll()),
        ..Setup::default()
    }
    .start();
    rig.host
        .locate(ContextKey::Terminal(term(1)), given("/f/a"));
    assert_eq!(rig.call(), "/f/a");
    rig.answer();

    rig.host.forget(term(1));
    rig.barrier(1);
    touch(&head, 1_000_000);
    rig.no_call();

    rig.host.refresh(term(1)); // forgotten: nothing to refresh
    rig.no_call();
}

#[test]
fn a_stuck_watch_file_is_skipped_and_others_still_change() {
    let dir = tempfile::tempdir().unwrap();
    let a = temp_file(&dir, "a");
    let b = temp_file(&dir, "b");
    let now = Instant::now();
    let cfg = fast_poll().with_probe_timeout(PROBE_DEADLINE);
    let mut host = Host::new(vec![provider(Ok(Some(fact("a"))))], quiet_sink(), cfg);
    let mut jobs = Vec::new();
    for n in [1, 2] {
        let locate = Msg::Locate(ContextKey::Terminal(term(n)), given(&format!("/f/{n}")));
        host.apply(locate, now, &mut jobs);
    }
    host.resolve_all(std::mem::take(&mut jobs));
    host.terminals.get_mut(&term(1)).unwrap().watch = vec![a.clone()];
    host.terminals.get_mut(&term(2)).unwrap().watch = vec![b.clone()];
    host.mtimes.insert(a.clone(), crate::host::modified(&a));
    host.mtimes.insert(b.clone(), crate::host::modified(&b));
    let a_before = host.mtimes[&a];
    let gate = host.prober.stall_under(&a);

    host.next_poll = Some(now);
    touch(&b, 7);
    host.poll(now, &mut jobs);
    assert!(
        jobs == [Job::Terminal(term(2))],
        "only the file that can be read changed"
    );
    assert_eq!(
        host.mtimes[&a], a_before,
        "the stuck file keeps its last time"
    );
    assert_eq!(host.prober.stuck(), 1);

    jobs.clear();
    host.next_poll = Some(now);
    host.poll(now, &mut jobs);
    assert!(jobs.is_empty(), "nothing changed: {}", jobs.len());
    assert_eq!(
        host.prober.stuck(),
        1,
        "the second poll was refused at once"
    );

    drop(gate);
    assert!(host.prober.settle(WAIT), "the stuck check ended");
    host.prober.advance_clock(COOL_DOWN_START);
    touch(&a, 9);
    host.next_poll = Some(now);
    host.poll(now, &mut jobs);
    assert!(
        jobs == [Job::Terminal(term(1))],
        "the file changed once it could be read"
    );
}
