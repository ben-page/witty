//! A fake context service: answers `locate` at once from a map (and
//! `refresh` from the same map, for the folder last located), and records
//! every call, so tests can wait for what the router asked. An unchanged
//! terminal answer is sent only when the folder changes.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use witty_core::{
    ContextAnswer, ContextFolder, ContextKey, ContextService, ContextSink, ContextSpawner,
    TerminalContext, TerminalId,
};

/// One call the router made on the context service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Call {
    /// `locate(key, folder)`, the folder by its logical path.
    Locate(ContextKey, String),
    /// `refresh(terminal)`.
    Refresh(TerminalId),
    /// `forget(terminal)`.
    Forget(TerminalId),
}

/// Every call a [`FakeContext`]'s service received, in order.
#[derive(Clone, Default)]
pub struct FakeLog(Arc<(Mutex<Vec<Call>>, Condvar)>);

impl FakeLog {
    fn push(&self, call: Call) {
        let (lock, cond) = &*self.0;
        lock.lock().expect("fake log").push(call);
        cond.notify_all();
    }

    /// The calls so far.
    pub fn calls(&self) -> Vec<Call> {
        self.0.0.lock().expect("fake log").clone()
    }

    /// Waits up to `timeout` until `pred` holds for the calls so far
    /// (checked first). Returns whether it did.
    pub fn wait_for(&self, pred: impl Fn(&[Call]) -> bool, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let (lock, cond) = &*self.0;
        let mut calls = lock.lock().expect("fake log");
        loop {
            if pred(&calls) {
                return true;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            calls = cond.wait_timeout(calls, left).expect("fake log wait").0;
        }
    }

    /// How many `locate(Terminal(_), cwd)` calls named `cwd`.
    pub fn locates_of(&self, cwd: &str) -> usize {
        self.calls()
            .iter()
            .filter(|c| matches!(c, Call::Locate(ContextKey::Terminal(_), p) if p == cwd))
            .count()
    }
}

/// The folder-to-context map a [`FakeContext`] answers from, shared with the
/// test so it can change answers while the server runs.
#[derive(Clone, Default)]
pub struct FakeMap(Arc<Mutex<HashMap<String, TerminalContext>>>);

impl FakeMap {
    /// Maps `cwd` to `ctx` from now on.
    pub fn insert(&self, cwd: &str, ctx: TerminalContext) {
        self.0.lock().expect("fake map").insert(cwd.to_owned(), ctx);
    }

    /// The answer for `key` in `folder`: the context mapped to its logical path (the default when unmapped).
    fn answer(&self, key: ContextKey, folder: ContextFolder) -> ContextAnswer {
        let map = self.0.lock().expect("fake map");
        let ctx = map.get(&folder.logical).cloned().unwrap_or_default();
        ContextAnswer { key, folder, ctx }
    }
}

/// Holds a [`FakeContext`]'s answers for terminals while closed, so a test
/// can have the router handle its own messages before a terminal's first
/// context. Open by default.
#[derive(Clone)]
pub struct FakeGate(Arc<Mutex<GateState>>);

struct GateState {
    open: bool,
    held: Vec<ContextAnswer>,
    sink: Option<Arc<dyn ContextSink>>,
}

impl FakeGate {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(GateState {
            open: true,
            held: Vec::new(),
            sink: None,
        })))
    }

    /// Holds answers for terminals from now on.
    pub fn close(&self) {
        self.0.lock().expect("fake gate").open = false;
    }

    /// Sends every held answer, in order, and stops holding.
    pub fn release(&self) {
        let (held, sink) = {
            let mut g = self.0.lock().expect("fake gate");
            g.open = true;
            (std::mem::take(&mut g.held), g.sink.clone())
        };
        if let Some(sink) = sink {
            for answer in held {
                sink.context(answer);
            }
        }
    }

    /// Sends a terminal's answer now, or holds it while closed.
    fn answer(&self, answer: ContextAnswer) {
        let sink = {
            let mut g = self.0.lock().expect("fake gate");
            if !g.open {
                g.held.push(answer);
                return;
            }
            g.sink.clone()
        };
        if let Some(sink) = sink {
            sink.context(answer);
        }
    }
}

