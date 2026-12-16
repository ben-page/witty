use super::support::{
    ChannelSink, PanicOnNthSink, SOON, Setup, ctx, fast_poll, logged, quiet_sink, term,
};
use crate::host::{Host, HostConfig, Msg};
use crossbeam_channel::unbounded;
use jetty_core::{ContextFact, ContextKey, ContextProvider, ContextRetry, TerminalContext};
use std::sync::atomic::AtomicUsize;

#[test]
fn a_panicking_provider_does_not_kill_the_host() {
    let rig = Setup {
        folders: vec!["boom", "ok"],
        panic_on: Some("/f/boom"),
        ..Setup::default()
    }
    .start();
    rig.host
        .locate(ContextKey::Terminal(term(1)), "/f/boom".to_owned());
    assert_eq!(rig.call(), "/f/boom");
    assert_eq!(
        rig.answer(),
        (ContextKey::Terminal(term(1)), TerminalContext::default())
    );

    rig.host
        .locate(ContextKey::Terminal(term(2)), "/f/ok".to_owned());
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
        .locate(ContextKey::Terminal(term(1)), "/f/a".to_owned());
    assert_eq!(rig.call(), "/f/a"); // resolved; its send panics and is lost
    // The lost send is not recorded as delivered: a refresh sends the same context again.
    rig.host.refresh(term(1));
    assert_eq!(rig.call(), "/f/a");
    assert_eq!(rig.answer(), (ContextKey::Terminal(term(1)), ctx("a")));
    // The host still serves: a probe in the same drain order answers through the sink.
    rig.host.locate(ContextKey::Probe(7), "/f/a".to_owned());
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
    rig.host.locate(t, "/f/a".to_owned());
    assert_eq!(rig.call(), "/f/a");
    assert_eq!(rig.answer(), (t, ctx("a")));

    // The shell moves to `b`, whose lookup is unknown; the empty context's send panics and is lost.
    rig.set_unknown("b", Some(SOON));
    rig.host.locate(t, "/f/b".to_owned());
    assert_eq!(rig.call(), "/f/b");
    // The loss is not recorded as delivered: the retry sends the empty context again.
    assert_eq!(rig.call(), "/f/b");
    assert_eq!(rig.answer(), (t, TerminalContext::default()));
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

    fn resolve(&mut self, _cwd: &str) -> Result<Option<ContextFact>, ContextRetry> {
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
        host.resolve("/f/a");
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
            !crate::host::send(&sink, ContextKey::Probe(1), ctx("a")),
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
        tx.send(Msg::Locate(ContextKey::Probe(1), "/f/a".to_owned()))
            .unwrap();
        crate::host::run_guarded(host, &rx);
    });
    assert!(logs.contains("id panics"), "the log: {logs}");
}
