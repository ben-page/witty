//! Helpers shared by the real-PTY integration tests and the scripted ones.
#![allow(clippy::expect_used, dead_code)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, unbounded};
use witty_core::TerminalId;
use witty_pty::PtySpawner;
use witty_term::TermEvent;
use witty_term::ports::{EmulatorSettings, SpawnSpec, TerminalIo, TerminalSink, TerminalSpawner};

pub const ID: u64 = 7;

/// One call a [`TestSink`] received, in the order they came.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Call {
    Damaged,
    Events(Vec<TermEvent>),
    Exited(Option<i32>),
}

pub struct TestSink {
    pub damaged: AtomicUsize,
    /// Every call, in order (the ordering contract's record).
    pub calls: Mutex<Vec<Call>>,
    /// When each damage signal arrived (the flood-paste progress trace).
    pub stamps: Mutex<Vec<Instant>>,
    pub exited_tx: Sender<Option<i32>>,
    pub events_tx: Sender<Vec<TermEvent>>,
}

impl TestSink {
    /// A sink plus the receivers for its exit and event notifications.
    pub fn new() -> (Arc<Self>, Receiver<Option<i32>>, Receiver<Vec<TermEvent>>) {
        let (exited_tx, exited) = unbounded();
        let (events_tx, events) = unbounded();
        let sink = Arc::new(Self {
            damaged: AtomicUsize::new(0),
            calls: Mutex::new(Vec::new()),
            stamps: Mutex::new(Vec::new()),
            exited_tx,
            events_tx,
        });
        (sink, exited, events)
    }

    /// The calls so far, in order.
    pub fn calls(&self) -> Vec<Call> {
        self.calls.lock().expect("calls").clone()
    }

    fn record(&self, call: Call) {
        self.calls.lock().expect("calls").push(call);
    }
}

impl TerminalSink for TestSink {
    fn damaged(&self, t: TerminalId) {
        assert_eq!(t.get(), ID);
        self.record(Call::Damaged);
        self.damaged.fetch_add(1, Ordering::SeqCst);
        self.stamps.lock().expect("stamps").push(Instant::now());
    }
    fn events(&self, _t: TerminalId, ev: Vec<TermEvent>) {
        assert!(!matches!(ev.as_slice(), []), "sink got empty events");
        self.record(Call::Events(ev.clone()));
        let _ = self.events_tx.send(ev);
    }
    fn exited(&self, _t: TerminalId, code: Option<i32>) {
        self.record(Call::Exited(code));
        let _ = self.exited_tx.send(code);
    }
}

pub struct Harness {
    pub io: Box<dyn TerminalIo>,
    pub sink: Arc<TestSink>,
    pub exited: Receiver<Option<i32>>,
    pub events: Receiver<Vec<TermEvent>>,
}

pub fn start(shell: &[&str]) -> Harness {
    start_sized(shell, 80, 24)
}

pub fn start_sized(shell: &[&str], cols: u16, rows: u16) -> Harness {
    start_spec(spec_sized(shell, cols, rows))
}

/// What [`start_sized`] spawns: `shell` at `cols` x `rows`, with 1000 lines of scrollback.
pub fn spec_sized(shell: &[&str], cols: u16, rows: u16) -> SpawnSpec {
    SpawnSpec {
        shell: shell.iter().map(|s| (*s).to_string()).collect(),
        cols,
        rows,
        emulator: EmulatorSettings {
            colors: None,
            scrollback: 1000,
            ..EmulatorSettings::default()
        },
        ..SpawnSpec::default()
    }
}

pub fn start_spec(spec: SpawnSpec) -> Harness {
    start_with(&PtySpawner, spec)
}

/// Spawns `spec` as terminal [`ID`] with `spawner`, reporting to a new [`TestSink`].
pub fn start_with(spawner: &dyn TerminalSpawner, spec: SpawnSpec) -> Harness {
    let (sink, exited, events) = TestSink::new();
    let io = spawner
        .spawn(TerminalId::from(ID), spec, sink.clone())
        .expect("spawn");
    Harness {
        io,
        sink,
        exited,
        events,
    }
}

pub fn screen(io: &dyn TerminalIo) -> String {
    io.shared().with(|s| s.viewport_text())
}

pub fn wait_until(what: &str, timeout: Duration, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if cond() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for {what}");
}
pub mod shell;
