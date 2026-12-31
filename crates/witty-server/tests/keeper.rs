//! The server and the keeper (ADR-0037): every terminal started is registered with the keeper, and every way a
//! terminal ends closes the keeper's copy, before the terminal is killed when it is. A recording keeper stands in
//! for the real one, on real shells; it holds the copies it is given, as the keeper does, until they are closed.
//! When the keeper is gone, every window open is told once, and the Overview says so from then on.
#![allow(clippy::expect_used)]
// Tests fill wire structs from `Default` and set the fields a case needs.
#![allow(clippy::field_reassign_with_default)]

mod common;

use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use common::{TestClient, TestServer, args, attach, attach_with, leaves, poll_until};
use witty_core::TerminalId as CoreTerminalId;
use witty_protocol::{AttachTo, ClientMsg, CrashProtectionOffView, LaunchPlace, LaunchSpec};
use witty_pty::PtySpawner;
use witty_server::{ExitWaits, KeeperEvents, TakenOrphans, TerminalKeeper};
use witty_term::TermState;
use witty_term::ports::{
    AdoptSpec, PtyError, SharedTerm, SpawnSpec, TerminalIo, TerminalSink, TerminalSpawner,
};

/// What the keeper and the terminals were asked, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Call {
    Register { id: u64, pid: u32 },
    Close(u64),
    Kill(u64),
}

/// The calls, shared by the recording keeper and the terminals.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<Call>>>);

impl Log {
    fn push(&self, call: Call) {
        self.0.lock().expect("log").push(call);
    }

    fn calls(&self) -> Vec<Call> {
        self.0.lock().expect("log").clone()
    }

    /// Where `call` first is, if it is there.
    fn position(&self, call: &Call) -> Option<usize> {
        self.calls().iter().position(|c| c == call)
    }

    /// The pid terminal `id` was registered with.
    fn registered(&self, id: u64) -> Option<u32> {
        self.calls().iter().find_map(|c| match c {
            Call::Register { id: i, pid } if *i == id => Some(*pid),
            _ => None,
        })
    }

    fn closes(&self, id: u64) -> usize {
        self.calls()
            .iter()
            .filter(|c| **c == Call::Close(id))
            .count()
    }
}

/// Records every call, and holds the copies it is given until their terminal is closed.
struct RecordingKeeper {
    log: Log,
    held: Mutex<HashMap<u64, (OwnedFd, OwnedFd)>>,
}

impl TerminalKeeper for RecordingKeeper {
    fn register(&self, id: CoreTerminalId, pid: u32, fds: (OwnedFd, OwnedFd)) {
        self.log.push(Call::Register { id: id.get(), pid });
        self.held.lock().expect("held").insert(id.get(), fds);
    }

    fn close(&self, id: CoreTerminalId) {
        self.log.push(Call::Close(id.get()));
        self.held.lock().expect("held").remove(&id.get());
    }

    fn take_orphans(&self) -> TakenOrphans {
        TakenOrphans {
            orphans: Vec::new(),
            ended: Vec::new(),
            whole: true,
        }
    }

    fn keeps(&self) -> bool {
        true
    }
}

#[test]
fn holding_keeper_contract() {
    use witty_server::testing::keeper;

    let k = RecordingKeeper {
        log: Log::default(),
        held: Mutex::default(),
    };
    keeper::empty_start(&k, true);
    keeper::registration(&k, || {
        let held = k.held.lock().expect("held");
        let (r, w) = held.get(&3).expect("registered");
        Some((
            r.try_clone().expect("read copy"),
            w.try_clone().expect("write copy"),
        ))
    });
    assert!(k.held.lock().expect("held").is_empty());
    assert_eq!(
        k.log.calls(),
        [
            Call::Close(2),
            Call::Register { id: 3, pid: 42 },
            Call::Close(3)
        ]
    );
    keeper::refused_upgrade(&k);
}

/// Real shells whose kills are logged beside the keeper's calls.
struct KillLogging {
    log: Log,
}

struct KillLoggingIo {
    inner: Box<dyn TerminalIo>,
    id: u64,
    log: Log,
}

