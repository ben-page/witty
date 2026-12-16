//! A terminal reopened from Recently closed or restored at start whose start fails keeps its session (#647): what the
//! list holds, what the windows are sent and what both stores are given. A start fails when the program cannot be
//! started, when an upgrade refuses it, or when a launched command fails right after starting.

use std::collections::HashSet;
use std::sync::Arc;

use crossbeam_channel::{Receiver, Sender, unbounded};
use jetty_core::{
    AdapterId, AgentSessionId, AgentSessionRef, LayoutStore, SavedLayout, SessionId, SessionRecord,
    SessionStore, StoreError, TerminalId, UnixSeconds, WindowId,
};
use jetty_protocol::convert::session_views;
use jetty_protocol::{AttachTo, ClientMsg, LaunchSpec, ServerMsg, WireName, WireText, WireVec};
use jetty_pty::testing::ScriptedSpawner;
use jetty_term::ports::{PtyError, SpawnSpec, TerminalIo, TerminalSink, TerminalSpawner};

use crate::client::{Inbox, Outgoing};
use crate::router::test_support::{LIVENESS, RouterHarness, config, memory_link, router_of};
use crate::router::{Router, RouterMsg, Wake};
use crate::{QueueBudget, ServerConfig};

mod missing_folder;
mod restore;

/// The folder whose terminals [`NeverStarts`] refuses.
const GONE: &str = "/gone";

/// Starts scripted terminals, but never one it was once asked to start in [`GONE`], in whatever folder it is tried next.
struct NeverStarts {
    inner: Arc<ScriptedSpawner>,
    refused: parking_lot::Mutex<HashSet<TerminalId>>,
}

impl NeverStarts {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: ScriptedSpawner::new(),
            refused: parking_lot::Mutex::default(),
        })
    }
}

impl TerminalSpawner for NeverStarts {
    fn spawn(
        &self,
        id: TerminalId,
        spec: SpawnSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        let mut refused = self.refused.lock();
        if spec.cwd.as_deref() == Some(GONE) {
            refused.insert(id);
        }
        if refused.contains(&id) {
            return Err(PtyError::Pty {
                id,
                op: "spawn",
                message: "refused".into(),
            });
        }
        self.inner.spawn(id, spec, sink)
    }
}

/// Recently closed loads `loads`; each list saved goes on a channel.
struct Sessions {
    loads: Vec<SessionRecord>,
    saved: Sender<Vec<SessionRecord>>,
}

impl SessionStore for Sessions {
    fn load(&self) -> Result<Vec<SessionRecord>, StoreError> {
        Ok(self.loads.clone())
    }

    fn save(&self, records: &[SessionRecord]) -> Result<(), StoreError> {
        let _ = self.saved.send(records.to_vec());
        Ok(())
    }
}

/// The layouts load `loads`; each layout saved goes on a channel.
struct Layouts {
    loads: SavedLayout,
    saved: Sender<SavedLayout>,
}

impl LayoutStore for Layouts {
    fn load(&self) -> Result<SavedLayout, StoreError> {
        Ok(self.loads.clone())
    }

    fn save(&self, layout: &SavedLayout) -> Result<(), StoreError> {
        let _ = self.saved.send(layout.clone());
        Ok(())
    }
}

/// What both stores hold: what a server loads from them, and after it what it last saved.
#[derive(Clone)]
struct Disk {
    sessions: Vec<SessionRecord>,
    layout: SavedLayout,
}

/// What a server saves.
struct Saves {
    sessions: Receiver<Vec<SessionRecord>>,
    layouts: Receiver<SavedLayout>,
}

impl Saves {
    /// `disk` after everything `r` saved, waiting for the last save.
    fn applied_to(&self, disk: Disk, r: &mut Router) -> Disk {
        r.persist.finish();
        Disk {
            sessions: self.sessions.try_iter().last().unwrap_or(disk.sessions),
            layout: self.layouts.try_iter().last().unwrap_or(disk.layout),
        }
    }
}

/// [`config`] with stores that load `disk`, and what they are given.
fn config_on(disk: Disk) -> (ServerConfig, Saves) {
    let (sessions_tx, sessions) = unbounded();
    let (layouts_tx, layouts) = unbounded();
    let mut cfg = config();
    cfg.store = Box::new(Sessions {
        loads: disk.sessions,
        saved: sessions_tx,
    });
    cfg.layouts = Box::new(Layouts {
        loads: disk.layout,
        saved: layouts_tx,
    });
    (cfg, Saves { sessions, layouts })
}

