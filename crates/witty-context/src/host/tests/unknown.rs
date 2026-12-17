use super::support::{
    ChannelSink, SOON, Setup, answer_for, ctx, fact, fast_poll, locate_in_one_drain, provider,
    quiet_sink, retry, scripted_host, temp_file, term, touch,
};
use crate::host::{Host, HostConfig, Job, Resolved};
use crate::test_support::{given, resolved};
use crossbeam_channel::{TryRecvError, unbounded};
use witty_core::{
    ContextAnswer, ContextFact, ContextFolder, ContextKey, ContextProvider, ContextRetry,
    TerminalContext,
};
use std::slice;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[test]
fn unknown_on_first_lookup_sends_nothing_then_the_fact() {
    let rig = Setup {
        folders: vec!["a"],
        cfg: Some(fast_poll()),
        ..Setup::default()
    }
    .start();
    rig.set_unknown("a", Some(SOON));
    let t = ContextKey::Terminal(term(1));
    rig.host.locate(t, given("/f/a"));
    assert_eq!(rig.call(), "/f/a");
    let start = std::time::Instant::now();
    rig.set_unknown("a", None);
    // The host asks again by itself, not sooner than refresh_min (200 ms), and nothing was sent before.
    assert_eq!(rig.call(), "/f/a");
    assert!(start.elapsed() >= Duration::from_millis(150));
    assert_eq!(rig.answer(), (t, ctx("a")));
    rig.no_call();
    assert_eq!(rig.sent.try_recv(), Err(TryRecvError::Empty));
}

#[test]
fn unknown_keeps_the_last_context_and_its_watches() {
    let dir = tempfile::tempdir().unwrap();
    let head = temp_file(&dir, "HEAD");
    let rig = Setup {
        folders: vec!["a"],
        watches: vec![("a", head.clone())],
        cfg: Some(fast_poll()),
        ..Setup::default()
    }
    .start();
    let t = ContextKey::Terminal(term(1));
    rig.host.locate(t, given("/f/a"));
    assert_eq!(rig.call(), "/f/a");
    assert_eq!(rig.answer(), (t, ctx("a")));

    // Unknown, with a retry far away: nothing is sent, so the terminal keeps context `a`.
    rig.set_unknown("a", Some(Duration::from_secs(600)));
    touch(&head, 1_000_000);
    assert_eq!(rig.call(), "/f/a");
    rig.no_call();
    assert_eq!(rig.sent.try_recv(), Err(TryRecvError::Empty));

    // The watch list stayed: a change to the file resolves again.
    rig.set_unknown("a", None);
    rig.answers
        .lock()
        .unwrap()
        .insert("/f/a".to_owned(), fact("a2"));
    touch(&head, 2_000_000);
    assert_eq!(rig.call(), "/f/a");
    assert_eq!(rig.answer(), (t, ctx("a2")));
}

#[test]
fn an_unknown_after_a_cd_clears_the_old_context() {
    let dir = tempfile::tempdir().unwrap();
    let head = temp_file(&dir, "HEAD");
    let rig = Setup {
        folders: vec!["a", "b"],
        watches: vec![("a", head.clone())],
        cfg: Some(fast_poll()),
        ..Setup::default()
    }
    .start();
    let t = ContextKey::Terminal(term(1));
    rig.host.locate(t, given("/f/a"));
    assert_eq!(rig.call(), "/f/a");
    assert_eq!(rig.answer(), (t, ctx("a")));

    // The shell moves to `b`, whose lookup is unknown: `a`'s context no longer describes the
    // terminal, so the empty context is sent once.
    rig.set_unknown("b", Some(Duration::from_millis(1500)));
    rig.host.locate(t, given("/f/b"));
    assert_eq!(rig.call(), "/f/b");
    assert_eq!(rig.answer(), (t, TerminalContext::default()));

    // `a`'s watch is gone: a change to its file resolves nothing.
    touch(&head, 1_000_000);
    rig.no_call();
    assert_eq!(rig.sent.try_recv(), Err(TryRecvError::Empty));

    // The retry stays, and brings `b`'s fact.
    rig.set_unknown("b", None);
    assert_eq!(rig.call(), "/f/b");
    assert_eq!(rig.answer(), (t, ctx("b")));
    rig.no_call();
    assert_eq!(rig.sent.try_recv(), Err(TryRecvError::Empty));
}

#[test]
fn an_unknown_folder_after_an_empty_context_is_still_answered() {
    let rig = Setup {
        cfg: Some(fast_poll()),
        ..Setup::default()
    }
    .start();
    let t = ContextKey::Terminal(term(1));
    rig.host.locate(t, given("/f/a"));
    assert_eq!(rig.call(), "/f/a");
    let empty = TerminalContext::default();
    assert_eq!(rig.whole_answer(), answer_for(t, "a", empty.clone()));

    rig.set_unknown("b", Some(SOON));
    rig.host.locate(t, given("/f/b"));
    assert_eq!(rig.call(), "/f/b");
    assert_eq!(rig.whole_answer(), answer_for(t, "b", empty));
    // A third retry starts once the first two are handled: they sent nothing more.
    for _ in 0..3 {
        assert_eq!(rig.call(), "/f/b");
    }
    assert_eq!(rig.sent.try_recv(), Err(TryRecvError::Empty));
}

