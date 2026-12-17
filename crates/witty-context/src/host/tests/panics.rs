use super::support::{
    ChannelSink, PanicOnNthSink, SOON, Setup, answer_for, ctx, fact, fast_poll,
    locate_in_one_drain, logged, panic_logs, provider, quiet_sink, term,
};
use crate::host::{Host, HostConfig, Msg};
use crate::test_support::given;
use crossbeam_channel::unbounded;
use witty_core::{
    ContextFact, ContextFolder, ContextKey, ContextProvider, ContextRetry, TerminalContext,
};
use std::slice;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

#[test]
fn a_panicking_provider_does_not_kill_the_host() {
    let rig = Setup {
        folders: vec!["boom", "ok"],
        panic_on: Some("/f/boom"),
        ..Setup::default()
    }
    .start();
    rig.host
        .locate(ContextKey::Terminal(term(1)), given("/f/boom"));
    assert_eq!(rig.call(), "/f/boom");
    assert_eq!(
        rig.answer(),
        (ContextKey::Terminal(term(1)), TerminalContext::default())
    );

    rig.host
        .locate(ContextKey::Terminal(term(2)), given("/f/ok"));
    assert_eq!(rig.call(), "/f/ok");
    assert_eq!(rig.answer(), (ContextKey::Terminal(term(2)), ctx("ok")));
}

#[test]
fn a_panicking_sink_loses_one_send_not_the_host() {
    let rig = Setup {
        folders: vec!["a"],
        sink_panics_on: Some(1),
        cfg: Some(fast_poll()),
        ..Setup::default()
    }
    .start();
    rig.host
        .locate(ContextKey::Terminal(term(1)), given("/f/a"));
    assert_eq!(rig.call(), "/f/a"); // resolved; its send panics and is lost
    // The lost send is not recorded as delivered: a refresh sends the same context again.
    rig.host.refresh(term(1));
    assert_eq!(rig.call(), "/f/a");
    assert_eq!(rig.answer(), (ContextKey::Terminal(term(1)), ctx("a")));
    // The host still serves: a probe in the same drain order answers through the sink.
    rig.host.locate(ContextKey::Probe(7), given("/f/a"));
    assert_eq!(rig.call(), "/f/a");
    assert_eq!(rig.answer(), (ContextKey::Probe(7), ctx("a")));
}

#[test]
fn a_lost_empty_context_after_a_cd_is_sent_again_on_the_retry() {
    let rig = Setup {
        folders: vec!["a", "b"],
        sink_panics_on: Some(2),
        cfg: Some(fast_poll()),
        ..Setup::default()
    }
    .start();
    let t = ContextKey::Terminal(term(1));
    rig.host.locate(t, given("/f/a"));
    assert_eq!(rig.call(), "/f/a");
    assert_eq!(rig.answer(), (t, ctx("a")));

    // The shell moves to `b`, whose lookup is unknown; the empty context's send panics and is lost.
    rig.set_unknown("b", Some(SOON));
    rig.host.locate(t, given("/f/b"));
    assert_eq!(rig.call(), "/f/b");
    // The loss is not recorded as delivered: the retry sends the empty context again.
    assert_eq!(rig.call(), "/f/b");
    assert_eq!(rig.answer(), (t, TerminalContext::default()));
}

#[test]
fn a_lost_answer_after_a_cd_keeps_the_record_of_the_last_one() {
    let rig = Setup {
        folders: vec!["a"],
        sink_panics_on: Some(2),
        cfg: Some(fast_poll()),
        ..Setup::default()
    }
    .start();
    rig.share_fact("a", "b");
    let t = ContextKey::Terminal(term(1));
    rig.host.locate(t, given("/f/a"));
    assert_eq!(rig.call(), "/f/a");
    assert_eq!(rig.whole_answer(), answer_for(t, "a", ctx("a")));

    // `b` has an equal context; its answer is lost.
    rig.host.locate(t, given("/f/b"));
    assert_eq!(rig.call(), "/f/b");
    // `b` is unknown now. The terminal still holds `a`'s context, so it is cleared.
    rig.set_unknown("b", Some(Duration::from_secs(600)));
    rig.host.locate(t, given("/f/b"));
    assert_eq!(rig.call(), "/f/b");
    assert_eq!(
        rig.whole_answer(),
        answer_for(t, "b", TerminalContext::default())
    );
}

