//! A server takes over the terminals a crashed server left with the keeper (ADR-0037, fallback step 3,
//! "Processes only"): each in the place the last saved layout gives its id, the rest in a workspace named
//! "Recovered", none registered again, each closed in the keeper when it ends. A fake keeper hands out orphans
//! with stand-in descriptors, on scripted terminals.
#![allow(clippy::expect_used)]

mod common;

use std::os::fd::OwnedFd;
use std::sync::{Arc, Mutex};

use common::{TestServer, attach_with, leaves, poll_until, script};
use crossbeam_channel::{Sender, unbounded};
use jetty_core::{
    LayoutStore, SavedLayout, SavedPane, SavedTab, SavedTerminal, SavedWorkspace, SplitDir,
    TerminalId as CoreTerminalId,
};
use jetty_persist::JsonLayoutStore;
use jetty_protocol::{AttachTo, ClientMsg, TerminalId};
use jetty_pty::testing::ScriptedSpawner;
use jetty_server::{Orphan, TerminalKeeper};

/// What the keeper is asked, shared with the test.
type Log = Arc<Mutex<Vec<Call>>>;

/// What the keeper was asked, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Call {
    Register(u64),
    Close(u64),
    TakeOrphans,
}

/// A keeper holding orphans for the server it starts, and recording what it is asked.
struct OrphanKeeper {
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
fn null() -> OwnedFd {
    std::fs::File::open("/dev/null").expect("/dev/null").into()
}

/// Orphans `ids`, and the senders of their exit codes.
fn orphans(ids: &[u64]) -> (Vec<Orphan>, Vec<Sender<Option<i32>>>) {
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

fn saved(id: u64, cwd: &str) -> SavedTerminal {
    SavedTerminal {
        id: Some(CoreTerminalId::from(id)),
        cwd: Some(cwd.into()),
        title: format!("saved {id}"),
        command: vec!["htop".into()],
        ..SavedTerminal::default()
    }
}

/// Workspace "work": one tab split between saved terminals 5 and 6.
fn layout() -> SavedLayout {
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
fn start(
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

fn calls(log: &Mutex<Vec<Call>>) -> Vec<Call> {
    log.lock().expect("log").clone()
}

#[test]
fn orphans_are_taken_over_in_their_saved_places_and_the_rest_recovered() {
    let state = tempfile::tempdir().expect("state dir");
    JsonLayoutStore::new(state.path())
        .save(&layout())
        .expect("save");
    let spawner = ScriptedSpawner::new();
    let (server, log, _exits) = start(state.path(), &spawner, &[5, 9]);

    // A plain attach shows the saved workspace: terminal 5 in its place, a fresh shell where 6 was.
    let mut c = server.connect();
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    assert_eq!(ws.name.as_str(), "work");
    let panes = leaves(&ws.tabs[0]);
    assert_eq!(panes[0], 5, "taken over in place, under its own id");
    assert_eq!(panes[1], 6, "a fresh shell, under its saved id");
    let five = ws
        .terminals
        .iter()
        .find(|t| t.id == TerminalId::from(5))
        .expect("terminal 5's view");
    assert!(five.held_command.is_none(), "its program still runs");
    assert_eq!(spawner.adopted(), [5, 9].map(CoreTerminalId::from));
    assert_eq!(spawner.specs().len(), 1, "one shell started, for 6's place");

    // Its output reaches the window.
    script(&spawner, 5).output(b"still here");
    c.wait_screen(5, "still here");

    // The one no leaf names is in "Recovered", detached.
    c.wait_until("the workspace list", |c| {
        c.workspaces.as_ref().is_some_and(|l| l.len() == 2)
    });
    let recovered = c
        .workspaces
        .as_ref()
        .and_then(|l| l.iter().find(|w| w.name.as_str() == "Recovered").cloned())
        .expect("a Recovered workspace");
    assert!(!recovered.shown);
    let mut other = attach_with(&server, AttachTo::Workspace(recovered.id));
    let ws = other.wait_workspace(|w| !w.tabs.is_empty());
    let tabs: Vec<Vec<u64>> = ws.tabs.iter().map(leaves).collect();
    assert_eq!(tabs, [vec![9]]);

    // Asked once, and nothing taken over is registered again (the keeper moved them to this server).
    let log = calls(&log);
    assert_eq!(log.iter().filter(|c| **c == Call::TakeOrphans).count(), 1);
    assert!(
        !log.iter().any(|c| matches!(c, Call::Register(_))),
        "{log:?}"
    );
}

#[test]
fn a_terminal_taken_over_is_closed_in_the_keeper_however_it_ends() {
    let state = tempfile::tempdir().expect("state dir");
    JsonLayoutStore::new(state.path())
        .save(&layout())
        .expect("save");
    let spawner = ScriptedSpawner::new();
    let (server, log, exits) = start(state.path(), &spawner, &[5, 9]);
    let mut c = server.connect();
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    let fresh = leaves(&ws.tabs[0])[1];

    // Closed by the user: closed in the keeper, then killed.
    c.send(&ClientMsg::CloseTerminal {
        term: TerminalId::from(5),
    });
    poll_until("5 closed in the keeper", || {
        calls(&log).contains(&Call::Close(5))
    });
    assert_eq!(script(&spawner, 5).kills(), 1);

    // Its program exits by itself, with the code the keeper reports: closed in the keeper once.
    exits[1].send(Some(3)).expect("send");
    poll_until("9 closed in the keeper", || {
        calls(&log).contains(&Call::Close(9))
    });
    let log = calls(&log);
    for t in [5, 9] {
        assert_eq!(
            log.iter().filter(|c| **c == Call::Close(t)).count(),
            1,
            "{log:?}"
        );
    }
    assert!(!log.contains(&Call::Close(fresh)), "{log:?}");
}

#[test]
fn an_orphan_that_cannot_be_taken_over_is_closed_in_the_keeper() {
    let state = tempfile::tempdir().expect("state dir");
    JsonLayoutStore::new(state.path())
        .save(&layout())
        .expect("save");
    let spawner = ScriptedSpawner::new();
    spawner.refuse_adoption(CoreTerminalId::from(5));
    let (server, log, _exits) = start(state.path(), &spawner, &[5]);
    let mut c = server.connect();
    // Its leaf is gone; the fresh shell in 6's place stays.
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    assert_eq!(ws.name.as_str(), "work");
    assert_eq!(leaves(&ws.tabs[0]).len(), 1);
    assert!(!leaves(&ws.tabs[0]).contains(&5));
    // So its program gets its hangup, rather than running unseen.
    assert!(calls(&log).contains(&Call::Close(5)));
}

#[test]
fn without_a_saved_layout_every_orphan_is_recovered() {
    let state = tempfile::tempdir().expect("state dir");
    let spawner = ScriptedSpawner::new();
    let (server, _log, _exits) = start(state.path(), &spawner, &[3, 4]);
    let mut c = server.connect();
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    assert_eq!(ws.name.as_str(), "Recovered");
    let tabs: Vec<Vec<u64>> = ws.tabs.iter().map(leaves).collect();
    assert_eq!(tabs, [vec![3], vec![4]]);
    assert!(spawner.specs().is_empty(), "no shell started");
}

/// The held command of terminal `id` in `ws`'s view.
fn held_of(ws: &jetty_protocol::WorkspaceView, id: u64) -> Option<String> {
    ws.terminals
        .iter()
        .find(|t| t.id == TerminalId::from(id))
        .expect("the terminal's view")
        .held_command
        .as_ref()
        .map(ToString::to_string)
}

/// A restored shell holding a command (6, which ran `htop`) whose server ends without a save, taken over by the next
/// server as an orphan under the same saved layout: pins that the held command is lost, a bug (#576). When #576 is
/// fixed, flip the last assertion to expect `htop` offered again.
#[test]
fn a_held_command_after_a_second_crash() {
    let state = tempfile::tempdir().expect("state dir");
    JsonLayoutStore::new(state.path())
        .save(&layout())
        .expect("save");
    // The first server restores the layout: 6 is a fresh shell holding `htop`.
    {
        let spawner = ScriptedSpawner::new();
        let (mut server, _log, _exits) = start(state.path(), &spawner, &[5]);
        let mut c = server.connect();
        let ws = c.wait_workspace(|w| !w.tabs.is_empty());
        assert_eq!(held_of(&ws, 6).as_deref(), Some("htop"));
        // It ends without saving what it held: the file is the layout the crash found.
        server.stop();
        server.wait_exit();
    }
    JsonLayoutStore::new(state.path())
        .save(&layout())
        .expect("save");
    // The second server takes that shell over as an orphan.
    let spawner = ScriptedSpawner::new();
    let (server, _log, _exits) = start(state.path(), &spawner, &[5, 6]);
    let mut c = server.connect();
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    assert_eq!(leaves(&ws.tabs[0]), [5, 6], "both taken over in place");
    assert_eq!(spawner.adopted(), [5, 6].map(CoreTerminalId::from));
    // Observed: the command the first server held for 6 is not offered again. A terminal taken over holds nothing (its
    // program is taken to still run), and here its shell had never run the command.
    assert_eq!(held_of(&ws, 6), None);
}
