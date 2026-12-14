//! The fake keeper and the fixtures the takeover tests share.

use std::os::fd::OwnedFd;
use std::sync::{Arc, Mutex};

use crate::common::TestServer;
use crossbeam_channel::{Sender, unbounded};
use jetty_core::{
    SavedLayout, SavedPane, SavedTab, SavedTerminal, SavedWorkspace, SplitDir,
    TerminalId as CoreTerminalId,
};
use jetty_protocol::TerminalId;
use jetty_pty::testing::ScriptedSpawner;
use jetty_server::{Orphan, TerminalKeeper};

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
    log: Log,
}

impl TerminalKeeper for OrphanKeeper {
    fn register(&self, id: CoreTerminalId, _pid: u32, _fds: (OwnedFd, OwnedFd)) {
        self.log.lock().expect("log").push(Call::Register(id.get()));
    }

    fn close(&self, id: CoreTerminalId) {
        self.log.lock().expect("log").push(Call::Close(id.get()));
    }

    fn take_orphans(&self) -> Vec<Orphan> {
        self.log.lock().expect("log").push(Call::TakeOrphans);
        std::mem::take(&mut *self.orphans.lock().expect("orphans"))
    }

    fn keeps(&self) -> bool {
        true
    }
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
            repo: None,
            tabs: vec![SavedTab {
                id: None,
                tree: SavedPane::Split {
                    dir: SplitDir::Right,
                    ratio: 0.5,
                    a: Box::new(SavedPane::Leaf(saved(5, "/a"))),
                    b: Box::new(SavedPane::Leaf(saved(6, "/b"))),
                },
                focused: 0,
                custom_title: None,
            }],
            active_tab: 0,
            scratch: None,
            shown: false,
        }],
    }
}

/// A server on `state` whose keeper holds orphans `ids`, on `spawner`; the keeper's log and the exit senders.
pub(super) fn start(
    state: &std::path::Path,
    spawner: &Arc<ScriptedSpawner>,
    ids: &[u64],
) -> (TestServer, Log, Vec<Sender<Option<i32>>>) {
    let (held, exits) = orphans(ids);
    let log = Arc::new(Mutex::new(Vec::new()));
    let keeper = Arc::new(OrphanKeeper {
        orphans: Mutex::new(held),
        log: Arc::clone(&log),
    });
    let spawner = Arc::clone(spawner);
    let (server, _unused) = TestServer::scripted_in(state, move |cfg| {
        cfg.keeper = keeper;
        cfg.spawner = spawner;
    });
    (server, log, exits)
}

pub(super) fn calls(log: &Mutex<Vec<Call>>) -> Vec<Call> {
    log.lock().expect("log").clone()
}

/// The held command of terminal `id` in `ws`'s view.
pub(super) fn held_of(ws: &jetty_protocol::WorkspaceView, id: u64) -> Option<String> {
    ws.terminals
        .iter()
        .find(|t| t.id == TerminalId::from(id))
        .expect("the terminal's view")
        .held_command
        .as_ref()
        .map(ToString::to_string)
}