#[test]
fn an_unknown_return_in_one_drain_gets_the_last_context_again() {
    let (mut host, sent) = scripted_host(Ok(Some(fact("r"))));
    let (a, b) = (given("/f/a"), given("/f/b"));
    let for_a = answer_for(ContextKey::Terminal(term(1)), "a", ctx("r"));
    locate_in_one_drain(&mut host, &[&a]);
    assert_eq!(sent.try_iter().collect::<Vec<_>>(), slice::from_ref(&for_a));

    host.providers = vec![provider(Err(retry(1)))];
    locate_in_one_drain(&mut host, &[&b, &a]);
    assert_eq!(sent.try_iter().collect::<Vec<_>>(), [for_a]);

    // The retry finds the same context: nothing more is sent.
    host.providers = vec![provider(Ok(Some(fact("r"))))];
    let at = host.terminals[&term(1)].retry_at.expect("a retry is owed");
    let mut jobs = Vec::new();
    host.take_due(at, &mut jobs);
    assert!(jobs == [Job::Terminal(term(1))]);
    host.resolve_all(jobs);
    assert_eq!(sent.try_iter().collect::<Vec<_>>(), []);
}

#[test]
fn an_unknown_folder_keeps_its_context_while_a_canonical_path_is_not_known() {
    let (mut host, sent) = scripted_host(Ok(Some(fact("r"))));
    locate_in_one_drain(&mut host, &[&given("/f/a")]);
    assert_eq!(sent.try_iter().count(), 1);
    let watch = vec!["/r/r/.git/HEAD".to_owned()];
    host.terminals
        .get_mut(&term(1))
        .unwrap()
        .watch
        .clone_from(&watch);

    // The canonical path is learnt, then not known again.
    host.providers = vec![provider(Err(retry(1)))];
    let key = ContextKey::Terminal(term(1));
    for folder in [resolved("/f/a", "/x"), given("/f/a")] {
        locate_in_one_drain(&mut host, &[&folder]);
        let ctx = ctx("r");
        assert_eq!(
            sent.try_iter().collect::<Vec<_>>(),
            [ContextAnswer { key, folder, ctx }]
        );
    }
    assert_eq!(host.terminals[&term(1)].watch, watch);
}

#[test]
fn an_unknown_folder_that_leads_elsewhere_is_cleared() {
    let (mut host, sent) = scripted_host(Ok(Some(fact("r"))));
    locate_in_one_drain(&mut host, &[&resolved("/f/a", "/x")]);
    assert_eq!(sent.try_iter().count(), 1);
    host.terminals.get_mut(&term(1)).unwrap().watch = vec!["/r/r/.git/HEAD".to_owned()];

    host.providers = vec![provider(Err(retry(1)))];
    let folder = resolved("/f/a", "/y");
    locate_in_one_drain(&mut host, &[&folder]);
    let key = ContextKey::Terminal(term(1));
    let ctx = TerminalContext::default();
    assert_eq!(
        sent.try_iter().collect::<Vec<_>>(),
        [ContextAnswer { key, folder, ctx }]
    );
    assert_eq!(host.terminals[&term(1)].watch, Vec::<String>::new());
}

#[test]
fn a_new_folder_or_forget_cancels_the_retry() {
    let rig = Setup {
        folders: vec!["a", "b"],
        cfg: Some(fast_poll()),
        ..Setup::default()
    }
    .start();
    rig.set_unknown("a", Some(SOON));
    let t = ContextKey::Terminal(term(1));
    rig.host.locate(t, given("/f/a"));
    assert_eq!(rig.call(), "/f/a");
    rig.host.locate(t, given("/f/b"));
    assert_eq!(rig.call(), "/f/b");
    assert_eq!(rig.answer(), (t, ctx("b")));
    rig.no_call(); // longer than the retry would have waited

    let u = ContextKey::Terminal(term(2));
    rig.host.locate(u, given("/f/a"));
    assert_eq!(rig.call(), "/f/a");
    rig.host.forget(term(2));
    rig.barrier(1);
    rig.no_call();
}

#[test]
fn an_unknown_probe_is_answered_empty_once() {
    let rig = Setup {
        folders: vec!["a"],
        cfg: Some(fast_poll()),
        ..Setup::default()
    }
    .start();
    rig.set_unknown("a", Some(SOON));
    rig.host.locate(ContextKey::Probe(3), given("/f/a"));
    assert_eq!(rig.call(), "/f/a");
    assert_eq!(
        rig.answer(),
        (ContextKey::Probe(3), TerminalContext::default())
    );
    rig.no_call();
    assert_eq!(rig.sent.try_recv(), Err(TryRecvError::Empty));
}