/// A router on `disk` whose terminals in [`GONE`] never start.
fn router_on(disk: Disk) -> (Router, Saves) {
    let (mut cfg, saves) = config_on(disk);
    cfg.spawner = NeverStarts::new();
    (router_of(cfg), saves)
}

/// One turn of `r`, handling `wake`.
fn turn(r: &mut Router, wake: Wake) {
    let now = r.now;
    // The status poll stays out of the turn.
    let mut next_poll = now.at + LIVENESS;
    let _ = r.turn(wake, now, &mut None, &mut next_poll);
}

/// Claude Code's adapter id.
fn adapter() -> AdapterId {
    AdapterId::new("claude-code").expect("adapter id")
}

/// The agent session every whole record here holds.
fn agent_session() -> AgentSessionId {
    AgentSessionId::new("s-1").expect("session id")
}

/// A closed session in `cwd` with a command, a profile and an agent session.
fn record(id: u64, cwd: &str) -> SessionRecord {
    SessionRecord {
        id: SessionId::from(id),
        cwd: Some(cwd.to_owned()),
        title: format!("closed {id}"),
        closed_at_unix: UnixSeconds(id),
        last_command: Some("make deploy".into()),
        agent: Some(AgentSessionRef {
            adapter: adapter(),
            session: agent_session(),
        }),
        profile: Some("Ops".into()),
    }
}

/// Window 1 opens on `r`; what it was sent meanwhile is dropped.
fn open_window(r: &mut Router) -> Inbox {
    let (link, inbox) = memory_link(
        WindowId::from(1),
        AttachTo::Default,
        QueueBudget::default(),
        Arc::default(),
    );
    r.attach(link);
    let _ = told(&inbox);
    inbox
}

/// The notices and Recently closed lists a window was sent since the last call, in order.
fn told(inbox: &Inbox) -> Vec<ServerMsg> {
    let mut sent = Vec::new();
    for o in inbox.rx.try_iter() {
        match o {
            Outgoing::Msg(m) => sent.push(m),
            Outgoing::Latest => inbox.latest.take_into(&mut sent),
            _ => {}
        }
    }
    sent.retain(|m| matches!(m, ServerMsg::Notice { .. } | ServerMsg::ClosedSessions(_)));
    sent
}

/// Three closed sessions, the middle one in [`GONE`].
fn three_closed() -> Vec<SessionRecord> {
    vec![record(9, "/a"), record(5, GONE), record(2, "/b")]
}

/// Window 1 reopens closed session `id` with `launch`, in one turn.
fn reopen(r: &mut Router, id: u64, launch: Option<LaunchSpec>) {
    let reopen = ClientMsg::ReopenClosed {
        session: SessionId::from(id).into(),
        rerun: false,
        launch,
    };
    turn(
        r,
        Wake::Msg(RouterMsg::FromClient(WindowId::from(1), reopen)),
    );
}

/// The launch of profile "Ops" running `command` (none: a shell).
fn launching(command: &[&str]) -> LaunchSpec {
    LaunchSpec {
        profile: WireName::cut("Ops"),
        command: WireVec::cut(command.iter().map(|a| WireText::cut(*a)).collect()),
        ..LaunchSpec::default()
    }
}

/// Every list in `saves` is `expected`, and there is at least one.
fn assert_every_list_saved_is(saves: &Saves, r: &mut Router, expected: &[SessionRecord]) {
    let first = saves
        .sessions
        .recv_timeout(LIVENESS)
        .expect("a save within LIVENESS");
    r.persist.finish();
    for list in std::iter::once(first).chain(saves.sessions.try_iter()) {
        assert_eq!(list, expected, "a list saved without the session");
    }
}

