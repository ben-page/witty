//! The host's unit tests: its configuration and file roots, then its step budget (#282).
//!
//! The budget's tests run on the host thread's own state with a clock the test moves: a monitor
//! step "takes" the milliseconds its input names, and no test sleeps. They live in the crate, not
//! in `tests/host.rs`, because the clock is not a public port (standards §1.1): only the host
//! thread's private `clock` field takes the fake.

use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, unbounded};
use witty_core::{
    AdapterId, AgentAdapter, AgentEvent, AgentInput, AgentMonitor, AgentOutput, AgentSink,
    ConsentState, ConsentStore, DetectContext, Detection, ForegroundProcess, MonitorContext,
    ProcessLookup, StoreError, TerminalId,
};

use super::terminal::MAX_STEPS;
use super::{
    AgentHostConfig, HostMessaging, HostMsg, HostThread, Registered, SLOW_STEP, normalise_roots,
};
use crate::service::AgentCmd;

mod messaging_orders;

#[test]
fn config_defaults_are_the_documented_intervals() {
    let cfg = AgentHostConfig::default();
    assert_eq!(cfg.poll_interval, Duration::from_millis(250));
    assert_eq!(cfg.tick_interval, Duration::from_secs(2));
    assert_eq!(cfg.hook_line_timeout, Duration::from_secs(2));
}

/// The slowest valid step measured: `replay/long_line_step`'s median (49.03 ms, release build), a
/// transcript line just under the parser's 16 MiB cap completed beside 8 MiB of short lines.
const SLOWEST_VALID_STEP: Duration = Duration::from_micros(49_031);

#[test]
fn the_slow_step_threshold_is_20_times_the_slowest_valid_step() {
    assert!(
        SLOW_STEP >= SLOWEST_VALID_STEP * 20,
        "{SLOW_STEP:?} < 20 × {SLOWEST_VALID_STEP:?}"
    );
    assert!(
        SLOW_STEP < SLOWEST_VALID_STEP * 20 + Duration::from_millis(1),
        "{SLOW_STEP:?} is more than 20 × {SLOWEST_VALID_STEP:?}, rounded up to the ms"
    );
}

#[test]
fn roots_are_normalised_once_and_a_relative_one_is_dropped() {
    let id = AdapterId::generic();
    let roots = normalise_roots(&id, vec!["/c/x/../projects/".into(), "projects".into()]);
    assert_eq!(&*roots, [PathBuf::from("/c/projects")]);
}

const MS: Duration = Duration::from_millis(1);
const SLICE: Duration = Duration::from_millis(250);
const SLOW: Duration = Duration::from_secs(1);

/// A clock that moves only when a step says it took time, and counts its reads.
#[derive(Clone)]
struct FakeClock {
    base: Instant,
    nanos: Arc<AtomicU64>,
    /// Time that passes right after the next read: whatever the host does after it took that long.
    jump: Arc<AtomicU64>,
    reads: Arc<AtomicUsize>,
}

impl FakeClock {
    fn new() -> Self {
        Self {
            base: Instant::now(),
            nanos: Arc::default(),
            jump: Arc::default(),
            reads: Arc::default(),
        }
    }

    fn now(&self) -> Instant {
        self.reads.fetch_add(1, Ordering::SeqCst);
        let now = self.base + Duration::from_nanos(self.nanos.load(Ordering::SeqCst));
        let jump = self.jump.swap(0, Ordering::SeqCst);
        self.nanos.fetch_add(jump, Ordering::SeqCst);
        now
    }

    fn advance(&self, d: Duration) {
        let n = u64::try_from(d.as_nanos()).unwrap();
        self.nanos.fetch_add(n, Ordering::SeqCst);
    }

    /// Whatever the host does after its next read of the clock takes `d`.
    fn jump_after_next_read(&self, d: Duration) {
        let n = u64::try_from(d.as_nanos()).unwrap();
        self.jump.store(n, Ordering::SeqCst);
    }

    fn reads(&self) -> usize {
        self.reads.load(Ordering::SeqCst)
    }
}

/// An input's script, `"<label> <ms>"`: the step takes `ms` and reports `label` as a title.
fn script(text: &str) -> Option<(String, u64)> {
    let (label, ms) = text.rsplit_once(' ')?;
    Some((label.to_owned(), ms.parse().ok()?))
}

/// Takes the time each scripted input (a hook's JSON or a missing read's path) names, and
/// reports its label as a title; the label `ask` also asks to read its own script again.
struct TimedMonitor {
    clock: FakeClock,
}