impl TerminalIo for KillLoggingIo {
    fn shared(&self) -> &SharedTerm {
        self.inner.shared()
    }
    fn write(&self, bytes: Vec<u8>) {
        self.inner.write(bytes);
    }
    fn resize(&self, state: &mut TermState, cols: u16, rows: u16) -> Result<(), PtyError> {
        self.inner.resize(state, cols, rows)
    }
    fn foreground_is_shell(&self) -> bool {
        self.inner.foreground_is_shell()
    }
    fn foreground_pid(&self) -> Option<u32> {
        self.inner.foreground_pid()
    }
    fn foreground_command(
        &self,
        pid: u32,
        wanted: &dyn Fn(&str) -> bool,
    ) -> Option<witty_core::ForegroundCommand> {
        self.inner.foreground_command(pid, wanted)
    }
    fn shell_pid(&self) -> u32 {
        self.inner.shell_pid()
    }
    fn shell_replaced(&self) -> bool {
        self.inner.shell_replaced()
    }
    fn cwd(&self) -> Option<String> {
        self.inner.cwd()
    }
    fn cwd_is_canonical(&self) -> bool {
        self.inner.cwd_is_canonical()
    }
    fn begin_pause(&self) {
        self.inner.begin_pause();
    }
    fn await_pause(&self, deadline: Instant) -> Result<(), PtyError> {
        self.inner.await_pause(deadline)
    }
    fn resume(&self) {
        self.inner.resume();
    }
    fn kill(&self) {
        self.log.push(Call::Kill(self.id));
        self.inner.kill();
    }
    fn keeper_fds(&self) -> std::io::Result<(OwnedFd, OwnedFd)> {
        self.inner.keeper_fds()
    }
}

impl KillLogging {
    fn wrap(&self, id: CoreTerminalId, inner: Box<dyn TerminalIo>) -> Box<dyn TerminalIo> {
        Box::new(KillLoggingIo {
            inner,
            id: id.get(),
            log: self.log.clone(),
        })
    }
}

impl TerminalSpawner for KillLogging {
    fn spawn(
        &self,
        id: CoreTerminalId,
        spec: SpawnSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        Ok(self.wrap(id, PtySpawner.spawn(id, spec, sink)?))
    }

    fn adopt(
        &self,
        id: CoreTerminalId,
        spec: AdoptSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        Ok(self.wrap(id, PtySpawner.adopt(id, spec, sink)?))
    }
}

/// Points `cfg` at a recording keeper and kill-logging shells, both writing to the returned log.
fn recorded(cfg: &mut witty_server::ServerConfig) -> Log {
    let log = Log::default();
    cfg.keeper = Arc::new(RecordingKeeper {
        log: log.clone(),
        held: Mutex::default(),
    });
    cfg.spawner = Arc::new(KillLogging { log: log.clone() });
    log
}

/// A server on recorded shells, and its log.
fn server() -> (TestServer, Log) {
    let mut log = None;
    let server = TestServer::start_with_config(|cfg| log = Some(recorded(cfg)));
    (server, log.expect("configured"))
}

/// The pid a shell printed as `pid:<n>:`.
fn printed_pid(screen: &str) -> Option<u32> {
    screen.lines().find_map(|l| {
        let rest = l.trim().strip_prefix("pid:")?.strip_suffix(':')?;
        rest.parse().ok()
    })
}

#[test]
fn every_terminal_started_is_registered() {
    let (server, log) = server();
    let (mut c, first) = attach(&server);
    // Read while its tab shows: a hidden terminal's screen is not sent.
    c.type_str(first, "printf 'pid:%s:\\n' $$\n");
    c.wait_until("the first shell's pid", |c| {
        printed_pid(&c.screen_text(first)).is_some()
    });
    let pid = printed_pid(&c.screen_text(first));
    c.send(&ClientMsg::NewTab { cwd_from: None });
    // A launched command starts another way than a shell.
    let mut spec = LaunchSpec::default();
    spec.command = args(&["sh", "-c", "echo launched; exec sh"]);
    spec.shell_integration = false;
    c.send(&ClientMsg::Launch {
        spec,
        place: LaunchPlace::NewTab,
    });
    let ws = c.wait_workspace(|w| w.tabs.len() == 3);
    let terms: Vec<u64> = ws.tabs.iter().flat_map(leaves).collect();
    assert_eq!(terms.len(), 3);
    poll_until("every terminal registered", || {
        terms.iter().all(|t| log.registered(*t).is_some())
    });
    // With its own program's pid.
    assert_eq!(log.registered(first), pid);
}

#[test]
fn ending_a_terminal_closes_its_keeper_copy() {
    let (server, log) = server();
    let (mut c, _) = attach(&server);
    c.send(&ClientMsg::NewTab { cwd_from: None });
    let ws = c.wait_workspace(|w| w.tabs.len() == 2);
    let t2 = leaves(&ws.tabs[1])[0];
    poll_until("the tab registered", || log.registered(t2).is_some());

    c.send(&ClientMsg::CloseTab { tab: ws.tabs[1].id });
    poll_until("the tab closed in the keeper", || {
        log.position(&Call::Close(t2)).is_some()
    });
    poll_until("the tab killed", || log.position(&Call::Kill(t2)).is_some());
    assert!(
        log.position(&Call::Close(t2)) < log.position(&Call::Kill(t2)),
        "the kill came before the close: {:?}",
        log.calls()
    );
}

