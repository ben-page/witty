use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, unbounded};
use witty_agents::{
    AgentCmd, AgentHost, AgentHostConfig, AgentService, ClaudeCodeAdapter, ClaudeConfig,
    GenericAdapter, HostMessaging,
};
use witty_core::TerminalId;
use witty_core::{
    ActivityEvent, AdapterId, AgentAdapter, ConsentChoiceCore, ForegroundProcess, ProcessClock,
    ProcessLookup,
};
use witty_core::{
    AgentEvent, AgentSink, ConsentState, ConsentStore, MessagingAnswer, MessagingAnswers,
    MessagingStore, ServerEntry, StoreError,
};

/// Generous: the machine running the suite is often heavily loaded.
pub(crate) const WAIT: Duration = Duration::from_secs(15);
pub(crate) const BASH: &str = include_str!("../fixtures/claude/bash.jsonl");
pub(crate) const HOOK_COMMAND: [&str; 2] = ["/opt/witty/witty-server", "hook"];

pub(crate) fn bash_line(n: usize) -> String {
    format!("{}\n", BASH.lines().nth(n).unwrap())
}

pub(crate) struct ChanSink(pub(crate) Sender<AgentEvent>);

impl AgentSink for ChanSink {
    fn event(&self, ev: AgentEvent) {
        let _ = self.0.send(ev);
    }
}

#[derive(Clone, Default)]
pub(crate) struct MemStore(pub(crate) Arc<Mutex<Vec<(AdapterId, ConsentState)>>>);

impl MemStore {
    pub(crate) fn items(&self) -> Vec<(AdapterId, ConsentState)> {
        self.0.lock().unwrap().clone()
    }
}

/// The answers about messages in memory. The first `fails` saves fail, and the first `unread` loads.
#[derive(Clone, Default)]
pub(crate) struct MemAnswers {
    kept: Arc<Mutex<MessagingAnswers>>,
    fails: Arc<Mutex<u32>>,
    unread: Arc<Mutex<u32>>,
}

/// The hook command of a server at `/opt/witty`.
pub(crate) fn hook_command() -> Vec<String> {
    vec!["/opt/witty/witty-server".into(), "hook".into()]
}

/// An answer about messages for `adapter`, which was set up by `/opt/witty/witty-server` if it is a yes.
pub(crate) fn answer(adapter: &str, state: ConsentState) -> MessagingAnswer {
    let command = ["/opt/witty/witty-server", "mcp", adapter].map(str::to_owned);
    MessagingAnswer {
        state: Some(state),
        set_up: (state == ConsentState::Added).then(|| ServerEntry {
            command: command.to_vec(),
            runtime_dir: None,
        }),
        ..MessagingAnswer::new(AdapterId::new(adapter).unwrap())
    }
}

impl MemAnswers {
    pub(crate) fn with(items: &[(&str, ConsentState)]) -> Self {
        let new = Self::default();
        new.kept.lock().unwrap().items = items.iter().map(|(id, s)| answer(id, *s)).collect();
        new
    }

    pub(crate) fn fail(&self, saves: u32) {
        *self.fails.lock().unwrap() = saves;
    }

    pub(crate) fn fail_to_load(&self, loads: u32) {
        *self.unread.lock().unwrap() = loads;
    }

    pub(crate) fn items(&self) -> Vec<MessagingAnswer> {
        self.kept().items
    }

    /// What is stored.
    pub(crate) fn kept(&self) -> MessagingAnswers {
        self.kept.lock().unwrap().clone()
    }

    pub(crate) fn put(&self, answers: MessagingAnswers) {
        *self.kept.lock().unwrap() = answers;
    }

    pub(crate) fn state(&self, adapter: &str) -> Option<ConsentState> {
        let items = self.items();
        let found = items.iter().find(|a| a.adapter.as_str() == adapter);
        found.and_then(|a| a.state)
    }
}

impl MessagingStore for MemAnswers {
    fn load(&self) -> Result<MessagingAnswers, StoreError> {
        let mut unread = self.unread.lock().unwrap();
        if *unread > 0 {
            *unread -= 1;
            return Err(StoreError::Corrupt("the disk is slow".into()));
        }
        Ok(self.kept())
    }
    fn save(&self, answers: &MessagingAnswers) -> Result<(), StoreError> {
        let mut fails = self.fails.lock().unwrap();
        if *fails > 0 {
            *fails -= 1;
            return Err(StoreError::Corrupt("the disk is full".into()));
        }
        self.put(answers.clone());
        Ok(())
    }
}

