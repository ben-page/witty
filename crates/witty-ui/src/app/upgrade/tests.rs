//! Both window sides of an upgrade through the real `ClientApp` (see `test_support`), over a fake
//! [`UpgradePort`]: the fake and the helpers the subject files share. The subjects are in their own files:
//! what the banner offers for an older server, the run and its outcomes (`banner_run`); the older server's
//! window under `Upgrading`, `Relaunch` and `UpgradeAborted` (`older_server`), and what would leave its terminals
//! unseen after an abort (`stranding`); and the text carried across a relaunch (`carried_text`).

use std::io;
use std::sync::{Arc, Mutex};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use egui::{Key, OutputCommand};
use witty_config::{SettingValue, entry};
use witty_platform::ActivationToken;
use witty_protocol::{
    AttachTo, ClientMsg, PROTO_VERSION, ServerMsg, SplitDir, TabId, WireName, WirePath, WireText,
    WireVec, WorkspaceId,
};

use super::super::connection::LaunchRequest;
use super::super::link_worker::{Executor, Job, LinkWorker, Reply};
use super::super::test_support::{
    AREA, FakeDesktop, FakeFiles, FrameIn, connects_to, split, tabs, term, term_view,
};
use super::super::{ClientApp, Confirmed, Dialog, Server};
use crate::banner::BannerAction;
use crate::command::Command;
use crate::conn::{ConnState, ConnectRequest, Connection};
use crate::selection::CopyTarget;
use crate::test_events::{press, text};
use crate::upgrade::{
    ABORTED_CLOSE, ABORTED_TAIL, BUSY, CLIPBOARD_READ_WAIT, CarriedText, Copied, Handed, NO_DETACH,
    NO_NEW_WINDOW, OVERLAY_TEXT, OVERLAY_TITLE, Relaunch, ServerSeen, TakeOver, UPGRADE_SILENT,
    UPGRADING, UPGRADING_WAIT, UpgradePort, UpgradeUi, failed_text,
};

const P: u32 = PROTO_VERSION;
/// The older server's pid, as the window pinned it.
const OLD_PID: u32 = 4242;

/// A recording [`UpgradePort`]: answers `servers` and `held_terminals` from its fields, `take_over` with
/// `outcome` (once `gate` lets it go, when set), and records each relaunch (which fails, once `relaunch_gate` lets
/// it go, when set) and the thread it ran on.
#[derive(Clone, Default)]
struct FakeUpgrade {
    servers: Arc<Mutex<Vec<ServerSeen>>>,
    outcome: Arc<Mutex<Option<TakeOver>>>,
    gate: Arc<Mutex<Option<Receiver<()>>>>,
    held: Arc<Mutex<Vec<String>>>,
    relaunched: Arc<Mutex<Vec<Relaunch>>>,
    relaunch_threads: Arc<Mutex<Vec<ThreadId>>>,
    relaunch_gate: Arc<Mutex<Option<Receiver<()>>>>,
    ran: Arc<Mutex<usize>>,
}

impl FakeUpgrade {
    fn with_servers(servers: &[ServerSeen]) -> Self {
        let fake = Self::default();
        *fake.servers.lock().unwrap() = servers.to_vec();
        fake
    }

    fn will(self, outcome: TakeOver) -> Self {
        *self.outcome.lock().unwrap() = Some(outcome);
        self
    }

    /// `take_over` waits until the returned sender sends (or is dropped).
    fn gated(&self) -> Sender<()> {
        let (tx, rx) = bounded(1);
        *self.gate.lock().unwrap() = Some(rx);
        tx
    }

    /// `relaunch` waits until the returned sender sends (or is dropped), at most [`RELAUNCH_GATE_WAIT`].
    fn relaunch_gated(&self) -> Sender<()> {
        let (tx, rx) = bounded(1);
        *self.relaunch_gate.lock().unwrap() = Some(rx);
        tx
    }
}

/// The longest a gated relaunch waits: a window that ran it on its own thread would wait for a gate it cannot open.
const RELAUNCH_GATE_WAIT: Duration = Duration::from_secs(5);

impl UpgradePort for FakeUpgrade {
    fn servers(&self) -> Vec<ServerSeen> {
        self.servers.lock().unwrap().clone()
    }

