//! The fake keeper and the fixtures the takeover tests share.

use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::common::TestServer;
use crossbeam_channel::{Sender, unbounded};
use witty_core::{
    SavedLayout, SavedPane, SavedTab, SavedTerminal, SavedWorkspace, SplitDir,
    TerminalId as CoreTerminalId,
};
use witty_protocol::TerminalId;
use witty_pty::testing::ScriptedSpawner;
use witty_server::{EndedOrphan, KeeperEvents, Orphan, ServerConfig, TakenOrphans, TerminalKeeper};
use witty_term::ports::{
    AdoptSpec, PtyError, SpawnSpec, TerminalIo, TerminalSink, TerminalSpawner,
};

/// What the keeper is asked, shared with the test.
pub(super) type Log = Arc<Mutex<Vec<Call>>>;

/// What the keeper was asked, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Call {
    Register(u64),
    Close(u64),
    TakeOrphans,
}

/// A keeper holding orphans for the server it starts, and recording what it is asked.
pub(super) struct OrphanKeeper {
    orphans: Mutex<Vec<Orphan>>,
    /// The terminals it reports ended during the restart.
    ended: Mutex<Vec<EndedOrphan>>,
    /// Whether the list it hands over is whole.
    whole: bool,
    log: Log,
}

impl TerminalKeeper for OrphanKeeper {
    fn register(&self, id: CoreTerminalId, _pid: u32, _fds: (OwnedFd, OwnedFd)) {
        self.log.lock().expect("log").push(Call::Register(id.get()));
    }

    fn close(&self, id: CoreTerminalId) {
        self.log.lock().expect("log").push(Call::Close(id.get()));
    }

    fn take_orphans(&self) -> TakenOrphans {
        self.log.lock().expect("log").push(Call::TakeOrphans);
        TakenOrphans {
            orphans: std::mem::take(&mut *self.orphans.lock().expect("orphans")),
            ended: std::mem::take(&mut *self.ended.lock().expect("ended")),
            whole: self.whole,
        }
    }

    fn keeps(&self) -> bool {
        true
    }
}

#[test]
fn takeover_keeper_contract() {
    use witty_server::testing::keeper;

    let (live, exits) = orphans(&[5]);
    let ended = EndedOrphan {
        id: CoreTerminalId::from(6),
        code: None,
    };
    let k = OrphanKeeper {
        orphans: Mutex::new(live),
        ended: Mutex::new(vec![ended]),
        whole: true,
        log: Log::default(),
    };
    let taken = keeper::startup(&k, true, true, &[(5, 4005)], &[ended]);
    exits[0].send(Some(7)).expect("exit");
    keeper::exited(&taken[0], Some(7));
    keeper::registration(&k, || None);
    assert_eq!(
        *k.log.lock().expect("log"),
        [
            Call::TakeOrphans,
            Call::Close(2),
            Call::Register(3),
            Call::Close(3)
        ]
    );
    keeper::refused_upgrade(&k);
}

/// A stand-in descriptor: a scripted terminal opens no PTY.
pub(super) fn null() -> OwnedFd {
    std::fs::File::open("/dev/null").expect("/dev/null").into()
}

/// Orphans `ids`, and the senders of their exit codes.
pub(super) fn orphans(ids: &[u64]) -> (Vec<Orphan>, Vec<Sender<Option<i32>>>) {
    ids.iter()
        .map(|&id| {
            let (tx, exit) = unbounded();
            let orphan = Orphan {
                id: CoreTerminalId::from(id),
                pid: 4000 + u32::try_from(id).expect("small id"),
                master: null(),
                pidfd: null(),
                exit,
            };
            (orphan, tx)
        })
        .unzip()
}

pub(super) fn saved(id: u64, cwd: &str) -> SavedTerminal {
    SavedTerminal {
        id: Some(CoreTerminalId::from(id)),
        cwd: Some(cwd.into()),
        title: format!("saved {id}"),
        command: vec!["htop".into()],
        ..SavedTerminal::default()
    }
}

/// Workspace "work": one tab split between saved terminals 5 and 6.
pub(super) fn layout() -> SavedLayout {
    SavedLayout {
        workspaces: vec![SavedWorkspace {
            id: None,
            name: "work".into(),
            renamed: true,
            directory: None,
            repo: None,
            tabs: vec![SavedTab {
                layers: Vec::new(),
                id: None,
                content: witty_core::TabContent::Terminals {
                    layout: SavedPane::Split {
                        dir: SplitDir::Right,
                        ratio: 0.5,
                        a: Box::new(SavedPane::Leaf(saved(5, "/a"))),
                        b: Box::new(SavedPane::Leaf(saved(6, "/b"))),
                    },
                    focused: 0,
                },
                custom_title: None,
            }],
            active_tab: 0,
            scratch: None,
            shown: false,
        }],
    }
}

/// Scripted terminals, the next spawn panicking once [armed](Self::arm): a panic in the router no terminal is
/// blamed for.
#[derive(Default)]
pub(super) struct PanicOnSpawn {
    inner: Arc<ScriptedSpawner>,
    armed: AtomicBool,
}

impl PanicOnSpawn {
    /// The next spawn panics.
    pub(super) fn arm(&self) {
        self.armed.store(true, Ordering::SeqCst);
    }
}

impl TerminalSpawner for PanicOnSpawn {
    fn spawn(
        &self,
        id: CoreTerminalId,
        spec: SpawnSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        assert!(
            !self.armed.swap(false, Ordering::SeqCst),
            "the armed spawn of terminal {}",
            id.get()
        );
        self.inner.spawn(id, spec, sink)
    }

