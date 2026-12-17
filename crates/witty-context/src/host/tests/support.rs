use crate::host::{Host, HostConfig, HostSpawner, Msg};
use crate::test_support::given;
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, unbounded};
use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};
use witty_core::{
    Branch, ContextAnswer, ContextFact, ContextFolder, ContextKey, ContextProvider, ContextRetry,
    ContextService, ContextSink, ContextSpawner, GitContext, RepoId, TerminalContext, TerminalId,
};

/// Long enough that a missing message is a bug, not a slow machine.
pub(super) const WAIT: Duration = Duration::from_secs(5);
/// How long to watch for a message that must not come.
pub(super) const QUIET: Duration = Duration::from_millis(300);

pub(super) fn fact(name: &str) -> ContextFact {
    ContextFact::Git(GitContext {
        repo: RepoId::new(format!("/r/{name}/.git")),
        repo_name: name.to_owned(),
        worktree: Some(format!("/r/{name}")),
        branch: Branch::Named("main".to_owned()),
    })
}

pub(super) fn ctx(name: &str) -> TerminalContext {
    TerminalContext::from_facts(vec![fact(name)])
}

/// `key`'s answer for the folder `/f/<folder>`, located as given.
pub(super) fn answer_for(key: ContextKey, folder: &str, ctx: TerminalContext) -> ContextAnswer {
    let folder = given(&format!("/f/{folder}"));
    ContextAnswer { key, folder, ctx }
}

pub(super) fn term(n: u64) -> TerminalId {
    TerminalId::from(n)
}

/// Answers by logical folder from a shared map, records each call, and can block, panic or count calls in flight.
pub(super) struct Fake {
    pub(super) answers: Arc<Mutex<HashMap<String, ContextFact>>>,
    /// Folders whose lookup is unknown, with the retry time they give.
    pub(super) unknown: Arc<Mutex<HashMap<String, Duration>>>,
    /// Watched files per repo id.
    pub(super) watches: HashMap<String, Vec<String>>,
    pub(super) calls: Sender<String>,
    pub(super) gate: Option<Receiver<()>>,
    pub(super) panic_on: Option<String>,
    pub(super) in_flight: Arc<AtomicUsize>,
    pub(super) most_in_flight: Arc<AtomicUsize>,
    /// Closed when the fake is dropped.
    pub(super) _alive: Sender<()>,
}

impl ContextProvider for Fake {
    fn id(&self) -> &'static str {
        "fake"
    }

    fn resolve(&mut self, folder: &ContextFolder) -> Result<Option<ContextFact>, ContextRetry> {
        let cwd = folder.logical.as_str();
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

pub(super) struct ChannelSink(pub(super) Sender<ContextAnswer>);

impl ContextSink for ChannelSink {
    fn context(&self, answer: ContextAnswer) {
        let _ = self.0.send(answer);
    }
}

/// A sink whose `panic_on`th answer (counting from 1) panics; the others reach the channel.
pub(super) struct PanicOnNthSink {
    pub(super) inner: ChannelSink,
    pub(super) panic_on: usize,
    pub(super) calls: AtomicUsize,
}

impl ContextSink for PanicOnNthSink {
    fn context(&self, answer: ContextAnswer) {
        let nth = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        assert!(nth != self.panic_on, "the sink panics on answer {nth}");
        self.inner.context(answer);
    }
}

/// Answers a fixed result for every folder.
pub(super) struct Scripted(pub(super) Result<Option<ContextFact>, ContextRetry>);

impl ContextProvider for Scripted {
    fn id(&self) -> &'static str {
        "scripted"
    }

    fn resolve(&mut self, _: &ContextFolder) -> Result<Option<ContextFact>, ContextRetry> {
        self.0.clone()
    }

    fn watch(&self, _fact: &ContextFact) -> Vec<String> {
        Vec::new()
    }
}

/// A started host around one [`Fake`], with the channels to observe it.
pub(super) struct Rig {
    pub(super) host: Box<dyn ContextService>,
    pub(super) answers: Arc<Mutex<HashMap<String, ContextFact>>>,
    pub(super) unknown: Arc<Mutex<HashMap<String, Duration>>>,
    pub(super) calls: Receiver<String>,
    pub(super) sent: Receiver<ContextAnswer>,
    pub(super) gate: Option<Sender<()>>,
    pub(super) most_in_flight: Arc<AtomicUsize>,
    pub(super) alive: Receiver<()>,
    /// Held while a host that panics runs, and dropped after the host has stopped. Declared last.
    pub(super) _panics: Option<MutexGuard<'static, ()>>,
}

