use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TryRecvError, unbounded};
use jetty_core::{
    Branch, ContextFact, ContextKey, ContextProvider, ContextRetry, ContextService, ContextSink,
    ContextSpawner, GitContext, RepoId, TerminalContext, TerminalId,
};

use jetty_platform::probe::COOL_DOWN_START;

use super::{
    ContextHost, Finished, Host, HostConfig, HostSpawner, Job, MAX_INTERVAL, MIN_REFRESH, Msg,
    Resolved,
};

/// Long enough that a missing message is a bug, not a slow machine.
const WAIT: Duration = Duration::from_secs(5);
/// How long to watch for a message that must not come.
const QUIET: Duration = Duration::from_millis(300);

fn fact(name: &str) -> ContextFact {
    ContextFact::Git(GitContext {
        repo: RepoId::new(format!("/r/{name}/.git")),
        repo_name: name.to_owned(),
        worktree: Some(format!("/r/{name}")),
        branch: Branch::Named("main".to_owned()),
    })
}

fn ctx(name: &str) -> TerminalContext {
    TerminalContext::from_facts(vec![fact(name)])
}

fn term(n: u64) -> TerminalId {
    TerminalId::from(n)
}

/// Answers from a shared map, records each call, and can block, panic or count calls in flight.
struct Fake {
    answers: Arc<Mutex<HashMap<String, ContextFact>>>,
    /// Folders whose lookup is unknown, with the retry time they give.
    unknown: Arc<Mutex<HashMap<String, Duration>>>,
    /// Watched files per repo id.
    watches: HashMap<String, Vec<String>>,
    calls: Sender<String>,
    gate: Option<Receiver<()>>,
    panic_on: Option<String>,
    in_flight: Arc<AtomicUsize>,
    most_in_flight: Arc<AtomicUsize>,
    /// Closed when the fake is dropped.
    _alive: Sender<()>,
}

impl ContextProvider for Fake {
    fn id(&self) -> &'static str {
        "fake"
    }

    fn resolve(&mut self, cwd: &str) -> Result<Option<ContextFact>, ContextRetry> {
        let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        self.most_in_flight.fetch_max(now, Ordering::SeqCst);
        // Read before the call is announced, so a test that switches the answer after seeing the call
        // changes the next resolve, not this one.
        let out = self.answers.lock().unwrap().get(cwd).cloned();
        let unknown = self.unknown.lock().unwrap().get(cwd).copied();
        let _ = self.calls.send(cwd.to_owned());
        if let Some(gate) = &self.gate {
            let _ = gate.recv();
        }
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
        assert!(
            self.panic_on.as_deref() != Some(cwd),
            "fake panics for {cwd}"
        );
        match unknown {
            Some(after) => Err(ContextRetry { after }),
            None => Ok(out),
        }
    }

    fn watch(&self, fact: &ContextFact) -> Vec<String> {
        let ContextFact::Git(g) = fact else {
            return Vec::new();
        };
        self.watches
            .get(g.repo.as_str())
            .cloned()
            .unwrap_or_default()
    }
}

struct ChannelSink(Sender<(ContextKey, TerminalContext)>);

impl ContextSink for ChannelSink {
    fn context(&self, key: ContextKey, ctx: TerminalContext) {
        let _ = self.0.send((key, ctx));
    }
}

/// A sink whose `panic_on`th answer (counting from 1) panics; the others reach the channel.
struct PanicOnNthSink {
    inner: ChannelSink,
    panic_on: usize,
    calls: AtomicUsize,
}

impl ContextSink for PanicOnNthSink {
    fn context(&self, key: ContextKey, ctx: TerminalContext) {
        let nth = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        assert!(nth != self.panic_on, "the sink panics on answer {nth}");
        self.inner.context(key, ctx);
    }
}

/// Answers a fixed result for every folder.
struct Scripted(Result<Option<ContextFact>, ContextRetry>);

impl ContextProvider for Scripted {
    fn id(&self) -> &'static str {
        "scripted"
    }

    fn resolve(&mut self, _cwd: &str) -> Result<Option<ContextFact>, ContextRetry> {
        self.0.clone()
    }

    fn watch(&self, _fact: &ContextFact) -> Vec<String> {
        Vec::new()
    }
}