impl ConsentStore for MemStore {
    fn load(&self) -> Result<Vec<(AdapterId, ConsentState)>, StoreError> {
        Ok(self.items())
    }
    fn save(&self, items: &[(AdapterId, ConsentState)]) -> Result<(), StoreError> {
        *self.0.lock().unwrap() = items.to_vec();
        Ok(())
    }
}

/// What a [`FakeProcs`] was asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lookup {
    /// [`ProcessLookup::foreground`] of a process.
    Process(u32),
    /// [`ProcessLookup::children`] of a process.
    Children(u32),
}

/// The processes the host sees, the members a group leader has besides itself, and each process's
/// children; a test may rename one (an `exec`), add a member or a child, or end one. Every lookup
/// of a process or of children is counted, and reported for a test to wait on.
#[derive(Clone)]
pub(crate) struct FakeProcs {
    processes: Arc<Mutex<HashMap<u32, ForegroundProcess>>>,
    members: Arc<Mutex<HashMap<u32, Vec<u32>>>>,
    children: Arc<Mutex<HashMap<u32, Vec<u32>>>>,
    /// The name a process gets at its given lookup, counted from 1.
    renames: Arc<Mutex<HashMap<u32, (usize, String)>>>,
    /// The time on the processes' clock.
    clock: Arc<Mutex<Option<ProcessClock>>>,
    lookups: Arc<Mutex<Vec<Lookup>>>,
    looked: (Sender<Lookup>, Receiver<Lookup>),
}

impl ProcessLookup for FakeProcs {
    fn foreground(&self, pid: u32) -> Option<ForegroundProcess> {
        self.note(Lookup::Process(pid));
        if let Some((at, name)) = self.renames.lock().unwrap().get(&pid)
            && self.count(Lookup::Process(pid)) == *at
            && let Some(p) = self.processes.lock().unwrap().get_mut(&pid)
        {
            p.name.clone_from(name);
            p.argv = vec![name.clone()];
        }
        let mut p = self.processes.lock().unwrap().get(&pid).cloned()?;
        // The environment comes from `env_var` only.
        p.env.clear();
        Some(p)
    }

    fn groups(&self) -> HashMap<u32, Vec<u32>> {
        let mut groups = self.members.lock().unwrap().clone();
        for (leader, members) in &mut groups {
            members.insert(0, *leader);
        }
        groups
    }

    fn children(&self, pid: u32) -> Vec<u32> {
        self.note(Lookup::Children(pid));
        let children = self.children.lock().unwrap();
        children.get(&pid).cloned().unwrap_or_default()
    }

    fn now(&self) -> Option<ProcessClock> {
        self.clock.lock().unwrap().clone()
    }

    fn env_var(&self, pid: u32, name: &str) -> Option<String> {
        self.processes
            .lock()
            .unwrap()
            .get(&pid)?
            .env_var(name)
            .map(str::to_owned)
    }
}

impl FakeProcs {
    /// The test's own pid now runs `name`, as after an `exec` (same pid and start time).
    pub(crate) fn exec(&self, name: &str) {
        let pid = std::process::id();
        let mut map = self.processes.lock().unwrap();
        let p = map.get_mut(&pid).unwrap();
        p.name = name.into();
        p.argv = vec![name.into()];
    }

    /// Adds process `p` to the group the test's own pid leads.
    pub(crate) fn add(&self, p: ForegroundProcess) {
        self.add_to(std::process::id(), p);
    }

    /// Adds process `p` to the group `leader` leads.
    pub(crate) fn add_to(&self, leader: u32, p: ForegroundProcess) {
        let mut members = self.members.lock().unwrap();
        members.entry(leader).or_default().push(p.pid);
        self.put(p);
    }

    /// It is `ticks` after the machine's start `boot`.
    pub(crate) fn set_clock(&self, boot: &str, ticks: u64) {
        let boot = boot.to_owned();
        *self.clock.lock().unwrap() = Some(ProcessClock { boot, ticks });
    }

    /// Process `p` runs, no process's child; it replaces one with its pid.
    pub(crate) fn put(&self, p: ForegroundProcess) {
        self.processes.lock().unwrap().insert(p.pid, p);
    }