#[derive(Default)]
pub(super) struct Setup {
    pub(super) folders: Vec<&'static str>,
    pub(super) watches: Vec<(&'static str, String)>,
    pub(super) gated: bool,
    pub(super) panic_on: Option<&'static str>,
    /// The answer (counting from 1) at which the sink panics.
    pub(super) sink_panics_on: Option<usize>,
    pub(super) cfg: Option<HostConfig>,
}

impl Setup {
    /// Each folder `/f/<name>` answers `fact(<name>)`.
    pub(super) fn start(self) -> Rig {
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
    pub(super) fn call(&self) -> String {
        self.calls.recv_timeout(WAIT).expect("a resolve")
    }

    /// The next answer, without its folder.
    pub(super) fn answer(&self) -> (ContextKey, TerminalContext) {
        let answer = self.whole_answer();
        (answer.key, answer.ctx)
    }

    pub(super) fn whole_answer(&self) -> ContextAnswer {
        self.sent.recv_timeout(WAIT).expect("an answer")
    }

    /// Makes `/f/<to>` answer the fact of `/f/<from>`, as two folders of one repository do.
    pub(super) fn share_fact(&self, from: &str, to: &str) {
        self.answers
            .lock()
            .unwrap()
            .insert(format!("/f/{to}"), fact(from));
    }

    /// Makes the lookup of `/f/<name>` unknown with `after` left, or known again with `None`.
    pub(super) fn set_unknown(&self, name: &str, after: Option<Duration>) {
        let mut unknown = self.unknown.lock().unwrap();
        match after {
            Some(after) => unknown.insert(format!("/f/{name}"), after),
            None => unknown.remove(&format!("/f/{name}")),
        };
    }

    pub(super) fn no_call(&self) {
        assert_eq!(
            self.calls.recv_timeout(QUIET),
            Err(RecvTimeoutError::Timeout)
        );
    }

    /// Waits until every message sent before it has been handled: a probe in folder `/f/barrier`.
    pub(super) fn barrier(&self, id: u64) {
        self.host.locate(ContextKey::Probe(id), given("/f/barrier"));
        assert_eq!(self.call(), "/f/barrier");
        assert_eq!(
            self.answer(),
            (ContextKey::Probe(id), TerminalContext::default())
        );
    }
}

pub(super) fn fast_poll() -> HostConfig {
    HostConfig::new(Duration::from_millis(50), Duration::from_millis(200))
}

/// Moves `path`'s modification time to a time it never had.
pub(super) fn touch(path: &str, secs: u64) {
    let f = File::options().write(true).open(path).unwrap();
    f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
        .unwrap();
}

pub(super) fn temp_file(dir: &tempfile::TempDir, name: &str) -> String {
    let path = dir.path().join(name);
    File::create(&path).unwrap();
    path.to_str().unwrap().to_owned()
}

pub(super) const SOON: Duration = Duration::from_millis(50);
/// The probe deadline for a test that also needs a healthy answer: a gated stall times out at any deadline, and a
/// loaded machine must not make a good probe miss this one.
pub(super) const PROBE_DEADLINE: Duration = Duration::from_millis(250);

pub(super) fn provider(
    result: Result<Option<ContextFact>, ContextRetry>,
) -> Box<dyn ContextProvider> {
    Box::new(Scripted(result))
}

pub(super) fn retry(secs: u64) -> ContextRetry {
    ContextRetry {
        after: Duration::from_secs(secs),
    }
}

pub(super) fn quiet_sink() -> Arc<dyn ContextSink> {
    Arc::new(ChannelSink(unbounded().0))
}

/// A host around one [`Scripted`] provider, and the answers it sends.
pub(super) fn scripted_host(
    result: Result<Option<ContextFact>, ContextRetry>,
) -> (Host, Receiver<ContextAnswer>) {
    let (tx, rx) = unbounded();
    let sink = Arc::new(ChannelSink(tx));
    let host = Host::new(vec![provider(result)], sink, HostConfig::default());
    (host, rx)
}

/// Locates terminal 1 in each of `folders`, in order, in one drain.
pub(super) fn locate_in_one_drain(host: &mut Host, folders: &[&ContextFolder]) {
    let mut jobs = Vec::new();
    for &folder in folders {
        let locate = Msg::Locate(ContextKey::Terminal(term(1)), folder.clone());
        host.apply(locate, Instant::now(), &mut jobs);
    }
    host.resolve_all(jobs);
}

/// A host with one terminal located and resolved, its drain at `now`.
pub(super) fn host_with_located_terminal(cfg: HostConfig, now: Instant) -> Host {
    let mut host = Host::new(vec![provider(Ok(Some(fact("a"))))], quiet_sink(), cfg);
    let mut jobs = Vec::new();
    let locate = Msg::Locate(ContextKey::Terminal(term(1)), given("/f/a"));
    host.apply(locate, now, &mut jobs);
    host.apply(Msg::Refresh(term(1)), now, &mut jobs);
    host.resolve_all(jobs);
    host
}

/// A `tracing` writer that appends to a shared buffer.
#[derive(Clone, Default)]
pub(super) struct Captured(pub(super) Arc<Mutex<Vec<u8>>>);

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
pub(super) fn panic_logs() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What `f` logs on this thread, as text. `f` runs twice: first with no subscriber, so every callsite it
/// reaches has registered (under [`panic_logs`]) before the scoped subscriber exists, which then asks each
/// one afresh. `f` builds its own state, so it can run twice.
pub(super) fn logged(f: impl Fn()) -> String {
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