#[test]
fn a_terminal_whose_program_exits_is_closed_in_the_keeper() {
    let (server, log) = server();
    let (mut c, _) = attach(&server);
    c.send(&ClientMsg::NewTab { cwd_from: None });
    let ws = c.wait_workspace(|w| w.tabs.len() == 2);
    let t2 = leaves(&ws.tabs[1])[0];
    poll_until("the tab registered", || log.registered(t2).is_some());

    c.type_str(t2, "exit\n");
    c.wait_workspace(|w| w.tabs.len() == 1);
    poll_until("the ended terminal closed in the keeper", || {
        log.closes(t2) > 0
    });
    assert_eq!(log.closes(t2), 1, "{:?}", log.calls());
    assert_eq!(
        log.position(&Call::Kill(t2)),
        None,
        "nothing killed a program that exited"
    );
}

#[test]
fn stopping_the_server_closes_every_keeper_copy() {
    let mut log = None;
    let (mut server, shutdown) = TestServer::start_with_shutdown_and(
        |cfg| log = Some(recorded(cfg)),
        ExitWaits::for_tests(),
    );
    let log = log.expect("configured");
    let (mut c, first) = attach(&server);
    c.send(&ClientMsg::NewTab { cwd_from: None });
    let ws = c.wait_workspace(|w| w.tabs.len() == 2);
    let t2 = leaves(&ws.tabs[1])[0];
    poll_until("both registered", || {
        [first, t2].iter().all(|t| log.registered(*t).is_some())
    });

    // As on SIGTERM.
    shutdown.send(()).expect("shutdown");
    server.wait_exit();
    for t in [first, t2] {
        let close = log.position(&Call::Close(t));
        assert!(close.is_some(), "{t} not closed: {:?}", log.calls());
        if let Some(kill) = log.position(&Call::Kill(t)) {
            assert!(close < Some(kill), "{t} killed first: {:?}", log.calls());
        }
    }
}

/// Opens `c`'s Overview: what its first view says of crash protection.
fn subscribed(c: &mut TestClient) -> Option<CrashProtectionOffView> {
    c.send(&ClientMsg::SubscribeOverview { on: true });
    c.wait_overview(|_| true).crash_protection_off
}

#[test]
fn a_lost_keeper_tells_each_window_open_once() {
    let mut events: Option<KeeperEvents> = None;
    let server = TestServer::start_with_config(|cfg| events = Some(cfg.inbox.keeper_events()));
    let events = events.expect("configured");
    let (mut a, _) = attach(&server);
    let mut b = attach_with(
        &server,
        AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
    );
    b.wait_workspace(|w| !w.tabs.is_empty());
    let before = subscribed(&mut a);
    assert_eq!(before, None, "before the loss");

    let lost = CrashProtectionOffView::KeeperLost;
    let notice = lost.lines().join(" ");
    events.lost();
    for c in [&mut a, &mut b] {
        c.wait_until("the keeper notice", |c| c.notices.contains(&notice));
        c.sync();
        let told = c.notices.iter().filter(|n| **n == notice);
        assert_eq!(told.count(), 1, "{:?}", c.notices);
    }
    // One subscribed before the loss: the turn that sent the notice sent the Overview too, so it came before the sync's
    // answer. The other subscribes after it.
    let seen = a.overview.as_ref().map(|v| v.crash_protection_off);
    assert_eq!(seen, Some(Some(lost)), "the Overview open at the loss");
    assert_eq!(subscribed(&mut b), Some(lost));

    // A window that opens afterwards gets no notice; its Overview says it.
    let mut later = attach_with(
        &server,
        AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
    );
    later.wait_workspace(|w| !w.tabs.is_empty());
    later.sync();
    assert!(!later.notices.contains(&notice), "{:?}", later.notices);
    assert_eq!(subscribed(&mut later), Some(lost));
}

#[test]
fn kill_logging_terminal_contract() {
    let spawner = KillLogging {
        log: Log::default(),
    };
    witty_pty::testing::conformance::spawner(&spawner, None);
    assert!(matches!(spawner.log.calls().as_slice(), [Call::Kill(a), Call::Kill(b)] if a == b));
}