    fn take_over(&self) -> TakeOver {
        *self.ran.lock().unwrap() += 1;
        let gate = self.gate.lock().unwrap().take();
        if let Some(gate) = gate {
            let _ = gate.recv();
        }
        self.outcome
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| TakeOver::Failed("no outcome".into()))
    }

    fn held_terminals(&self, pid: u32) -> Vec<String> {
        assert_eq!(pid, OLD_PID, "asked about the older server");
        self.held.lock().unwrap().clone()
    }

    fn relaunch(&self, relaunch: Relaunch) -> io::Error {
        let gate = self.relaunch_gate.lock().unwrap().take();
        if let Some(gate) = gate {
            let _ = gate.recv_timeout(RELAUNCH_GATE_WAIT);
        }
        self.relaunch_threads
            .lock()
            .unwrap()
            .push(thread::current().id());
        self.relaunched.lock().unwrap().push(relaunch);
        io::Error::other("no exec in a test")
    }
}

/// A window refused by an older server (protocol `P - 1`) whose pid is [`OLD_PID`], over `fake`.
fn refused_by_older(fake: &FakeUpgrade) -> ClientApp {
    let mut app = ClientApp::for_test_offline();
    app.upgrader = Arc::new(fake.clone());
    app.server = Server::Live(refusing_older());
    app.drain();
    app
}

/// A connection to the older server: pinned at [`OLD_PID`], refused as older.
fn refusing_older() -> Connection {
    let (mut conn, peer) = Connection::pair();
    conn.set_server_pid(OLD_PID);
    peer.end(ConnState::Incompatible {
        server_version: "0.0.9".into(),
        server_proto: P - 1,
    });
    conn
}

impl ClientApp {
    /// Waits for the keeper's answer or the upgrade's end on its background thread, if one is still to come (at
    /// most ten seconds, no sleep), then takes it up as a frame does.
    fn await_upgrade(&mut self) {
        assert!(
            self.upgrade.await_thread(Duration::from_secs(10)),
            "the background thread answers"
        );
        self.poll_upgrade();
    }

    /// The banner's buttons.
    fn banner_action(&self) -> Option<BannerAction> {
        self.current_banner().map(|(_, a)| a)
    }
}

/// The keeper's answer arrives (the window asks in its next frame once it learns the server is older).
fn offered(app: &mut ClientApp) -> Option<BannerAction> {
    assert_eq!(
        app.banner_action(),
        Some(BannerAction::Later {
            closes_window: true
        }),
        "only Later until the keeper answers"
    );
    app.poll_upgrade();
    app.await_upgrade();
    app.banner_action()
}

/// An app showing tab 1 (terminal 1, titled "build") of workspace 5, the keyboard on it.
fn showing() -> ClientApp {
    let mut app = ClientApp::for_test();
    let mut ws = tabs(&[(1, 1), (2, 2)], 0);
    ws.id = WorkspaceId::from(5);
    ws.name = WireName::cut("witty");
    ws.tabs[0].title = WireName::cut("build");
    ws.tabs[1].title = WireName::cut("notes");
    app.show(ws);
    app.add_term(term(1), term_view(80, 24, 100, 0));
    app.add_term(term(2), term_view(80, 24, 100, 0));
    app.mirror.focus(term(1));
    app.settle();
    app.take_sent();
    app
}

/// `app` copied `text` to the clipboard (the server's answer to its copy), then its server sent `Upgrading` and
/// `Relaunch`.
fn relaunching(app: &mut ClientApp, fake: &FakeUpgrade, text: &str) {
    app.upgrader = Arc::new(fake.clone());
    app.selection.copy_requested(CopyTarget::Clipboard);
    app.deliver(ServerMsg::SelectedText {
        text: WireText::cut(text),
    });
    app.deliver(ServerMsg::Upgrading);
    app.deliver(ServerMsg::Relaunch {
        exe: WirePath::new("/opt/witty-new/witty").expect("a path"),
        args: WireVec::cut(vec![WireText::cut("--overview")]),
    });
}

mod banner_run;
mod carried_text;
mod older_server;
mod stranding;