impl AgentMonitor for TimedMonitor {
    fn handle(&mut self, input: AgentInput) -> Vec<AgentOutput> {
        let text = match input {
            AgentInput::Hook { json, .. } => String::from_utf8(json).unwrap(),
            AgentInput::FileMissing { path } => path,
            _ => return Vec::new(),
        };
        let Some((label, ms)) = script(&text) else {
            return Vec::new();
        };
        self.clock.advance(Duration::from_millis(ms));
        if label == "ask" {
            // A monitor that keeps asking: the answer to this read is the same script.
            return vec![
                AgentOutput::Title(label),
                AgentOutput::Read {
                    path: text,
                    max_bytes: 0,
                },
            ];
        }
        vec![AgentOutput::Title(label)]
    }
}

/// Claims a terminal whose foreground is `scripted`; its monitor starts by asking to read the
/// scripts the test gave that terminal (no file roots: each read answers `FileMissing` at once,
/// with no I/O, and the monitor takes it as its next step). For a terminal in `slow_start`, the
/// host's acting on those first reads takes that many milliseconds: the clock jumps right after
/// the host reads it as the drive begins, before any input reaches the monitor.
struct Timed {
    clock: FakeClock,
    first: HashMap<TerminalId, Vec<&'static str>>,
    slow_start: HashMap<TerminalId, u64>,
}

impl AgentAdapter for Timed {
    fn id(&self) -> AdapterId {
        AdapterId::new("timed").unwrap()
    }
    fn display_name(&self) -> String {
        "Timed".into()
    }
    fn detect(&self, cx: &DetectContext) -> Detection {
        match &cx.foreground {
            Some(p) if p.name == "scripted" => Detection::ByProcess,
            _ => Detection::No,
        }
    }
    fn monitor(&self, cx: MonitorContext) -> (Box<dyn AgentMonitor>, Vec<AgentOutput>) {
        let first = self
            .first
            .get(&cx.terminal)
            .into_iter()
            .flatten()
            .map(|s| AgentOutput::Read {
                path: (*s).to_owned(),
                max_bytes: 0,
            })
            .collect();
        if let Some(ms) = self.slow_start.get(&cx.terminal) {
            self.clock.jump_after_next_read(Duration::from_millis(*ms));
        }
        let m = TimedMonitor {
            clock: self.clock.clone(),
        };
        (Box::new(m), first)
    }
}

struct Scripted;

impl ProcessLookup for Scripted {
    fn foreground(&self, pid: u32) -> Option<ForegroundProcess> {
        Some(ForegroundProcess {
            pid,
            name: "scripted".into(),
            argv: vec!["scripted".into()],
            start_ticks: 1,
            ..ForegroundProcess::default()
        })
    }
}

const LOCK: &str = "/agent/presence/2e234a7e-d151-4fd3-a06c-1939b37b175c.lock";

struct Presence;

impl ProcessLookup for Presence {
    fn foreground(&self, pid: u32) -> Option<ForegroundProcess> {
        Scripted.foreground(pid)
    }

    fn open_files(&self, pid: u32, dirs: &[String]) -> Vec<String> {
        assert_eq!(pid, 4242);
        assert_eq!(dirs, ["/agent/presence"]);
        vec![LOCK.into()]
    }
}