    /// Process `p` runs, as a child of `parent`; it replaces one with its pid.
    pub(crate) fn spawn(&self, parent: u32, p: ForegroundProcess) {
        let mut children = self.children.lock().unwrap();
        let of_parent = children.entry(parent).or_default();
        if !of_parent.contains(&p.pid) {
            of_parent.push(p.pid);
        }
        self.put(p);
    }

    /// Process `pid`, a child of `parent`, is gone.
    pub(crate) fn end(&self, parent: u32, pid: u32) {
        let mut children = self.children.lock().unwrap();
        children.entry(parent).or_default().retain(|c| *c != pid);
        self.processes.lock().unwrap().remove(&pid);
    }

    /// Process `pid` runs `name` from its `lookup`th lookup on, counted from 1 (an `exec` the
    /// host meets between two looks).
    pub(crate) fn exec_at(&self, pid: u32, lookup: usize, name: &str) {
        let mut renames = self.renames.lock().unwrap();
        renames.insert(pid, (lookup, name.into()));
    }

    fn note(&self, lookup: Lookup) {
        self.lookups.lock().unwrap().push(lookup);
        let _ = self.looked.0.send(lookup);
    }

    /// How often the host made `lookup`.
    pub(crate) fn count(&self, lookup: Lookup) -> usize {
        let lookups = self.lookups.lock().unwrap();
        lookups.iter().filter(|l| **l == lookup).count()
    }

    /// Waits until the host makes `lookup` `times` more times; those before the call do not count.
    pub(crate) fn wait_for(&self, lookup: Lookup, times: usize) {
        let deadline = Instant::now() + WAIT;
        while self.looked.1.try_recv().is_ok() {}
        let mut seen = 0;
        while seen < times {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.looked.1.recv_timeout(left) {
                Ok(l) => seen += usize::from(l == lookup),
                Err(_) => panic!("{seen} of {times} {lookup:?} within {WAIT:?}"),
            }
        }
    }
}

pub(crate) fn procs(name: &str) -> FakeProcs {
    let pid = std::process::id();
    FakeProcs {
        processes: Arc::new(Mutex::new(HashMap::from([(pid, process(pid, name))]))),
        members: Arc::default(),
        children: Arc::default(),
        renames: Arc::default(),
        clock: Arc::default(),
        lookups: Arc::default(),
        looked: unbounded(),
    }
}

/// Process `pid` running `name`, started at tick 1.
pub(crate) fn process(pid: u32, name: &str) -> ForegroundProcess {
    ForegroundProcess {
        pid,
        name: name.into(),
        argv: vec![name.into()],
        start_ticks: 1,
        ..ForegroundProcess::default()
    }
}

/// Short intervals for every host the tests start. The slice is not short: past it a monitor's remaining inputs wait
/// behind the next command, so on a busy machine a [`Host::barrier`] could come before what a monitor still had to say
/// (#838).
pub(crate) const SHORT: AgentHostConfig = {
    let mut cfg = AgentHostConfig::new(
        Duration::from_millis(10),
        Duration::from_millis(20),
        Duration::from_millis(300),
    );
    cfg.slice = WAIT;
    cfg
};

/// A Claude config folder: `sessions/<pid>.json` names session `s-1` in `/w/p`, whose transcript
/// `projects/-w-p/s-1.jsonl` exists and is empty.
pub(crate) struct Fixture {
    pub(crate) dir: tempfile::TempDir,
    pub(crate) config: PathBuf,
    pub(crate) transcript: PathBuf,
}

pub(crate) fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("claude");
    let pid = std::process::id();
    fs::create_dir_all(config.join("sessions")).unwrap();
    fs::write(
        config.join(format!("sessions/{pid}.json")),
        format!(r#"{{"pid":{pid},"sessionId":"s-1","cwd":"/w/p"}}"#),
    )
    .unwrap();
    fs::create_dir_all(config.join("projects/-w-p")).unwrap();
    let transcript = config.join("projects/-w-p/s-1.jsonl");
    fs::write(&transcript, "").unwrap();
    Fixture {
        dir,
        config,
        transcript,
    }
}

impl Fixture {
    pub(crate) fn adapter(&self) -> ClaudeCodeAdapter {
        ClaudeCodeAdapter::new(ClaudeConfig {
            config_dir: self.config.clone(),
            hook_command: HOOK_COMMAND.iter().map(|s| (*s).to_owned()).collect(),
        })
    }