/// A started host around one [`Fake`], with the channels to observe it.
struct Rig {
    host: Box<dyn ContextService>,
    answers: Arc<Mutex<HashMap<String, ContextFact>>>,
    unknown: Arc<Mutex<HashMap<String, Duration>>>,
    calls: Receiver<String>,
    sent: Receiver<(ContextKey, TerminalContext)>,
    gate: Option<Sender<()>>,
    most_in_flight: Arc<AtomicUsize>,
    alive: Receiver<()>,
    /// Held while a host that panics runs, and dropped after the host has stopped. Declared last.
    _panics: Option<MutexGuard<'static, ()>>,
}

#[derive(Default)]
struct Setup {
    folders: Vec<&'static str>,
    watches: Vec<(&'static str, String)>,
    gated: bool,
    panic_on: Option<&'static str>,
    /// The answer (counting from 1) at which the sink panics.
    sink_panics_on: Option<usize>,
    cfg: Option<HostConfig>,
}

impl Setup {
    /// Each folder `/f/<name>` answers `fact(<name>)`.
    fn start(self) -> Rig {
        let panics = (self.panic_on.is_some() || self.sink_panics_on.is_some()).then(panic_logs);
        let answers: HashMap<String, ContextFact> = self
            .folders
            .iter()
            .map(|n| (format!("/f/{n}"), fact(n)))
            .collect();
        let answers = Arc::new(Mutex::new(answers));
        let unknown = Arc::new(Mutex::new(HashMap::new()));
        let mut watches: HashMap<String, Vec<String>> = HashMap::new();
        for (name, file) in self.watches {
            watches
                .entry(format!("/r/{name}/.git"))
                .or_default()
                .push(file);
        }
        let (calls_tx, calls) = unbounded();
        let (gate_tx, gate_rx) = unbounded();
        let (alive_tx, alive) = unbounded();
        let most_in_flight = Arc::new(AtomicUsize::new(0));
        let fake = Fake {
            answers: Arc::clone(&answers),
            unknown: Arc::clone(&unknown),
            watches,
            calls: calls_tx,
            gate: self.gated.then_some(gate_rx),
            panic_on: self.panic_on.map(str::to_owned),
            in_flight: Arc::new(AtomicUsize::new(0)),
            most_in_flight: Arc::clone(&most_in_flight),
            _alive: alive_tx,
        };
        let (sent_tx, sent) = unbounded();
        let spawner = HostSpawner::new(vec![Box::new(fake)], self.cfg.unwrap_or_default());
        let sink: Arc<dyn ContextSink> = match self.sink_panics_on {
            Some(panic_on) => Arc::new(PanicOnNthSink {
                inner: ChannelSink(sent_tx),
                panic_on,
                calls: AtomicUsize::new(0),
            }),
            None => Arc::new(ChannelSink(sent_tx)),
        };
        let host = Box::new(spawner).start(sink);
        Rig {
            host,
            answers,
            unknown,
            calls,
            sent,
            gate: self.gated.then_some(gate_tx),
            most_in_flight,
            alive,
            _panics: panics,
        }
    }
}

impl Rig {
    fn call(&self) -> String {
        self.calls.recv_timeout(WAIT).expect("a resolve")
    }

    fn answer(&self) -> (ContextKey, TerminalContext) {
        self.sent.recv_timeout(WAIT).expect("an answer")
    }

    /// Makes the lookup of `/f/<name>` unknown with `after` left, or known again with `None`.
    fn set_unknown(&self, name: &str, after: Option<Duration>) {
        let mut unknown = self.unknown.lock().unwrap();
        match after {
            Some(after) => unknown.insert(format!("/f/{name}"), after),
            None => unknown.remove(&format!("/f/{name}")),
        };
    }

    fn no_call(&self) {
        assert_eq!(
            self.calls.recv_timeout(QUIET),
            Err(RecvTimeoutError::Timeout)
        );
    }