struct PresenceAdapter(&'static str, Vec<String>);

impl AgentAdapter for PresenceAdapter {
    fn id(&self) -> AdapterId {
        AdapterId::new(self.0).unwrap()
    }
    fn display_name(&self) -> String {
        self.0.into()
    }
    fn file_roots(&self) -> Vec<String> {
        vec![format!("/{}", self.0)]
    }
    fn open_file_dirs(&self) -> Vec<String> {
        self.1.clone()
    }
    fn detect(&self, cx: &DetectContext) -> Detection {
        match &cx.foreground {
            Some(p) if self.0 == "agent" && p.open_files == [LOCK] => Detection::ByProcess,
            _ => Detection::No,
        }
    }
    fn monitor(&self, _: MonitorContext) -> (Box<dyn AgentMonitor>, Vec<AgentOutput>) {
        (
            Box::new(TimedMonitor {
                clock: FakeClock::new(),
            }),
            Vec::new(),
        )
    }
}

fn presence_host(dirs: &[&str]) -> HostThread {
    let requested = dirs.iter().map(|d| (*d).to_owned()).collect();
    let adapters = [
        PresenceAdapter("agent", requested),
        PresenceAdapter("other", Vec::new()),
    ];
    HostThread::new(
        adapters
            .into_iter()
            .map(|a| Registered::read(Arc::new(a)).unwrap())
            .collect(),
        Box::new(NoStore),
        Arc::new(ChanSink(unbounded().0)),
        Box::new(Presence),
        AgentHostConfig::default(),
        HostMessaging::off(),
        Arc::default(),
    )
}

#[test]
fn open_file_dirs_outside_the_roots_are_ignored() {
    // With nothing allowed, even an empty lookup would fail Presence's assertion.
    let h = presence_host(&["/other", "/agent/../secret", "/agent-evil", "presence"]);
    assert_eq!(h.sample(4242).unwrap().open_files, Vec::<String>::new());
}

#[test]
fn sampled_process_carries_the_open_files_an_adapter_names() {
    let mut h = presence_host(&["/agent/tmp/../presence/", "/other"]);
    start(&mut h, 1);
    assert!(has_monitor(&h, 1));
}

/// A second instance of the same program owns the pid by the time we see its files.
struct ReusedPid {
    start_ticks: std::cell::Cell<u64>,
    files: Vec<String>,
}

impl ProcessLookup for ReusedPid {
    fn foreground(&self, pid: u32) -> Option<ForegroundProcess> {
        if self.files.is_empty() {
            assert_eq!(
                self.start_ticks.get(),
                1,
                "unexpected second identity lookup"
            );
        }
        Some(ForegroundProcess {
            start_ticks: self.start_ticks.get(),
            ..Scripted.foreground(pid)?
        })
    }

    fn open_files(&self, _: u32, _: &[String]) -> Vec<String> {
        self.start_ticks.set(2);
        self.files.clone()
    }
}

#[test]
fn open_files_from_a_reused_pid_discard_the_sample() {
    let mut h = presence_host(&["/agent/presence"]);
    h.processes = Box::new(ReusedPid {
        start_ticks: 1.into(),
        files: vec![LOCK.into()],
    });
    assert_eq!(h.sample(4242), None);
}

#[test]
fn empty_open_files_need_no_second_identity_lookup() {
    let mut h = presence_host(&["/agent/presence"]);
    h.processes = Box::new(ReusedPid {
        start_ticks: 1.into(),
        files: Vec::new(),
    });
    assert_eq!(h.sample(4242).unwrap().start_ticks, 1);
}

struct NoStore;

impl ConsentStore for NoStore {
    fn load(&self) -> Result<Vec<(AdapterId, ConsentState)>, StoreError> {
        Ok(Vec::new())
    }
    fn save(&self, _: &[(AdapterId, ConsentState)]) -> Result<(), StoreError> {
        Ok(())
    }
}

struct ChanSink(crossbeam_channel::Sender<AgentEvent>);

impl AgentSink for ChanSink {
    fn event(&self, ev: AgentEvent) {
        let _ = self.0.send(ev);
    }
}

fn t(n: u64) -> TerminalId {
    TerminalId::from(n)
}

/// A host thread (not started) whose terminals' monitors start with `first`'s scripts, on a fake
/// clock, with a 250 ms slice and a 1 s slow-step threshold.
fn host(first: &[(u64, &[&'static str])]) -> (HostThread, Receiver<AgentEvent>, FakeClock) {
    host_with(first, &[])
}

/// [`host`], with the first act of each terminal in `slow_start` taking that many milliseconds.
fn host_with(
    first: &[(u64, &[&'static str])],
    slow_start: &[(u64, u64)],
) -> (HostThread, Receiver<AgentEvent>, FakeClock) {
    let clock = FakeClock::new();
    let timed = Timed {
        clock: clock.clone(),
        first: first.iter().map(|(n, s)| (t(*n), s.to_vec())).collect(),
        slow_start: slow_start.iter().map(|(n, ms)| (t(*n), *ms)).collect(),
    };
    let adapters = vec![Registered::read(Arc::new(timed)).unwrap()];
    let (tx, rx) = unbounded();
    let cfg = AgentHostConfig::new(SLICE, Duration::from_secs(2), Duration::from_secs(2));
    let mut h = HostThread::new(
        adapters,
        Box::new(NoStore),
        Arc::new(ChanSink(tx)),
        Box::new(Scripted),
        cfg,
        HostMessaging::off(),
        Arc::default(),
    );
    let c = clock.clone();
    h.clock = Box::new(move || c.now());
    h.budget.slow_step = SLOW;
    assert_eq!(h.budget.slice, SLICE, "the slice is the poll interval");
    (h, rx, clock)
}

/// Starts terminal `n` with `scripted` in its foreground: its monitor starts.
fn start(h: &mut HostThread, n: u64) {
    h.on_cmd(AgentCmd::TerminalStarted {
        terminal: t(n),
        cwd: None,
        profile_adapter: None,
    });
    h.on_cmd(AgentCmd::Foreground {
        terminal: t(n),
        pid: Some(4242),
        shell: false,
    });
}

fn hook(h: &mut HostThread, n: u64, script: &str) {
    h.on_hook(t(n), None, None, script.as_bytes().to_vec());
}

/// The titles and ends sent so far, as `"<terminal>:<title>"` and `"<terminal>:ended"`.
fn seen(rx: &Receiver<AgentEvent>) -> Vec<String> {
    rx.try_iter()
        .filter_map(|ev| match ev {
            AgentEvent::Title { terminal, title } => Some(format!("{}:{title}", terminal.get())),
            AgentEvent::Ended { terminal } => Some(format!("{}:ended", terminal.get())),
            _ => None,
        })
        .collect()
}

fn has_monitor(h: &HostThread, n: u64) -> bool {
    h.terminals.get(&t(n)).is_some_and(|t| t.agent.is_some())
}

/// Runs waiting terminals' slices until none is left (at most `n` slices).
fn drain(h: &mut HostThread, n: usize) {
    for _ in 0..n {
        if h.deferred.is_empty() {
            return;
        }
        h.resume_next();
    }
    assert!(h.deferred.is_empty(), "work still waiting after {n} slices");
}

/// Makes every log site keep asking which subscriber is current. Call it before a capture.
///
/// `tracing` decides once per log site whether anyone listens. While at most one subscriber is registered it asks the
/// current thread's only, so a site first reached by a test that captures nothing would be off for every later
/// capture. Two kept registered for good make it ask them all.
pub(super) fn keep_log_sites_asking() {
    static KEPT: std::sync::OnceLock<[tracing::Dispatch; 2]> = std::sync::OnceLock::new();
    KEPT.get_or_init(|| {
        let sink = || {
            tracing::Dispatch::new(
                tracing_subscriber::fmt()
                    .with_max_level(tracing::Level::DEBUG)
                    .with_writer(io::sink)
                    .finish(),
            )
        };
        [sink(), sink()]
    });
}

/// What was logged at `warn` or above while `f` ran on this thread.
fn warnings(f: impl FnOnce()) -> String {
    #[derive(Clone, Default)]
    struct Buf(Arc<Mutex<Vec<u8>>>);
    impl io::Write for Buf {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    keep_log_sites_asking();
    let buf = Buf::default();
    let sink = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::WARN)
        .with_ansi(false)
        .with_writer(move || sink.clone())
        .finish();
    tracing::subscriber::with_default(subscriber, f);
    let log = buf.0.lock().unwrap().clone();
    String::from_utf8(log).unwrap()
}

/// A step over the slow-step threshold is reported once, and its monitor runs on: nothing ends
/// a monitor for taking long, and the other terminal is not touched.
#[test]
fn a_slow_step_is_reported_and_its_terminal_keeps_running() {
    let (mut h, rx, _clock) = host(&[]);
    start(&mut h, 1);
    start(&mut h, 2);
    let log = warnings(|| {
        hook(&mut h, 1, "slow 1001");
        hook(&mut h, 2, "fine 999");
    });
    assert_eq!(seen(&rx), ["1:slow", "2:fine"]);
    assert_eq!(
        log.matches("WARN").count(),
        1,
        "one report, for the slow step: {log}"
    );
    assert!(
        log.contains("terminal=1") && log.contains("took_ms=1001"),
        "the report names its terminal and how long the step took: {log}"
    );
    assert!(has_monitor(&h, 1), "the slow step's monitor runs on");
    assert!(has_monitor(&h, 2), "the other terminal's monitor runs on");
    hook(&mut h, 1, "late 1");
    hook(&mut h, 2, "again 1");
    assert_eq!(seen(&rx), ["1:late", "2:again"]);
}

/// The new monitor's first step is the host acting on its first outputs (the reads it asks for
/// as it starts): a slow one is reported, uses the slice, and the monitor goes on to its inputs
/// once the other terminals' work has run.
#[test]
fn the_slow_first_step_of_a_new_monitor_is_reported_and_runs_on() {
    let (mut h, rx, _clock) = host_with(&[(1, &["next 1"])], &[(1, 1500)]);
    let log = warnings(|| start(&mut h, 1));
    assert_eq!(log.matches("WARN").count(), 1, "{log}");
    assert!(log.contains("took_ms=1500"), "{log}");
    assert_eq!(seen(&rx), Vec::<String>::new());
    assert_eq!(h.deferred, [t(1)], "the slow first step used the slice");
    start(&mut h, 2);
    hook(&mut h, 2, "fine 1");
    assert_eq!(seen(&rx), ["2:fine"]);
    drain(&mut h, 2);
    assert_eq!(seen(&rx), ["1:next"]);
    assert!(has_monitor(&h, 1));
}

#[test]
fn a_drive_over_its_slice_yields_to_other_terminals() {
    let (mut h, rx, _clock) = host(&[(1, &["a 100", "b 100", "c 100", "d 100", "e 100"])]);
    start(&mut h, 1);
    // a, b and c use the slice: d and e wait.
    assert_eq!(seen(&rx), ["1:a", "1:b", "1:c"]);
    assert_eq!(h.deferred, [t(1)]);
    // The other terminal's work runs first.
    start(&mut h, 2);
    hook(&mut h, 2, "x 1");
    assert_eq!(seen(&rx), ["2:x"]);
    drain(&mut h, 4);
    assert_eq!(seen(&rx), ["1:d", "1:e"]);
    assert!(has_monitor(&h, 1), "a used slice ends nothing");
}

/// `MAX_STEPS` counts across a terminal's slices: a monitor that keeps asking, slowly enough to
/// use a slice every few steps, is still cut off at the cap, and its monitor runs on.
#[test]
fn the_step_cap_counts_across_slices() {
    let (mut h, rx, _clock) = host(&[(1, &["ask 100"])]);
    start(&mut h, 1);
    assert_eq!(h.deferred, [t(1)], "the chain used its first slice");
    // 4096 steps of 100 ms are about 1366 slices of 250 ms: past them, nothing may wait.
    drain(&mut h, 2000);
    let steps = seen(&rx).iter().filter(|s| *s == "1:ask").count();
    assert_eq!(steps, MAX_STEPS, "the chain stops at the cap");
    assert!(has_monitor(&h, 1), "the cap drops inputs, not the monitor");
}

#[test]
fn a_deferred_terminal_keeps_its_inputs_in_order() {
    let (mut h, rx, _clock) = host(&[(1, &["a 300", "b 1", "c 1"])]);
    start(&mut h, 1);
    assert_eq!(seen(&rx), ["1:a"]);
    // A hook and a tick for the waiting terminal queue behind its inputs: nothing runs yet.
    hook(&mut h, 1, "h1 1");
    h.tick();
    hook(&mut h, 1, "h2 1");
    assert_eq!(seen(&rx), Vec::<String>::new());
    assert_eq!(h.deferred, [t(1)], "the terminal waits once");
    drain(&mut h, 4);
    assert_eq!(seen(&rx), ["1:b", "1:c", "1:h1", "1:h2"]);
}

#[test]
fn a_waiting_terminal_takes_one_slice_at_a_time_in_turn() {
    let five = &["a 200", "b 200", "c 200", "d 200", "e 200"][..];
    let (mut h, rx, _clock) = host(&[(1, five), (2, five)]);
    start(&mut h, 1);
    start(&mut h, 2);
    assert_eq!(seen(&rx), ["1:a", "1:b", "2:a", "2:b"]);
    assert_eq!(h.deferred, [t(1), t(2)]);
    h.resume_next();
    h.resume_next();
    assert_eq!(seen(&rx), ["1:c", "1:d", "2:c", "2:d"]);
    drain(&mut h, 2);
    assert_eq!(seen(&rx), ["1:e", "2:e"]);
}

#[test]
fn a_clock_that_does_not_advance_neither_defers_nor_ends() {
    let (mut h, rx, clock) = host(&[(1, &["a 0", "b 0", "c 0", "d 0"])]);
    start(&mut h, 1);
    hook(&mut h, 1, "e 0");
    assert_eq!(seen(&rx), ["1:a", "1:b", "1:c", "1:d", "1:e"]);
    assert!(h.deferred.is_empty(), "nothing waits");
    assert!(has_monitor(&h, 1), "nothing ends");
    // Nothing spins: the monitor's start read the clock once, then once after its first outputs
    // and once per step (four reads answered). The unchanged foreground needs no
    // input, so the hook alone gives one drive and one step.
    assert_eq!(clock.reads(), (2 + 4) + (1 + 1));
}

/// The host loop runs waiting inputs as soon as it is free, not at the next poll or tick.
#[test]
fn the_host_loop_runs_waiting_inputs_without_waiting_for_a_tick() {
    let (mut h, rx, _clock) = host(&[(1, &["a 200", "b 200", "c 200", "d 200", "e 200"])]);
    let hour = Duration::from_secs(3600);
    h.cfg = AgentHostConfig::new(hour, hour, hour);
    let (tx, msgs) = unbounded();
    let thread = std::thread::spawn(move || h.run(&msgs));
    tx.send(HostMsg::Cmd(AgentCmd::TerminalStarted {
        terminal: t(1),
        cwd: None,
        profile_adapter: None,
    }))
    .unwrap();
    tx.send(HostMsg::Cmd(AgentCmd::Foreground {
        terminal: t(1),
        pid: Some(4242),
        shell: false,
    }))
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut titles = Vec::new();
    while titles.len() < 5 {
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(AgentEvent::Title { title, .. }) => titles.push(title),
            Ok(_) => {}
            Err(_) => break,
        }
    }
    assert_eq!(titles, ["a", "b", "c", "d", "e"]);
    tx.send(HostMsg::Stop).unwrap();
    thread.join().unwrap();
}

/// Sends terminal 2 the hook `w 1` when terminal 2 reports the title `x`: a message that arrives
/// while the host is taking the ones already there.
struct SendsW {
    inner: Arc<dyn AgentSink>,
    tx: crossbeam_channel::Sender<HostMsg>,
}

impl AgentSink for SendsW {
    fn event(&self, ev: AgentEvent) {
        if matches!(&ev, AgentEvent::Title { terminal, title } if *terminal == t(2) && title == "x")
        {
            self.tx
                .send(HostMsg::Hook {
                    terminal: t(2),
                    adapter: None,
                    process: None,
                    json: b"w 1".to_vec(),
                })
                .unwrap();
        }
        self.inner.event(ev);
    }
}

/// Before a waiting terminal's next slice, the messages that had already arrived run: its inputs
/// wait behind the other terminals' work, not one message per slice. One that arrives meanwhile
/// waits for the next turn, so a stream of them cannot keep the waiting terminal from its slice.
#[test]
fn messages_that_arrived_run_before_a_waiting_terminals_next_slice() {
    let (mut h, rx, _clock) = host(&[(1, &["a 200", "b 200", "c 200", "d 200", "e 200"])]);
    let hour = Duration::from_secs(3600);
    h.cfg = AgentHostConfig::new(hour, hour, hour);
    let (tx, msgs) = unbounded();
    h.sink = Arc::new(SendsW {
        inner: Arc::clone(&h.sink),
        tx: tx.clone(),
    });
    // All sent before the loop starts: when terminal 1's first drive uses its slice, terminal 2's
    // start and three hooks have arrived.
    for n in [1, 2] {
        tx.send(HostMsg::Cmd(AgentCmd::TerminalStarted {
            terminal: t(n),
            cwd: None,
            profile_adapter: None,
        }))
        .unwrap();
        tx.send(HostMsg::Cmd(AgentCmd::Foreground {
            terminal: t(n),
            pid: Some(4242),
            shell: false,
        }))
        .unwrap();
    }
    for x in ["x 1", "y 1", "z 1"] {
        tx.send(HostMsg::Hook {
            terminal: t(2),
            adapter: None,
            process: None,
            json: x.as_bytes().to_vec(),
        })
        .unwrap();
    }
    let thread = std::thread::spawn(move || h.run(&msgs));
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut titles = Vec::new();
    while titles.len() < 9 {
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(AgentEvent::Title { terminal, title }) => {
                titles.push(format!("{}:{title}", terminal.get()));
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    tx.send(HostMsg::Stop).unwrap();
    thread.join().unwrap();
    assert_eq!(
        titles,
        [
            "1:a", "1:b", "2:x", "2:y", "2:z", "1:c", "1:d", "2:w", "1:e"
        ]
    );
}

/// The budget's slice is the poll interval by default, raised to the host's shortest interval.
#[test]
fn the_slice_is_the_poll_interval() {
    let cfg = AgentHostConfig::new(Duration::ZERO, MS, MS);
    let (tx, _rx) = unbounded();
    let h = HostThread::new(
        Vec::new(),
        Box::new(NoStore),
        Arc::new(ChanSink(tx)),
        Box::new(Scripted),
        cfg,
        HostMessaging::off(),
        Arc::default(),
    );
    assert_eq!(h.budget.slice, MS);
}

/// Prompts with helpers behind them, each child the leader of its own job, on a system whose groups are counted when
/// read.
#[derive(Clone, Default)]
struct Prompts(Arc<AtomicUsize>);

impl ProcessLookup for Prompts {
    fn foreground(&self, pid: u32) -> Option<ForegroundProcess> {
        Scripted.foreground(pid).map(|p| ForegroundProcess {
            name: "helper".into(),
            argv: vec!["helper".into()],
            ..p
        })
    }
    fn groups(&self) -> HashMap<u32, Vec<u32>> {
        self.0.fetch_add(1, Ordering::Relaxed);
        HashMap::new()
    }
    fn children(&self, pid: u32) -> Vec<u32> {
        vec![pid + 1, pid + 2, pid + 3]
    }
}

/// Reading every process group takes milliseconds: one tick reads them once, however many shells have children not
/// looked at enough, and not at all when none has.
#[test]
fn a_tick_reads_the_process_groups_once() {
    let (mut h, _rx, _) = host(&[]);
    let prompts = Prompts::default();
    h.processes = Box::new(prompts.clone());
    for n in 1..=3 {
        h.on_cmd(AgentCmd::TerminalStarted {
            terminal: t(n),
            cwd: None,
            profile_adapter: None,
        });
        h.on_cmd(AgentCmd::Foreground {
            terminal: t(n),
            pid: u32::try_from(n * 100).ok(),
            shell: true,
        });
    }
    let reads: Vec<usize> = std::iter::repeat_with(|| {
        prompts.0.store(0, Ordering::Relaxed);
        h.tick();
        prompts.0.load(Ordering::Relaxed)
    })
    .take(3)
    .collect();
    // A child's first look is when its shell comes to the front, and it has three.
    assert_eq!(reads, [1, 1, 0]);
}

#[test]
fn the_host_meets_the_agent_service_contract() {
    use crate::conformance::{ExpectedService, agent_service_conformance, request};
    use crate::{AgentHost, CLAUDE_CODE_ID, ClaudeCodeAdapter, ClaudeConfig};

    let dir = tempfile::tempdir().unwrap();
    let adapter = ClaudeCodeAdapter::new(ClaudeConfig {
        config_dir: dir.path().join("config"),
        hook_command: vec!["/test/witty-server".into(), "hook".into()],
    });
    let icon = adapter.icon();
    let plan = adapter.launch_plan(&request()).expect("hook settings");
    let (tx, events) = unbounded();
    let service = AgentHost::start(
        vec![Arc::new(adapter)],
        Box::new(NoStore),
        None,
        Arc::new(ChanSink(tx)),
        Box::new(Scripted),
        AgentHostConfig::default(),
        HostMessaging::off(),
    )
    .unwrap();
    let expected = ExpectedService {
        plan: Some(plan),
        resume: Some(vec!["claude".into(), "--resume=s-42".into()]),
        restart: Some(vec!["claude".into(), "--resume=s-42".into()]),
        hooks: true,
        control: true,
        ..ExpectedService::default()
    };
    agent_service_conformance(&*service, dir.path(), &expected);
    assert!(matches!(
        events.recv_timeout(Duration::from_secs(5)).unwrap(),
        AgentEvent::Messaging { on: false, .. }
    ));
    assert_eq!(
        events.recv_timeout(Duration::from_secs(5)).unwrap(),
        AgentEvent::Detected {
            terminal: request().terminal,
            adapter: AdapterId::new(CLAUDE_CODE_ID).unwrap(),
            name: "Claude Code".into(),
            icon,
        }
    );
}

#[test]
fn service_conformance_runs_for_codex() {
    use crate::conformance::{ExpectedService, agent_service_conformance, request_for};
    use crate::{AgentHost, CodexAdapter};

    let dir = tempfile::tempdir().unwrap();
    let (tx, _events) = unbounded();
    let service = AgentHost::start(
        vec![Arc::new(CodexAdapter::new(Some(dir.path().to_owned())))],
        Box::new(NoStore),
        None,
        Arc::new(ChanSink(tx)),
        Box::new(Scripted),
        AgentHostConfig::default(),
        HostMessaging::off(),
    )
    .unwrap();
    let expected = ExpectedService {
        adapter: AdapterId::new("codex").unwrap(),
        argv: vec!["codex".into()],
        // Its sessions have another form.
        restart: Some(vec!["codex".into()]),
        hooks: true,
        control: true,
        ..ExpectedService::default()
    };
    assert_eq!(request_for(&expected).argv, ["codex"]);
    let sent = agent_service_conformance(&*service, dir.path(), &expected);
    assert!(
        sent.iter()
            .any(|cmd| matches!(cmd, AgentCmd::StatusApp { app, .. } if app == "codex"))
    );
}

#[test]
fn a_matched_process_can_open_and_change_its_lock_after_detection() {
    struct LateLock(Arc<AtomicUsize>);
    impl ProcessLookup for LateLock {
        fn foreground(&self, pid: u32) -> Option<ForegroundProcess> {
            Some(ForegroundProcess {
                name: "agy".into(),
                argv: vec!["agy".into()],
                ..Scripted.foreground(pid)?
            })
        }

        fn open_files(&self, _: u32, dirs: &[String]) -> Vec<String> {
            let turn = self.0.load(Ordering::Relaxed);
            if turn == 0 {
                return vec![];
            }
            vec![format!(
                "{}/cccc0004-cccc-4ccc-8ccc-{turn:012}.lock",
                dirs[0]
            )]
        }
    }
    let turn = Arc::new(AtomicUsize::new(0));
    let adapter = crate::AntigravityAdapter::new(Some("/gemini".into()), vec![]);
    let id = adapter.id();
    let (tx, rx) = unbounded();
    let mut h = HostThread::new(
        vec![Registered::read(Arc::new(adapter)).unwrap()],
        Box::new(NoStore),
        Arc::new(ChanSink(tx)),
        Box::new(LateLock(turn.clone())),
        AgentHostConfig::default(),
        HostMessaging::off(),
        Arc::default(),
    );
    start(&mut h, 1);
    assert!(has_monitor(&h, 1));
    for n in [1, 2] {
        turn.store(n, Ordering::Relaxed);
        h.tick();
        assert!(rx.try_iter().any(|e| matches!(e,AgentEvent::Session{session,..} if session.as_str().ends_with(&format!("{n:012}")))));
    }

    // A switch immediately followed by a tool call must not lose the command
    // while waiting for the next tick.
    let event = |n, event: &str| {
        let session = format!("cccc0004-cccc-4ccc-8ccc-{n:012}");
        serde_json::json!({"hookEventName":event,"conversationId":session,"rootConversationId":session,
            "toolCall":{"name":"run_command","id":"a","args":{"CommandLine":"pwd"}}}).to_string().into_bytes()
    };
    h.on_hook(t(1), Some(&id), None, event(2, "SessionStart"));
    turn.store(3, Ordering::Relaxed);
    h.on_hook(t(1), Some(&id), None, event(3, "SessionStart"));
    h.on_hook(t(1), Some(&id), None, event(3, "PreToolUse"));
    assert!(
        rx.try_iter()
            .any(|e| matches!(e, AgentEvent::Activity { .. }))
    );
}

#[test]
fn codex_after_a_shell_resets_only_when_the_next_monitor_starts() {
    let (mut h, rx, _) = host(&[]);
    h.adapters = vec![Registered::read(Arc::new(crate::CodexAdapter::new(None))).unwrap()];
    let terminal = t(1);
    h.on_cmd(AgentCmd::TerminalStarted {
        terminal,
        cwd: None,
        profile_adapter: None,
    });
    for pid in [Some(42), None, Some(43)] {
        h.terminals.get_mut(&terminal).unwrap().foreground = pid.map(|pid| ForegroundProcess {
            pid,
            name: "codex".into(),
            argv: vec!["codex".into()],
            ..Default::default()
        });
        h.detect(terminal, true);
    }
    let events: Vec<_> = rx.try_iter().collect();
    assert!(
        matches!(
            events.as_slice(),
            [
                AgentEvent::Detected { .. },
                AgentEvent::Ended { .. },
                AgentEvent::ActivityReset { .. },
                AgentEvent::Detected { .. }
            ]
        ),
        "{events:?}"
    );
}