    pub(crate) fn settings(&self) -> PathBuf {
        self.config.join("settings.json")
    }

    /// A host with short intervals: no test waits on a default one.
    pub(crate) fn start(
        &self,
        store: &MemStore,
        hook_socket: Option<PathBuf>,
        procs: FakeProcs,
    ) -> Host {
        self.start_with(store, hook_socket, procs, SHORT)
    }

    pub(crate) fn start_with(
        &self,
        store: &MemStore,
        hook_socket: Option<PathBuf>,
        procs: FakeProcs,
        cfg: AgentHostConfig,
    ) -> Host {
        let adapters: Vec<Arc<dyn AgentAdapter>> =
            vec![Arc::new(self.adapter()), Arc::new(GenericAdapter::new())];
        start_adapters(adapters, store, hook_socket, Box::new(procs), cfg)
    }

    /// A host with short intervals whose consent answers go to `store`.
    pub(crate) fn start_storing(&self, store: Box<dyn ConsentStore>, procs: FakeProcs) -> Host {
        let adapters: Vec<Arc<dyn AgentAdapter>> =
            vec![Arc::new(self.adapter()), Arc::new(GenericAdapter::new())];
        start_boxed(adapters, store, None, Box::new(procs), SHORT)
    }
}

/// A host over `adapters`, started with `cfg`.
pub(crate) fn start_adapters(
    adapters: Vec<Arc<dyn AgentAdapter>>,
    store: &MemStore,
    hook_socket: Option<PathBuf>,
    procs: Box<dyn ProcessLookup>,
    cfg: AgentHostConfig,
) -> Host {
    start_boxed(adapters, Box::new(store.clone()), hook_socket, procs, cfg)
}

/// A host over `adapters` whose consent answers go to `store`, started with `cfg`. The user refused messages between
/// agents, so that no question about them comes.
pub(crate) fn start_boxed(
    adapters: Vec<Arc<dyn AgentAdapter>>,
    store: Box<dyn ConsentStore>,
    hook_socket: Option<PathBuf>,
    procs: Box<dyn ProcessLookup>,
    cfg: AgentHostConfig,
) -> Host {
    start_all(
        adapters,
        store,
        hook_socket,
        procs,
        cfg,
        HostMessaging {
            consent: Box::new(MemAnswers::with(&[
                ("claude-code", ConsentState::Never),
                ("codex", ConsentState::Never),
            ])),
            ..HostMessaging::off()
        },
    )
}

/// The same, with `messaging`.
pub(crate) fn start_all(
    adapters: Vec<Arc<dyn AgentAdapter>>,
    store: Box<dyn ConsentStore>,
    hook_socket: Option<PathBuf>,
    procs: Box<dyn ProcessLookup>,
    cfg: AgentHostConfig,
    messaging: HostMessaging,
) -> Host {
    let (tx, rx) = unbounded();
    let host = AgentHost::start(
        adapters,
        store,
        hook_socket,
        Arc::new(ChanSink(tx)),
        procs,
        cfg,
        messaging,
    )
    .unwrap();
    Host {
        service: host,
        rx,
        next_barrier: 1000,
    }
}

pub(crate) struct Host {
    pub(crate) service: Arc<AgentHost>,
    pub(crate) rx: Receiver<AgentEvent>,
    pub(crate) next_barrier: u64,
}

pub(crate) fn t(n: u64) -> TerminalId {
    TerminalId::from(n)
}

impl Host {
    pub(crate) fn send(&self, cmd: AgentCmd) {
        self.service.send(cmd);
    }

    /// Starts terminal `n` in `/w/p` with claude (per the fake lookup) in the foreground.
    pub(crate) fn claude_in(&self, n: u64) {
        self.send(AgentCmd::TerminalStarted {
            terminal: t(n),
            cwd: Some("/w/p".into()),
            profile_adapter: None,
        });
        self.send(AgentCmd::Foreground {
            terminal: t(n),
            pid: Some(std::process::id()),
            shell: false,
        });
    }

    /// Starts terminal `n` with claude in the foreground and waits for the consent question
    /// about Claude Code's global integration: an `Add` is honoured only while one is pending.
    pub(crate) fn ask_consent(&self, n: u64) {
        self.claude_in(n);
        self.expect("ConsentNeeded", |e| {
            matches!(e, AgentEvent::ConsentNeeded { .. })
        });
    }