    /// Waits until every message sent before it has been handled: a probe in folder `/f/barrier`.
    fn barrier(&self, id: u64) {
        self.host
            .locate(ContextKey::Probe(id), "/f/barrier".to_owned());
        assert_eq!(self.call(), "/f/barrier");
        assert_eq!(
            self.answer(),
            (ContextKey::Probe(id), TerminalContext::default())
        );
    }
}

fn fast_poll() -> HostConfig {
    HostConfig::new(Duration::from_millis(50), Duration::from_millis(200))
}

/// Moves `path`'s modification time to a time it never had.
fn touch(path: &str, secs: u64) {
    let f = File::options().write(true).open(path).unwrap();
    f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
        .unwrap();
}

fn temp_file(dir: &tempfile::TempDir, name: &str) -> String {
    let path = dir.path().join(name);
    File::create(&path).unwrap();
    path.to_str().unwrap().to_owned()
}

const SOON: Duration = Duration::from_millis(50);
/// The probe deadline for a test that also needs a healthy answer: a gated stall times out at any deadline, and a
/// loaded machine must not make a good probe miss this one.
const PROBE_DEADLINE: Duration = Duration::from_millis(250);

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
    rig.host.locate(t, "/f/a".to_owned());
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
    rig.host.locate(t, "/f/a".to_owned());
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
    rig.host.locate(t, "/f/a".to_owned());
    assert_eq!(rig.call(), "/f/a");
    assert_eq!(rig.answer(), (t, ctx("a")));

    // The shell moves to `b`, whose lookup is unknown: `a`'s context no longer describes the
    // terminal, so the empty context is sent once.
    rig.set_unknown("b", Some(Duration::from_millis(1500)));
    rig.host.locate(t, "/f/b".to_owned());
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
fn a_new_folder_or_forget_cancels_the_retry() {
    let rig = Setup {
        folders: vec!["a", "b"],
        cfg: Some(fast_poll()),
        ..Setup::default()
    }
    .start();
    rig.set_unknown("a", Some(SOON));
    let t = ContextKey::Terminal(term(1));
    rig.host.locate(t, "/f/a".to_owned());
    assert_eq!(rig.call(), "/f/a");
    rig.host.locate(t, "/f/b".to_owned());
    assert_eq!(rig.call(), "/f/b");
    assert_eq!(rig.answer(), (t, ctx("b")));
    rig.no_call(); // longer than the retry would have waited

    let u = ContextKey::Terminal(term(2));
    rig.host.locate(u, "/f/a".to_owned());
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
    rig.host.locate(ContextKey::Probe(3), "/f/a".to_owned());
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
        .locate(ContextKey::Terminal(term(1)), "/f/a".to_owned());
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
        .locate(ContextKey::Terminal(term(1)), "/f/a".to_owned());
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
    rig.host.locate(ContextKey::Probe(1), "/f/x".to_owned());
    assert_eq!(rig.call(), "/f/x");
    for n in 1..=2 {
        rig.host
            .locate(ContextKey::Terminal(term(n)), "/f/a".to_owned());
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

    fn resolve(&mut self, _: &str) -> Result<Option<ContextFact>, ContextRetry> {
        Err(ContextRetry { after: SOON })
    }

    fn watch(&self, _: &ContextFact) -> Vec<String> {
        Vec::new()
    }
}

#[test]
fn terminals_resolved_together_get_one_retry_deadline() {
    let (tx, _rx) = unbounded();
    let mut host = super::Host::new(
        vec![Box::new(Unsure)],
        Arc::new(ChannelSink(tx)),
        fast_poll(),
    );
    let mut jobs = Vec::new();
    for n in 1..=3 {
        let msg = super::Msg::Locate(ContextKey::Terminal(term(n)), "/f/a".to_owned());
        host.apply(msg, std::time::Instant::now(), &mut jobs);
    }
    host.resolve_all(jobs);
    let at: Vec<_> = (1..=3).map(|n| host.terminals[&term(n)].retry_at).collect();
    assert!(at[0].is_some(), "a retry is owed");
    assert!(at.iter().all(|a| *a == at[0]), "{at:?}");
}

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
fn refreshes_are_coalesced_to_one_per_interval() {
    let rig = Setup {
        folders: vec!["a"],
        cfg: Some(fast_poll()),
        ..Setup::default()
    }
    .start();
    rig.host
        .locate(ContextKey::Terminal(term(1)), "/f/a".to_owned());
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
        .locate(ContextKey::Terminal(term(1)), "/f/a".to_owned());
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
        .locate(ContextKey::Terminal(term(1)), "/f/a".to_owned());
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
    rig.host.locate(t, "/f/a".to_owned());
    assert_eq!(rig.call(), "/f/a");
    assert_eq!(rig.answer(), (t, ctx("a")));

    rig.host.locate(t, "/f/a".to_owned());
    assert_eq!(rig.call(), "/f/a");
    rig.barrier(1); // its answer is the next one: nothing was resent

    rig.host.locate(t, "/f/b".to_owned());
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
        .locate(ContextKey::Terminal(term(1)), "/f/a".to_owned());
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
fn drop_joins_the_thread() {
    let rig = Setup {
        folders: vec!["a"],
        ..Setup::default()
    }
    .start();
    rig.host
        .locate(ContextKey::Terminal(term(1)), "/f/a".to_owned());
    rig.answer();
    let Rig { host, alive, .. } = rig;
    assert_eq!(alive.try_recv(), Err(TryRecvError::Empty));
    drop(host);
    // Joined: the provider was dropped before `drop` returned.
    assert_eq!(alive.try_recv(), Err(TryRecvError::Disconnected));
}

fn short_stop() -> HostConfig {
    HostConfig::default().with_stop_wait(Duration::from_millis(100))
}

#[test]
fn drop_returns_when_a_provider_never_returns() {
    let mut rig = Setup {
        folders: vec!["a"],
        gated: true,
        cfg: Some(short_stop()),
        ..Setup::default()
    }
    .start();
    rig.host
        .locate(ContextKey::Terminal(term(1)), "/f/a".to_owned());
    rig.call(); // the resolve, held at the gate
    let gate = rig.gate.take().unwrap();
    let Rig { host, alive, .. } = rig;
    let (done_tx, done) = unbounded();
    thread::spawn(move || {
        drop(host);
        let _ = done_tx.send(());
    });
    done.recv_timeout(WAIT)
        .expect("drop returns although the provider is stuck");
    assert_eq!(alive.try_recv(), Err(TryRecvError::Empty));
    drop(gate); // the stuck resolve finishes; the detached thread ends
    assert_eq!(
        alive.recv_timeout(WAIT),
        Err(RecvTimeoutError::Disconnected)
    );
}

#[test]
fn drop_joins_a_resolve_that_finishes_inside_the_wait() {
    let mut rig = Setup {
        folders: vec!["a"],
        gated: true,
        cfg: Some(HostConfig::default().with_stop_wait(WAIT)),
        ..Setup::default()
    }
    .start();
    rig.host
        .locate(ContextKey::Terminal(term(1)), "/f/a".to_owned());
    rig.call();
    let gate = rig.gate.take().unwrap();
    let Rig { host, alive, .. } = rig;
    let opener = thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));
        drop(gate);
    });
    drop(host);
    // Joined, not detached: the provider is already gone.
    assert_eq!(alive.try_recv(), Err(TryRecvError::Disconnected));
    opener.join().unwrap();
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