#[test]
fn a_lost_answer_stays_owed() {
    let _panics = panic_logs();
    let (tx, sent) = unbounded();
    let sink = PanicOnNthSink {
        inner: ChannelSink(tx),
        panic_on: 2,
        calls: AtomicUsize::new(0),
    };
    let providers = vec![provider(Ok(Some(fact("r"))))];
    let mut host = Host::new(providers, Arc::new(sink), HostConfig::default());
    let (a, b) = (given("/f/a"), given("/f/b"));
    let for_a = answer_for(ContextKey::Terminal(term(1)), "a", ctx("r"));
    locate_in_one_drain(&mut host, &[&a]);
    assert_eq!(sent.try_iter().collect::<Vec<_>>(), slice::from_ref(&for_a));

    // Away and back: the answer owed is lost. The next lookup sends it, though it equals the last one taken.
    locate_in_one_drain(&mut host, &[&b, &a]);
    assert_eq!(sent.try_iter().collect::<Vec<_>>(), []);
    locate_in_one_drain(&mut host, &[&a]);
    assert_eq!(sent.try_iter().collect::<Vec<_>>(), [for_a]);
}

/// A provider that panics with `text` in `resolve`, or in `id` when `in_id` is set.
struct Panics {
    text: &'static str,
    in_id: bool,
}

impl ContextProvider for Panics {
    fn id(&self) -> &'static str {
        assert!(!self.in_id, "{}", self.text);
        "panics"
    }

    fn resolve(&mut self, _: &ContextFolder) -> Result<Option<ContextFact>, ContextRetry> {
        panic!("{}", self.text);
    }

    fn watch(&self, _fact: &ContextFact) -> Vec<String> {
        Vec::new()
    }
}

#[test]
fn a_panicking_provider_is_logged_with_its_message() {
    let logs = logged(|| {
        let providers: Vec<Box<dyn ContextProvider>> = vec![Box::new(Panics {
            text: "provider says no",
            in_id: false,
        })];
        let mut host = Host::new(providers, quiet_sink(), HostConfig::default());
        host.resolve(&given("/f/a"));
    });
    assert!(logs.contains("provider says no"), "the log: {logs}");
}

#[test]
fn a_panicking_sink_is_logged_with_its_message() {
    let logs = logged(|| {
        let sink = PanicOnNthSink {
            inner: ChannelSink(unbounded().0),
            panic_on: 1,
            calls: AtomicUsize::new(0),
        };
        assert!(
            !crate::host::send(&sink, answer_for(ContextKey::Probe(1), "a", ctx("a"))),
            "the panicking send reports false"
        );
    });
    assert!(
        logs.contains("the sink panics on answer 1"),
        "the log: {logs}"
    );
}

#[test]
fn a_panicking_host_thread_is_logged_with_its_message() {
    // `id` runs outside the provider guard, so its panic unwinds out of `run` into `run_guarded`.
    let logs = logged(|| {
        let providers: Vec<Box<dyn ContextProvider>> = vec![Box::new(Panics {
            text: "id panics",
            in_id: true,
        })];
        let host = Host::new(providers, quiet_sink(), HostConfig::default());
        let (tx, rx) = unbounded();
        tx.send(Msg::Locate(ContextKey::Probe(1), given("/f/a")))
            .unwrap();
        crate::host::handle::run_guarded(host, &rx);
    });
    assert!(logs.contains("id panics"), "the log: {logs}");
}