    /// The first event matching `want` within [`WAIT`], skipping others.
    pub(crate) fn expect(&self, what: &str, want: impl Fn(&AgentEvent) -> bool) -> AgentEvent {
        let deadline = Instant::now() + WAIT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(left) {
                Ok(ev) if want(&ev) => return ev,
                Ok(_) => {}
                Err(_) => panic!("no {what} within {WAIT:?}"),
            }
        }
    }

    /// Every event before the host has handled all commands sent so far, and its monitors all that these brought them
    /// (see [`SHORT`]): a generic profile terminal is started and the events up to its `Detected` are returned.
    pub(crate) fn barrier(&mut self) -> Vec<AgentEvent> {
        self.next_barrier += 1;
        let id = t(self.next_barrier);
        self.send(AgentCmd::TerminalStarted {
            terminal: id,
            cwd: None,
            profile_adapter: Some(AdapterId::generic()),
        });
        let deadline = Instant::now() + WAIT;
        let mut seen = Vec::new();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(left) {
                Ok(AgentEvent::Detected { terminal, .. }) if terminal == id => return seen,
                Ok(ev) => seen.push(ev),
                Err(_) => panic!("barrier {id:?} not reached within {WAIT:?}; saw {seen:?}"),
            }
        }
    }

    /// Every event up to and including the first matching `last`, within [`WAIT`].
    pub(crate) fn collect_until(
        &self,
        what: &str,
        last: impl Fn(&AgentEvent) -> bool,
    ) -> Vec<AgentEvent> {
        let deadline = Instant::now() + WAIT;
        let mut seen = Vec::new();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(left) {
                Ok(ev) => {
                    let done = last(&ev);
                    seen.push(ev);
                    if done {
                        return seen;
                    }
                }
                Err(_) => panic!("no {what} within {WAIT:?}; saw {seen:?}"),
            }
        }
    }

    /// Every event within `d`.
    pub(crate) fn collect_for(&self, d: Duration) -> Vec<AgentEvent> {
        let deadline = Instant::now() + d;
        let mut seen = Vec::new();
        while let Ok(ev) = self
            .rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            seen.push(ev);
        }
        seen
    }
}

pub(crate) fn is_activity(ev: &AgentEvent) -> bool {
    matches!(ev, AgentEvent::Activity { .. })
}

pub(crate) fn started(ev: &AgentEvent, key: &str) -> bool {
    matches!(ev, AgentEvent::Activity { events, .. } if events.iter().any(|e| matches!(e,
        ActivityEvent::CommandStarted { key: k, .. } if k.as_str() == key)))
}

pub(crate) fn session(ev: &AgentEvent, id: &str) -> bool {
    matches!(ev, AgentEvent::Session { session, .. } if session.as_str() == id)
}

pub(crate) fn append(path: &Path, text: &str) {
    let mut f = fs::OpenOptions::new().append(true).open(path).unwrap();
    f.write_all(text.as_bytes()).unwrap();
}

pub(crate) fn backups(dir: &Path, stem: &str) -> Vec<PathBuf> {
    let prefix = format!("{stem}.witty-backup-");
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_prefix(&prefix))
                .is_some_and(|ts| !ts.is_empty() && ts.bytes().all(|b| b.is_ascii_digit()))
        })
        .collect();
    v.sort();
    v
}

pub(crate) fn is_notice(ev: &AgentEvent) -> bool {
    matches!(ev, AgentEvent::Notice(_))
}

/// How the host says at start whether a kind of agent exchanges messages.
pub(crate) fn is_messaging(ev: &AgentEvent) -> bool {
    matches!(ev, AgentEvent::Messaging { .. })
}

pub(crate) fn is_process(ev: &AgentEvent) -> bool {
    matches!(ev, AgentEvent::Process { .. })
}

pub(crate) fn is_detected(ev: &AgentEvent) -> bool {
    matches!(ev, AgentEvent::Detected { .. })
}

pub(crate) fn add(adapter: AdapterId) -> AgentCmd {
    AgentCmd::Consent {
        adapter,
        choice: ConsentChoiceCore::Add,
    }
}

pub(crate) fn is_consent_needed(ev: &AgentEvent) -> bool {
    matches!(ev, AgentEvent::ConsentNeeded { .. })
}