#[test]
fn drop_returns_at_once_when_the_thread_died_of_a_panic() {
    // Covers only `ContextHost::drop` on a thread that ended by a panic. The real thread catches its panics
    // (`run_guarded`) and returns normally, so this does not exercise the spawner's unwind path.
    let logs = logged(|| {
        let (tx, _rx) = unbounded();
        let (finished_tx, finished) = crossbeam_channel::bounded::<()>(0);
        let handle = thread::spawn(move || {
            let _finished = Finished(finished_tx);
            panic!("the thread dies");
        });
        assert_eq!(
            finished.recv_timeout(WAIT),
            Err(RecvTimeoutError::Disconnected)
        );
        let host = ContextHost {
            tx,
            thread: Some((handle, finished)),
            stop_wait: WAIT,
        };
        let started = Instant::now();
        drop(host);
        assert!(
            started.elapsed() < WAIT / 2,
            "drop waited out the stop time: {:?}",
            started.elapsed()
        );
    });
    assert!(logs.contains("the thread dies"), "the log: {logs}");
}

fn provider(result: Result<Option<ContextFact>, ContextRetry>) -> Box<dyn ContextProvider> {
    Box::new(Scripted(result))
}

fn retry(secs: u64) -> ContextRetry {
    ContextRetry {
        after: Duration::from_secs(secs),
    }
}