#[test]
fn unknown_forever_retries_no_faster_than_refresh_min() {
    let rig = Setup {
        folders: vec!["a"],
        cfg: Some(fast_poll()),
        ..Setup::default()
    }
    .start();
    rig.set_unknown("a", Some(Duration::ZERO));
    rig.host
        .locate(ContextKey::Terminal(term(1)), given("/f/a"));
    let end = std::time::Instant::now() + Duration::from_millis(700);
    let mut calls = 0;
    while let Some(left) = end.checked_duration_since(std::time::Instant::now()) {
        if rig.calls.recv_timeout(left).is_ok() {
            calls += 1;
        }
    }
    // refresh_min is 200 ms: at most the first resolve and one every 200 ms after it.
    assert!((2..=5).contains(&calls), "{calls} resolves");
    assert_eq!(rig.sent.try_recv(), Err(TryRecvError::Empty));
}

#[test]
fn a_refresh_while_a_retry_is_owed_gives_one_resolve() {
    let rig = Setup {
        folders: vec!["a"],
        cfg: Some(fast_poll()),
        ..Setup::default()
    }
    .start();
    rig.set_unknown("a", Some(Duration::from_millis(400)));
    rig.host
        .locate(ContextKey::Terminal(term(1)), given("/f/a"));
    assert_eq!(rig.call(), "/f/a");
    for _ in 0..5 {
        rig.host.refresh(term(1));
    }
    // The lookup is known again before the trailing resolve. Five refreshes make that one resolve, at the
    // end of the interval (200 ms), and it ends the retry owed at 400 ms: no second resolve follows.
    rig.set_unknown("a", None);
    assert_eq!(rig.call(), "/f/a");
    assert_eq!(rig.answer(), (ContextKey::Terminal(term(1)), ctx("a")));
    rig.no_call();
}

#[test]
fn two_terminals_in_one_folder_share_each_retry() {
    let mut rig = Setup {
        folders: vec!["a", "x"],
        gated: true,
        cfg: Some(fast_poll()),
        ..Setup::default()
    }
    .start();
    rig.set_unknown("a", Some(SOON));
    // A probe holds the host at the gate so both locates are one drain.
    rig.host.locate(ContextKey::Probe(1), given("/f/x"));
    assert_eq!(rig.call(), "/f/x");
    for n in 1..=2 {
        rig.host
            .locate(ContextKey::Terminal(term(n)), given("/f/a"));
    }
    drop(rig.gate.take());
    rig.answer(); // the probe
    assert_eq!(rig.call(), "/f/a"); // one resolve for both
    rig.set_unknown("a", None);
    // Both are due at the same instant: the retry is one resolve that answers both.
    assert_eq!(rig.call(), "/f/a");
    rig.answer();
    rig.answer();
    rig.no_call();
}

/// Never knows: every lookup is unknown after 50 ms.
struct Unsure;

impl ContextProvider for Unsure {
    fn id(&self) -> &'static str {
        "unsure"
    }

    fn resolve(&mut self, _: &ContextFolder) -> Result<Option<ContextFact>, ContextRetry> {
        Err(ContextRetry { after: SOON })
    }

    fn watch(&self, _: &ContextFact) -> Vec<String> {
        Vec::new()
    }
}

#[test]
fn terminals_resolved_together_get_one_retry_deadline() {
    let (tx, _rx) = unbounded();
    let mut host = crate::host::Host::new(
        vec![Box::new(Unsure)],
        Arc::new(ChannelSink(tx)),
        fast_poll(),
    );
    let mut jobs = Vec::new();
    for n in 1..=3 {
        let msg = crate::host::Msg::Locate(ContextKey::Terminal(term(n)), given("/f/a"));
        host.apply(msg, std::time::Instant::now(), &mut jobs);
    }
    host.resolve_all(jobs);
    let at: Vec<_> = (1..=3).map(|n| host.terminals[&term(n)].retry_at).collect();
    assert!(at[0].is_some(), "a retry is owed");
    assert!(at.iter().all(|a| *a == at[0]), "{at:?}");
}

#[test]
fn with_several_providers_one_unknown_makes_the_answer_unknown_and_the_earliest_retry_wins() {
    let providers = vec![
        provider(Err(retry(100))),
        provider(Err(retry(300))),
        provider(Ok(Some(fact("a")))),
    ];
    let mut host = Host::new(providers, quiet_sink(), HostConfig::default());
    let before = Instant::now();
    let Resolved::Unknown(Some(at)) = host.resolve(&given("/f/a")) else {
        panic!("one unknown provider must make the answer unknown");
    };
    assert!(
        at >= before + Duration::from_secs(100) && at < before + Duration::from_secs(200),
        "the retry is the shorter, 100 s: {:?}",
        at.saturating_duration_since(before)
    );
}