#[test]
fn a_reopen_that_cannot_start_keeps_the_record() {
    let closed = three_closed();
    let (mut r, saves) = router_on(Disk {
        sessions: closed.clone(),
        layout: SavedLayout::default(),
    });
    let inbox = open_window(&mut r);

    reopen(&mut r, 5, None);

    let told = told(&inbox);
    let [ServerMsg::Notice { text }, list] = told.as_slice() else {
        panic!("not a notice, then one list: {told:?}");
    };
    assert!(
        text.as_str().contains("Could not start a terminal"),
        "{text:?}"
    );
    assert_eq!(*list, ServerMsg::ClosedSessions(session_views(&closed)));
    assert_eq!(r.model.recently_closed(), closed);
    assert_every_list_saved_is(&saves, &mut r, &closed);
}

#[test]
fn a_reopen_refused_during_an_upgrade_keeps_the_record() {
    let closed = three_closed();
    let (mut r, saves) = router_on(Disk {
        sessions: closed.clone(),
        layout: SavedLayout::default(),
    });
    let inbox = open_window(&mut r);
    let ws = r
        .connections
        .workspace_of(WindowId::from(1))
        .expect("a workspace");
    r.takeover.set_paused();

    // Not a window's command, which an upgrade holds: the guard is for a start asked for any other way. Record 9 is in
    // a folder that starts, so only the upgrade refuses it.
    let fx = r.model.reopen_closed(ws, SessionId::from(9), false, None);
    r.apply(fx);

    assert_eq!(r.terminals.len(), 1, "a terminal started");
    assert_eq!(
        told(&inbox),
        [ServerMsg::ClosedSessions(session_views(&closed))]
    );
    assert_eq!(r.model.recently_closed(), closed);
    assert_every_list_saved_is(&saves, &mut r, &closed);
}

/// Window 1 reopens the one closed session at `at(0)`, with its profile's `command` (none: a shell), and its program
/// exits with `code` at `at(ms)`. The record before the reopen, the list after the exit, and how many notices window 1
/// was sent for the exit.
fn reopened_then_exited(
    command: &[&str],
    code: i32,
    ms: u64,
) -> (SessionRecord, Vec<SessionRecord>, usize) {
    let original = record(5, "/w");
    let (cfg, _saves) = config_on(Disk {
        sessions: vec![original.clone()],
        layout: SavedLayout::default(),
    });
    let mut h = RouterHarness::new(cfg);
    h.attach(1, AttachTo::Default);
    let before: Vec<TerminalId> = h.r.terminals.ids().collect();
    h.from(
        1,
        ClientMsg::ReopenClosed {
            session: original.id.into(),
            rerun: false,
            launch: Some(launching(command)),
        },
        RouterHarness::at(0),
    );
    assert!(h.r.model.recently_closed().is_empty(), "still listed");
    let t =
        h.r.terminals
            .ids()
            .find(|t| !before.contains(t))
            .expect("the reopened terminal");
    let _ = h.sent(1);

    h.terminal(t).exit(Some(code));
    h.tick(RouterHarness::at(ms));

    let notices = h
        .sent(1)
        .iter()
        .filter(|m| matches!(m, ServerMsg::Notice { text } if text.as_str().contains("right after starting")))
        .count();
    (original, h.r.model.recently_closed().to_vec(), notices)
}

#[test]
fn a_reopened_program_that_fails_at_once_keeps_its_record() {
    let (original, closed, notices) = reopened_then_exited(&["deploy"], 127, 100);
    assert_eq!(notices, 1, "the quick-exit notice");
    assert_eq!(closed, [original]);
}

/// A program that ended well, one that failed only after the quick-exit time, and a shell whatever its exit: each
/// started, so its end is recorded as any exit is, under a new id and with no notice.
#[test]
fn a_reopened_program_that_started_is_recorded_as_any_exit() {
    let quick_exit = u64::try_from(config().intervals.quick_exit.as_millis()).expect("in range");
    for (what, command, code, ms) in [
        ("ended well", &["deploy"][..], 0, 100),
        ("failed later", &["deploy"], 127, quick_exit),
        ("a shell", &[], 1, 100),
    ] {
        let (original, closed, notices) = reopened_then_exited(command, code, ms);
        assert_eq!(notices, 0, "{what}: a notice");
        let [new] = closed.as_slice() else {
            panic!("{what}: not one record: {closed:?}");
        };
        assert_ne!(new.id, original.id, "{what}: the old record came back");
        assert_eq!(new.closed_at_unix, RouterHarness::at(ms).unix, "{what}");
        assert_eq!(new.last_command, None, "{what}");
    }
}