/// A [`ContextSpawner`] whose service answers `locate` at once, through the
/// sink, with the context mapped to the folder (the default when unmapped),
/// and answers `refresh` likewise for the terminal's last located folder.
pub struct FakeContext {
    map: FakeMap,
    log: FakeLog,
    gate: FakeGate,
    /// Whether `locate` for a `Probe` key is answered (default `true`).
    pub answer_probes: bool,
    /// Whether a `Probe` key's answer waits at the gate as a terminal's does (default `false`: at once).
    pub gate_probes: bool,
}

impl FakeContext {
    /// A fake answering from `map`, and the log of its calls.
    pub fn new(map: HashMap<String, TerminalContext>) -> (Self, FakeLog) {
        let log = FakeLog::default();
        let fake = Self {
            map: FakeMap(Arc::new(Mutex::new(map))),
            log: log.clone(),
            gate: FakeGate::new(),
            answer_probes: true,
            gate_probes: false,
        };
        (fake, log)
    }

    /// The map this fake answers from, to change it while the server runs.
    pub fn map(&self) -> FakeMap {
        self.map.clone()
    }

    /// The gate for answers about terminals (open until closed).
    pub fn gate(&self) -> FakeGate {
        self.gate.clone()
    }
}

impl ContextSpawner for FakeContext {
    fn start(self: Box<Self>, sink: Arc<dyn ContextSink>) -> Box<dyn ContextService> {
        let Self {
            map,
            log,
            gate,
            answer_probes,
            gate_probes,
        } = *self;
        gate.0.lock().expect("fake gate").sink = Some(Arc::clone(&sink));
        Box::new(FakeService {
            map,
            log,
            gate,
            answer_probes,
            gate_probes,
            sink,
            located: Mutex::new(HashMap::new()),
        })
    }
}

struct FakeService {
    map: FakeMap,
    log: FakeLog,
    gate: FakeGate,
    answer_probes: bool,
    gate_probes: bool,
    sink: Arc<dyn ContextSink>,
    /// Each terminal's last answer, including one still held at the gate.
    located: Mutex<HashMap<TerminalId, ContextAnswer>>,
}

impl FakeService {
    fn answer_terminal(&self, terminal: TerminalId, folder: ContextFolder) {
        let answer = self.map.answer(ContextKey::Terminal(terminal), folder);
        let previous = self
            .located
            .lock()
            .expect("fake located")
            .insert(terminal, answer.clone());
        if previous.as_ref() != Some(&answer) {
            self.gate.answer(answer);
        }
    }
}

impl ContextService for FakeService {
    fn locate(&self, key: ContextKey, folder: ContextFolder) {
        self.log.push(Call::Locate(key, folder.logical.clone()));
        match key {
            ContextKey::Terminal(t) => self.answer_terminal(t, folder),
            ContextKey::Probe(_) if !self.answer_probes => {}
            ContextKey::Probe(_) if self.gate_probes => {
                self.gate.answer(self.map.answer(key, folder));
            }
            ContextKey::Probe(_) => self.sink.context(self.map.answer(key, folder)),
        }
    }

    fn refresh(&self, terminal: TerminalId) {
        self.log.push(Call::Refresh(terminal));
        let folder = self
            .located
            .lock()
            .expect("fake located")
            .get(&terminal)
            .map(|answer| answer.folder.clone());
        if let Some(folder) = folder {
            self.answer_terminal(terminal, folder);
        }
    }

    fn forget(&self, terminal: TerminalId) {
        self.log.push(Call::Forget(terminal));
        self.located.lock().expect("fake located").remove(&terminal);
    }
}