    fn adopt(
        &self,
        id: CoreTerminalId,
        spec: AdoptSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        self.inner.adopt(id, spec, sink)
    }
}

/// A server on `state` whose keeper holds orphans `ids`, on `spawner`; the keeper's log and the exit senders.
pub(super) fn start(
    state: &std::path::Path,
    spawner: &Arc<ScriptedSpawner>,
    ids: &[u64],
) -> (TestServer, Log, Vec<Sender<Option<i32>>>) {
    start_on(state, Arc::clone(spawner) as Arc<dyn TerminalSpawner>, ids)
}

/// Like [`start`], on any `spawner`.
pub(super) fn start_on(
    state: &std::path::Path,
    spawner: Arc<dyn TerminalSpawner>,
    ids: &[u64],
) -> (TestServer, Log, Vec<Sender<Option<i32>>>) {
    start_listed(state, spawner, ids, true)
}

/// Like [`start`], the keeper's list of orphans not whole: it ended after its wait, before the keeper finished.
pub(super) fn start_partial(
    state: &std::path::Path,
    spawner: &Arc<ScriptedSpawner>,
    ids: &[u64],
) -> (TestServer, Log, Vec<Sender<Option<i32>>>) {
    start_listed(
        state,
        Arc::clone(spawner) as Arc<dyn TerminalSpawner>,
        ids,
        false,
    )
}

/// Like [`start_partial`], and the sink the keeper link reports into: what it hands the router after the take.
pub(super) fn start_partial_with_events(
    state: &std::path::Path,
    spawner: &Arc<ScriptedSpawner>,
    ids: &[u64],
) -> (TestServer, Log, Vec<Sender<Option<i32>>>, KeeperEvents) {
    let events = Arc::new(Mutex::new(None));
    let grab = Arc::clone(&events);
    let (server, log, exits) = start_tweaked(
        state,
        Arc::clone(spawner) as Arc<dyn TerminalSpawner>,
        ids,
        &[],
        false,
        move |cfg| *grab.lock().expect("events") = Some(cfg.inbox.keeper_events()),
    );
    let events = events.lock().expect("events").take().expect("grabbed");
    (server, log, exits, events)
}

fn start_listed(
    state: &std::path::Path,
    spawner: Arc<dyn TerminalSpawner>,
    ids: &[u64],
    whole: bool,
) -> (TestServer, Log, Vec<Sender<Option<i32>>>) {
    start_tweaked(state, spawner, ids, &[], whole, |_| {})
}

/// Like [`start`], the keeper also reporting `ended` (each a terminal id and its exit code) as ended during the
/// restart (#439).
pub(super) fn start_ending(
    state: &std::path::Path,
    spawner: &Arc<ScriptedSpawner>,
    ids: &[u64],
    ended: &[(u64, Option<i32>)],
) -> (TestServer, Log, Vec<Sender<Option<i32>>>) {
    start_tweaked(
        state,
        Arc::clone(spawner) as Arc<dyn TerminalSpawner>,
        ids,
        ended,
        true,
        |_| {},
    )
}

fn start_tweaked(
    state: &std::path::Path,
    spawner: Arc<dyn TerminalSpawner>,
    ids: &[u64],
    ended: &[(u64, Option<i32>)],
    whole: bool,
    tweak: impl FnOnce(&mut ServerConfig),
) -> (TestServer, Log, Vec<Sender<Option<i32>>>) {
    let (held, exits) = orphans(ids);
    let log = Arc::new(Mutex::new(Vec::new()));
    let ended = ended
        .iter()
        .map(|&(id, code)| EndedOrphan {
            id: CoreTerminalId::from(id),
            code,
        })
        .collect();
    let keeper = Arc::new(OrphanKeeper {
        orphans: Mutex::new(held),
        ended: Mutex::new(ended),
        whole,
        log: Arc::clone(&log),
    });
    let (server, _unused) = TestServer::scripted_in(state, move |cfg| {
        cfg.keeper = keeper;
        cfg.spawner = spawner;
        tweak(cfg);
    });
    (server, log, exits)
}

pub(super) fn calls(log: &Mutex<Vec<Call>>) -> Vec<Call> {
    log.lock().expect("log").clone()
}

/// The held command of terminal `id` in `ws`'s view.
pub(super) fn held_of(ws: &witty_protocol::WorkspaceView, id: u64) -> Option<String> {
    ws.terminals
        .iter()
        .find(|t| t.id == TerminalId::from(id))
        .expect("the terminal's view")
        .held_command
        .as_ref()
        .map(ToString::to_string)
}

/// The ids of every terminal `layout` names, tab by tab.
pub(super) fn saved_ids(layout: &SavedLayout) -> Vec<u64> {
    layout
        .workspaces
        .iter()
        .flat_map(|w| w.tabs.iter().flat_map(|t| t.terminals()))
        .filter_map(|l| l.id.map(CoreTerminalId::get))
        .collect()
}

/// The command `layout` holds for terminal `id`.
pub(super) fn saved_held(layout: &SavedLayout, id: u64) -> Option<String> {
    layout
        .workspaces
        .iter()
        .flat_map(|w| w.tabs.iter().flat_map(|t| t.terminals()))
        .find(|l| l.id == Some(CoreTerminalId::from(id)))
        .and_then(|l| l.held.clone())
}

#[test]
fn panic_on_spawn_terminal_contract() {
    let spawner = PanicOnSpawn::default();
    witty_pty::testing::conformance::spawner(&spawner, Some(&spawner.inner));
}