fn quiet_sink() -> Arc<dyn ContextSink> {
    Arc::new(ChannelSink(unbounded().0))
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
    let Resolved::Unknown(Some(at)) = host.resolve("/f/a") else {
        panic!("one unknown provider must make the answer unknown");
    };
    assert!(
        at >= before + Duration::from_secs(100) && at < before + Duration::from_secs(200),
        "the retry is the shorter, 100 s: {:?}",
        at.saturating_duration_since(before)
    );
}

#[test]
fn a_zero_refresh_interval_is_floored() {
    let cfg = HostConfig::new(Duration::ZERO, Duration::ZERO);
    let host = Host::new(Vec::new(), quiet_sink(), cfg);
    assert_eq!(host.cfg.refresh_min, MIN_REFRESH);
    assert_eq!(host.cfg.watch_poll, MIN_REFRESH);
}

/// A host with one terminal located and resolved, its drain at `now`.
fn host_with_located_terminal(cfg: HostConfig, now: Instant) -> Host {
    let mut host = Host::new(vec![provider(Ok(Some(fact("a"))))], quiet_sink(), cfg);
    let mut jobs = Vec::new();
    let locate = Msg::Locate(ContextKey::Terminal(term(1)), "/f/a".to_owned());
    host.apply(locate, now, &mut jobs);
    host.apply(Msg::Refresh(term(1)), now, &mut jobs);
    host.resolve_all(jobs);
    host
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
    let locate = Msg::Locate(ContextKey::Terminal(term(1)), "/f/a".to_owned());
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
    host.mtimes.insert(file.clone(), super::modified(&file));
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
fn a_stuck_watch_file_is_skipped_and_others_still_change() {
    let dir = tempfile::tempdir().unwrap();
    let a = temp_file(&dir, "a");
    let b = temp_file(&dir, "b");
    let now = Instant::now();
    let cfg = fast_poll().with_probe_timeout(PROBE_DEADLINE);
    let mut host = Host::new(vec![provider(Ok(Some(fact("a"))))], quiet_sink(), cfg);
    let mut jobs = Vec::new();
    for n in [1, 2] {
        let locate = Msg::Locate(ContextKey::Terminal(term(n)), format!("/f/{n}"));
        host.apply(locate, now, &mut jobs);
    }
    host.resolve_all(std::mem::take(&mut jobs));
    host.terminals.get_mut(&term(1)).unwrap().watch = vec![a.clone()];
    host.terminals.get_mut(&term(2)).unwrap().watch = vec![b.clone()];
    host.mtimes.insert(a.clone(), super::modified(&a));
    host.mtimes.insert(b.clone(), super::modified(&b));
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
    host.mtimes.insert(file.clone(), super::modified(&file));
    host.next_poll = Some(now);
    touch(&file, 7);
    host.poll(now, &mut jobs);
    host.resolve_all(jobs);
}

#[test]
fn drop_of_a_host_whose_thread_never_started_returns() {
    let (tx, _rx) = unbounded();
    drop(ContextHost {
        tx,
        thread: None,
        stop_wait: Duration::from_millis(100),
    });
}

/// A `tracing` writer that appends to a shared buffer.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Taken by every test whose host thread logs a caught panic, and by [`logged`]. `tracing` caches whether a
/// callsite is enabled, computed when the callsite is first reached. A thread with no subscriber that is
/// registering a callsite while a scoped subscriber is installed on another can store "never" after the
/// subscriber's cache rebuild, and the subscriber's thread then logs nothing. Holding this keeps one thread
/// at a time on those callsites.
fn panic_logs() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What `f` logs on this thread, as text. `f` runs twice: first with no subscriber, so every callsite it
/// reaches has registered (under [`panic_logs`]) before the scoped subscriber exists, which then asks each
/// one afresh. `f` builds its own state, so it can run twice.
fn logged(f: impl Fn()) -> String {
    let _panics = panic_logs();
    f();
    let logs = Captured::default();
    let writer = logs.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::ERROR)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        tracing::callsite::rebuild_interest_cache();
        f();
    });
    let bytes = logs.0.lock().unwrap().clone();
    String::from_utf8_lossy(&bytes).into_owned()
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
            !super::send(&sink, ContextKey::Probe(1), ctx("a")),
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
        super::run_guarded(host, &rx);
    });
    assert!(logs.contains("id panics"), "the log: {logs}");
}
