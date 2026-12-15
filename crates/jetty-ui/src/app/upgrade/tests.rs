//! Both window sides of an upgrade through the real `ClientApp` (see `test_support`), over a fake
//! [`UpgradePort`]: what the banner offers for an older server, the run and its outcomes, the older
//! server's window under `Upgrading`, `Relaunch` and `UpgradeAborted`, and the text carried across a
//! relaunch.

use std::io;
use std::sync::{Arc, Mutex};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use egui::{Key, OutputCommand};
use jetty_config::{SettingValue, entry};
use jetty_platform::ActivationToken;
use jetty_protocol::{
    AttachTo, ClientMsg, PROTO_VERSION, ServerMsg, SplitDir, TabId, WireName, WirePath, WireText,
    WireVec, WorkspaceId,
};

use super::super::connection::LaunchRequest;
use super::super::link_worker::{Executor, Job, LinkWorker, Reply};
use super::super::test_support::{
    AREA, FakeDesktop, FakeFiles, FrameIn, split, tabs, term, term_view,
};
use super::super::{ClientApp, Confirmed, Dialog, Server};
use crate::banner::BannerAction;
use crate::command::Command;
use crate::conn::{ConnState, ConnectRequest, Connection};
use crate::selection::CopyTarget;
use crate::test_events::{press, text};
use crate::upgrade::{
    ABORTED_CLOSE, ABORTED_TAIL, BUSY, CLIPBOARD_READ_WAIT, CarriedText, NO_DETACH, NO_NEW_WINDOW,
    OVERLAY_TEXT, OVERLAY_TITLE, Relaunch, ServerSeen, TakeOver, UPGRADE_SILENT, UPGRADING,
    UPGRADING_WAIT, UpgradePort, UpgradeUi, failed_text,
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

// What the banner offers: Upgrade… only for a server the keeper lists with a takeover version.

#[test]
fn an_older_server_with_a_takeover_version_offers_upgrade() {
    let fake = FakeUpgrade::with_servers(&[
        ServerSeen {
            pid: 7,
            takeover_proto: 0,
        },
        ServerSeen {
            pid: OLD_PID,
            takeover_proto: 1,
        },
    ]);
    let mut app = refused_by_older(&fake);
    assert_eq!(
        offered(&mut app),
        Some(BannerAction::UpgradeOrLater {
            closes_window: true
        })
    );
    let (text, _) = app.current_banner().expect("a banner");
    assert!(
        text.contains("Upgrade it now (every terminal keeps running)"),
        "{text}"
    );
    // Drawn: the button is there, Restart Now… is not.
    let out = app.frame(FrameIn::idle());
    super::super::test_support::button(&out, "Upgrade…");
    assert!(
        !super::super::test_support::shapes(&out)
            .iter()
            .any(|s| matches!(s, egui::Shape::Text(t) if t.galley.text() == "Restart Now…"))
    );
    // Upgrade… asks first.
    app.banner_clicked(
        BannerAction::UpgradeOrLater {
            closes_window: true,
        },
        true,
        false,
    );
    assert!(matches!(
        app.dialog.as_ref(),
        Some(Dialog::Confirm {
            then: Confirmed::Upgrade,
            ok: "Upgrade",
            ..
        })
    ));
    assert_eq!(
        *fake.ran.lock().unwrap(),
        0,
        "nothing runs before the answer"
    );
}

#[test]
fn without_one_offers_restart_now() {
    // The keeper parents the server, but it speaks no handoff version.
    let fake = FakeUpgrade::with_servers(&[ServerSeen {
        pid: OLD_PID,
        takeover_proto: 0,
    }]);
    let mut app = refused_by_older(&fake);
    assert_eq!(
        offered(&mut app),
        Some(BannerAction::RestartNowOrLater {
            closes_window: true
        })
    );
    // No keeper (or one that does not parent this server): the same.
    let fake = FakeUpgrade::with_servers(&[ServerSeen {
        pid: 7,
        takeover_proto: 1,
    }]);
    let mut app = refused_by_older(&fake);
    assert_eq!(
        offered(&mut app),
        Some(BannerAction::RestartNowOrLater {
            closes_window: true
        })
    );
    // A server that could not be identified is never matched: no keeper is asked.
    let mut app = ClientApp::for_test_offline();
    let (conn, peer) = Connection::pair();
    peer.end(ConnState::Incompatible {
        server_version: "0.0.9".into(),
        server_proto: P - 1,
    });
    app.server = Server::Live(conn);
    app.drain();
    app.poll_upgrade();
    assert_eq!(
        app.banner_action(),
        Some(BannerAction::RestartNowOrLater {
            closes_window: true
        })
    );
}

// The older server's window while the upgrade runs: open dialogs go unanswered and no input is sent.

/// An app showing tab 1 (terminal 1, titled "build") of workspace 5, the keyboard on it.
fn showing() -> ClientApp {
    let mut app = ClientApp::for_test();
    let mut ws = tabs(&[(1, 1), (2, 2)], 0);
    ws.id = WorkspaceId::from(5);
    ws.name = WireName::cut("jetty");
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

/// A dialog's name, and what opens it (whether it opened).
type Opener<'a> = (&'a str, &'a dyn Fn(&mut ClientApp) -> bool);

#[test]
fn upgrading_shows_the_overlay_and_drops_every_dialog_unanswered() {
    let held = |app: &mut ClientApp| {
        app.open_dialog(Dialog::Held {
            term: term(1),
            command: "make deploy".into(),
            label: "Run \"make deploy\" again in build?".into(),
        })
    };
    let end_workspace = |app: &mut ClientApp| {
        app.run(Command::EndWorkspace(WorkspaceId::from(5)));
        app.dialog.is_open()
    };
    let consent = |app: &mut ClientApp| {
        let mut view = jetty_protocol::ConsentView::default();
        view.adapter = WireText::cut("claude_code");
        view.agent_name = WireName::cut("Claude Code");
        app.deliver(ServerMsg::ConsentRequest(view));
        // A second request waits behind the dialog.
        let mut other = jetty_protocol::ConsentView::default();
        other.adapter = WireText::cut("codex");
        app.deliver(ServerMsg::ConsentRequest(other));
        matches!(app.dialog.as_ref(), Some(Dialog::Consent(_)))
    };
    let settings = |app: &mut ClientApp| {
        app.run(Command::OpenSettings);
        let Some(Dialog::Settings(d)) = app.dialog.as_mut() else {
            return false;
        };
        d.draft.set(
            entry("colors.scheme").expect("entry"),
            SettingValue::Str("gruvbox-dark".into()),
        );
        app.preview_settings();
        assert_eq!(app.settings.get().colors.name(), "gruvbox-dark");
        true
    };
    let openers: [Opener<'_>; 4] = [
        ("held", &held),
        ("end workspace", &end_workspace),
        ("consent", &consent),
        ("settings", &settings),
    ];
    for (what, open) in openers {
        let mut app = showing();
        let before = app.settings.get().colors.name().to_owned();
        assert!(open(&mut app), "{what}: the dialog opens");
        app.take_sent();
        app.deliver(ServerMsg::Upgrading);
        assert!(!app.dialog.is_open(), "{what}: the dialog went");
        assert_eq!(app.take_sent(), Vec::new(), "{what}: unanswered");
        assert_eq!(app.take_saved(), Vec::new(), "{what}: nothing saved");
        assert_eq!(
            app.settings.get().colors.name(),
            before,
            "{what}: a previewed setting is put back"
        );
        // The overlay is drawn over the window, the banner is not, and nothing waits to open.
        let out = app.frame(FrameIn::idle());
        super::super::test_support::text(&out, OVERLAY_TITLE);
        super::super::test_support::text(&out, OVERLAY_TEXT);
        assert_eq!(app.current_banner(), None, "{what}");
        assert!(!app.dialog.is_open(), "{what}: no queued request opens");
        assert_eq!(app.take_sent(), Vec::new(), "{what}");
    }
}

#[test]
fn input_after_upgrading_is_not_sent() {
    let mut app = showing();
    // Mid-drag on a selection when the upgrade starts.
    let at = egui::pos2(40.0, 40.0);
    app.press_at(at);
    app.move_to(egui::pos2(120.0, 60.0));
    app.take_sent();
    app.deliver(ServerMsg::Upgrading);
    assert!(app.pointer.selection_drag().is_none(), "the drag ended");
    // Typing, a paste, Enter, a shortcut (New Tab), a click and a command: none of it goes out.
    app.frame(vec![text("rm -rf build"), press(Key::Enter)]);
    app.frame(vec![egui::Event::Paste("make deploy\n".into())]);
    app.frame(vec![crate::test_events::press_with(
        Key::T,
        egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
    )]);
    app.release_at(egui::pos2(120.0, 60.0));
    app.press_at(at);
    app.release_at(at);
    app.run(Command::NewTab);
    app.run(Command::CloseTab(TabId::from(2)));
    app.run(Command::OpenSettings);
    assert_eq!(app.take_sent(), Vec::new());
    assert!(!app.dialog.is_open(), "no dialog opens under the overlay");
    // Closing the window still detaches it: the old server lets `Detach` through.
    app.send(ClientMsg::Detach);
    assert_eq!(app.take_sent(), [ClientMsg::Detach]);

    // The upgrade aborted: the window serves again.
    let mut app = showing();
    app.deliver(ServerMsg::Upgrading);
    app.deliver(ServerMsg::UpgradeAborted {
        text: WireText::cut("The upgrade did not finish."),
    });
    app.frame(vec![text("ls")]);
    assert!(
        app.take_sent()
            .iter()
            .any(|m| matches!(m, ClientMsg::Text { term: t, .. } if *t == term(1))),
        "typing reaches the shell again"
    );
}

// The relaunch.

#[test]
fn a_relaunch_hands_the_new_client_its_target_token_and_clipboard() {
    let fake = FakeUpgrade::default();
    let mut app = showing();
    app.upgrader = Arc::new(fake.clone());
    // What the window copied and selected last, as the server answered it.
    app.selection.copy_requested(CopyTarget::Clipboard);
    app.deliver(ServerMsg::SelectedText {
        text: WireText::cut("first copy"),
    });
    app.selection.copy_requested(CopyTarget::Clipboard);
    app.deliver(ServerMsg::SelectedText {
        text: WireText::cut("copied"),
    });
    app.selection.copy_requested(CopyTarget::Primary);
    app.deliver(ServerMsg::SelectedText {
        text: WireText::cut("selected"),
    });
    app.deliver(ServerMsg::Upgrading);
    app.deliver(ServerMsg::Relaunch {
        exe: WirePath::new("/opt/jetty-new/jetty").expect("a path"),
        args: WireVec::cut(vec![
            WireText::cut("--attach-workspace"),
            WireText::cut("5"),
        ]),
    });
    // The server hangs up after `Relaunch`: the window says nothing of a stopped server meanwhile.
    app.peer().end(ConnState::ServerGone);
    app.drain();
    assert_eq!(app.current_banner(), None);
    assert!(app.upgrade.holds_input());
    // The clipboard, read back, still holds what this window copied: the window owns it.
    app.frame(vec![egui::Event::Paste("copied".into())]);
    let token = ActivationToken::new("tok-relaunch").expect("a token");
    app.relaunch_for_test(Some(token.clone()));
    app.flush_worker();
    assert_eq!(
        *fake.relaunched.lock().unwrap(),
        [Relaunch {
            exe: "/opt/jetty-new/jetty".into(),
            args: vec!["--attach-workspace".into(), "5".into()],
            activation_token: Some(token),
            // The primary selection is never carried: egui cannot read it back to tell who owns it.
            carried: CarriedText {
                clipboard: Some("copied".into()),
                primary: None,
            },
        }]
    );
    // The `exec` failed: the window says why, and takes input again.
    let (text, _) = app.current_banner().expect("a banner");
    assert!(
        text.starts_with("Could not reopen this window as the new version: no exec in a test."),
        "{text}"
    );
    assert!(!app.upgrade.holds_input());
}

// An aborted upgrade, in the old windows (ADR-0037, "Nothing runs unseen").

#[test]
fn upgrade_aborted_shows_the_warning_and_closes_confirm_with_the_list() {
    let mut app = showing();
    app.deliver(ServerMsg::Upgrading);
    let why = "The upgrade to the new build did not finish (an abort injected at state). This window \
               and its terminals stay with the build they run on.";
    app.deliver(ServerMsg::UpgradeAborted {
        text: WireText::cut(why),
    });
    let (warning, action) = app.current_banner().expect("the warning");
    assert_eq!(warning, format!("{why} {ABORTED_TAIL}"));
    assert_eq!(action, BannerAction::None);
    let out = app.frame(FrameIn::idle());
    super::super::test_support::text(&out, &warning);
    app.take_sent();

    // Close Window asks, listing the tabs, and ends the workspace on OK; nothing goes before.
    app.run(Command::CloseWindow);
    let Some(Dialog::Confirm { text, ok, then }) = app.dialog.as_ref() else {
        panic!("a confirmation");
    };
    assert!(text.starts_with(ABORTED_CLOSE), "{text}");
    assert!(
        text.contains("  build\n") && text.contains("  notes\n"),
        "{text}"
    );
    assert_eq!(*ok, "End Workspace");
    assert!(matches!(then, Confirmed::Send(m)
        if m == &[ClientMsg::EndWorkspace { workspace: WorkspaceId::from(5) }]));
    assert_eq!(app.take_sent(), Vec::new(), "no Detach");
    app.close_dialog();

    // Closing an idle tab asks too, naming it.
    app.run(Command::CloseTab(TabId::from(2)));
    let Some(Dialog::Confirm { text, then, .. }) = app.dialog.as_ref() else {
        panic!("a confirmation");
    };
    assert_eq!(text, &format!("{ABORTED_CLOSE} This ends:\n  notes\n"));
    assert!(matches!(then, Confirmed::Send(m)
        if m == &[ClientMsg::CloseTab { tab: TabId::from(2) }]));
    app.close_dialog();
    // So does closing a pane.
    app.run(Command::CloseTerminal(term(1)));
    let Some(Dialog::Confirm { text, then, .. }) = app.dialog.as_ref() else {
        panic!("a confirmation");
    };
    assert_eq!(text, &format!("{ABORTED_CLOSE} This ends:\n  build\n"));
    assert!(matches!(then, Confirmed::Send(m)
        if m == &[ClientMsg::CloseTerminal { term: term(1) }]));
    assert_eq!(app.take_sent(), Vec::new());
}

#[test]
fn new_window_and_detach_are_off_after_an_abort() {
    let mut app = showing();
    app.deliver(ServerMsg::UpgradeAborted {
        text: WireText::cut("The upgrade did not finish."),
    });
    app.run(Command::NewWindow);
    app.run(Command::MoveTabToNewWindow(TabId::from(2)));
    // A window the server asks for does not open either.
    app.deliver(ServerMsg::OpenWindow {
        workspace: WorkspaceId::from(9),
    });
    assert!(
        app.windows
            .next_launch_for_test(Some("tok".into()))
            .is_none(),
        "no window opens"
    );
    assert_eq!(
        app.notice.as_ref().map(|(t, _)| t.as_str()),
        Some(NO_NEW_WINDOW)
    );
    // Close Window does not detach: it asks to end the workspace instead.
    app.run(Command::CloseWindow);
    assert!(app.dialog.is_open());
    assert_eq!(
        app.take_sent(),
        Vec::new(),
        "no MoveTabToNewWindow, no Detach"
    );
    app.close_dialog();
    // Nor does the window's close button: its close is cancelled, and it asks the same.
    let out = app.frame(FrameIn::idle().closing());
    let commands = &out.viewport_output[&egui::ViewportId::ROOT].commands;
    assert!(
        commands.contains(&egui::ViewportCommand::CancelClose),
        "{commands:?}"
    );
    assert!(matches!(
        app.dialog.as_ref(),
        Some(Dialog::Confirm { text, .. }) if text.starts_with(ABORTED_CLOSE)
    ));
    assert!(!app.take_sent().contains(&ClientMsg::Detach));
    app.close_dialog();

    // Nothing else leaves its terminals in a workspace no window shows: moves to another workspace, a tab
    // dropped outside the window, or (switcher mode) a workspace switch.
    app.notice = None;
    app.run(Command::MoveTabToWorkspace(
        TabId::from(2),
        crate::WorkspaceChoice::New,
    ));
    assert_eq!(app.take_sent(), Vec::new(), "no MoveTabToWorkspace");
    app.poll_upgrade();
    assert_eq!(
        app.notice.as_ref().map(|(t, _)| t.as_str()),
        Some(NO_DETACH)
    );
    app.run(Command::MovePaneToWorkspace(
        term(1),
        crate::WorkspaceChoice::New,
    ));
    app.send(ClientMsg::DropTabOutside {
        tab: TabId::from(2),
    });
    app.settings.get_mut().workspaces.window_mode = jetty_config::WindowMode::Switcher;
    app.run(Command::OpenWorkspace(WorkspaceId::from(9)));
    app.run(Command::NewWorkspace);
    app.send(ClientMsg::SwitchWorkspace {
        to: AttachTo::Workspace(WorkspaceId::from(9)),
        launch: None,
    });
    assert_eq!(app.take_sent(), Vec::new(), "no move, drop or switch");
}

// The new build's window: the run and its outcomes.

/// `app.connect` answers each connect with what `next` makes, recording each request's attach and start.
fn connects_to(
    app: &mut ClientApp,
    next: impl Fn() -> Connection + Send + Sync + 'static,
) -> Arc<Mutex<Vec<(AttachTo, crate::conn::ServerStart)>>> {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&asked);
    app.connect = Arc::new(move |req: ConnectRequest| {
        record.lock().unwrap().push((req.attach, req.start));
        Ok(next())
    });
    asked
}

/// A window refused by the older server that has run Upgrade… (confirmed), with `fake`'s outcome held until
/// the returned gate opens.
fn upgrading_from(fake: &FakeUpgrade) -> (ClientApp, Sender<()>) {
    let mut app = refused_by_older(fake);
    offered(&mut app);
    let gate = fake.gated();
    app.start_upgrade();
    (app, gate)
}

#[test]
fn a_failed_upgrade_offers_end_old_terminals_and_keep_old_build() {
    let line = "The new build's server did not take over: an abort injected at state.";
    let fake = FakeUpgrade::with_servers(&[ServerSeen {
        pid: OLD_PID,
        takeover_proto: 1,
    }])
    .will(TakeOver::Failed(line.into()));
    *fake.held.lock().unwrap() = vec!["vim notes.md".into(), "cargo build".into()];
    let (mut app, gate) = upgrading_from(&fake);
    // The older server still serves after the failure: the window reaches it again.
    let asked = connects_to(&mut app, refusing_older);
    assert_eq!(
        app.current_banner(),
        Some((UPGRADING.to_owned(), BannerAction::None)),
        "the banner says the upgrade runs"
    );
    gate.send(()).unwrap();
    app.await_upgrade();
    app.await_connect();
    app.drain();
    assert_eq!(
        *asked.lock().unwrap(),
        [(AttachTo::Default, crate::conn::ServerStart::Never)],
        "it connects as a launch does, never starting a server"
    );
    app.poll_upgrade();
    assert_eq!(
        app.current_banner(),
        Some((failed_text(line), BannerAction::EndOldOrKeep))
    );
    assert_eq!(
        failed_text(line),
        "The new build couldn't take over: an abort injected at state. The old build keeps running \
         its terminals."
    );
    assert_eq!(
        failed_text("the keeper closed the connection"),
        "The new build couldn't take over: the keeper closed the connection. The old build keeps \
         running its terminals."
    );
    let out = app.frame(FrameIn::idle());
    super::super::test_support::button(&out, "End Old Terminals…");
    super::super::test_support::button(&out, "Keep Old Build");

    // End Old Terminals… asks with the list, then stops the older server and starts this version's.
    app.banner_clicked(BannerAction::EndOldOrKeep, true, false);
    let Some(Dialog::Confirm { text, ok, then }) = app.dialog.as_ref() else {
        panic!("a confirmation");
    };
    assert_eq!(
        text,
        "End every terminal of the old build and start this version's server? This ends:\n  vim \
         notes.md\n  cargo build\n"
    );
    assert_eq!(*ok, "End Old Terminals");
    assert!(matches!(then, Confirmed::RestartServer));
    app.close_dialog();

    // Keep Old Build closes this window, detaching nothing (the server never attached it).
    let out = app.pass_in(AREA, 1.0, Vec::new(), |app, _| {
        app.banner_clicked(BannerAction::EndOldOrKeep, false, true);
    });
    let commands = &out.viewport_output[&egui::ViewportId::ROOT].commands;
    assert!(
        commands.contains(&egui::ViewportCommand::Close),
        "{commands:?}"
    );
    assert_eq!(app.take_sent(), Vec::new());
}

#[test]
fn a_failed_upgrade_that_left_this_builds_server_serving_shows_nothing() {
    // Nothing could hand over, so the new server runs plain: the window is welcomed (the starter's exit 1 covers
    // both a failure and no server to take over from).
    let fake = FakeUpgrade::with_servers(&[ServerSeen {
        pid: OLD_PID,
        takeover_proto: 1,
    }])
    .will(TakeOver::Failed(
        "no running server can hand its terminals over".into(),
    ));
    let (mut app, gate) = upgrading_from(&fake);
    connects_to(&mut app, || {
        let (conn, peer) = Connection::pair();
        peer.ready(P);
        conn
    });
    drop(gate);
    app.await_upgrade();
    app.await_connect();
    app.poll_upgrade();
    assert_eq!(app.current_banner(), None);
}

/// The attach and start of each connect a window made.
type Connects = Arc<Mutex<Vec<(AttachTo, crate::conn::ServerStart)>>>;

/// A window refused by the older server, launched for `request`, that ran Upgrade… and had it finish; the
/// recorder holds the connects after it.
fn upgraded_after_launch(request: Option<LaunchRequest>) -> (ClientApp, Connects) {
    let fake = FakeUpgrade::with_servers(&[ServerSeen {
        pid: OLD_PID,
        takeover_proto: 1,
    }])
    .will(TakeOver::Done(
        "The new build took over 3 terminal(s).".into(),
    ));
    let (mut app, gate) = upgrading_from(&fake);
    app.launch_request = request;
    let asked = connects_to(&mut app, || {
        let (conn, peer) = Connection::pair();
        peer.ready(P);
        conn
    });
    drop(gate);
    app.await_upgrade();
    app.await_connect();
    (app, asked)
}

fn request(attach: AttachTo, profile: Option<&str>, overview: bool) -> LaunchRequest {
    LaunchRequest {
        attach,
        launch: profile.map(|name| {
            let mut spec = jetty_protocol::LaunchSpec::default();
            spec.profile = jetty_protocol::WireName::cut(name);
            spec
        }),
        overview: overview.then_some(jetty_protocol::OverviewRequest::Show),
    }
}

#[test]
fn after_an_upgrade_the_window_asks_for_what_it_was_launched_for() {
    use crate::conn::ServerStart::Never;
    let new_workspace = AttachTo::NewWorkspace {
        cwd_from: None,
        name: None,
    };
    let (app, asked) =
        upgraded_after_launch(Some(request(new_workspace.clone(), Some("X"), false)));
    assert_eq!(*asked.lock().unwrap(), [(new_workspace, Never)]);
    assert!(app.overview.is_none());
    assert_eq!(app.current_banner(), None);

    let (_, asked) = upgraded_after_launch(Some(request(AttachTo::Default, None, false)));
    assert_eq!(*asked.lock().unwrap(), [(AttachTo::Default, Never)]);

    let (app, asked) = upgraded_after_launch(Some(request(AttachTo::Overview, None, true)));
    assert_eq!(*asked.lock().unwrap(), [(AttachTo::Overview, Never)]);
    assert!(app.overview.is_some(), "the Overview is open");
}

#[test]
fn after_an_upgrade_the_launch_goes_with_the_attach() {
    let attach = AttachTo::NewWorkspace {
        cwd_from: None,
        name: None,
    };
    let want = request(attach, Some("X"), false);
    let fake = FakeUpgrade::with_servers(&[ServerSeen {
        pid: OLD_PID,
        takeover_proto: 1,
    }])
    .will(TakeOver::Done("done".into()));
    let (mut app, gate) = upgrading_from(&fake);
    app.launch_request = Some(want.clone());
    let sent = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&sent);
    app.connect = Arc::new(move |req: ConnectRequest| {
        record.lock().unwrap().push(req.launch);
        let (conn, peer) = Connection::pair();
        peer.ready(P);
        Ok(conn)
    });
    drop(gate);
    app.await_upgrade();
    app.await_connect();
    assert_eq!(*sent.lock().unwrap(), [want.launch]);
}

#[test]
fn the_launch_request_runs_once() {
    use crate::conn::ServerStart::Never;
    let attach = AttachTo::NewWorkspace {
        cwd_from: None,
        name: None,
    };
    let (mut app, asked) = upgraded_after_launch(Some(request(attach.clone(), Some("X"), false)));
    app.drain();
    app.restart();
    app.await_connect();
    let seen = asked.lock().unwrap().clone();
    assert_eq!(seen[0], (attach, Never));
    assert_eq!(
        seen[1].0,
        AttachTo::Default,
        "a later connect attaches Default"
    );
    assert_eq!(seen.len(), 2);
}

#[test]
fn restart_now_asks_for_what_the_window_was_launched_for() {
    use crate::conn::ServerStart::IfNoneAnswers;
    let attach = AttachTo::NewWorkspace {
        cwd_from: None,
        name: None,
    };
    let mut app = ClientApp::for_test_offline();
    app.server = Server::Live(Connection::pair().0.with_stoppable_server_for_test());
    app.launch_request = Some(request(attach.clone(), Some("X"), false));
    let asked = connects_to(&mut app, Connection::pair_for_test);
    app.restart_server();
    app.await_connect();
    assert_eq!(*asked.lock().unwrap(), [(attach, IfNoneAnswers)]);
    assert!(app.launch_request.is_none(), "used once");
}

/// Once a connection is welcomed the window has attached as it was launched: the request is used up, so a later
/// Restart Now… attaches `Default` and does not run the launch a second time. Until then (an older server's refusal
/// comes in place of `Welcome`) the window keeps it.
#[test]
fn a_welcomed_window_does_not_run_its_launch_again() {
    use crate::conn::ServerStart::IfNoneAnswers;
    let attach = AttachTo::NewWorkspace {
        cwd_from: None,
        name: None,
    };
    let mut app = ClientApp::for_test_offline();
    let (conn, peer) = Connection::pair();
    app.server = Server::Live(conn.with_stoppable_server_for_test());
    app.launch_request = Some(request(attach, Some("X"), false));
    app.drain();
    assert!(app.launch_request.is_some(), "used before the Welcome");
    peer.ready(P);
    app.drain();
    assert!(app.launch_request.is_none(), "kept after the Welcome");

    let asked = connects_to(&mut app, Connection::pair_for_test);
    app.restart_server();
    app.await_connect();
    assert_eq!(*asked.lock().unwrap(), [(AttachTo::Default, IfNoneAnswers)]);
}

#[test]
fn a_restart_that_could_not_stop_the_server_keeps_the_request_for_the_next_try() {
    use crate::conn::ServerStart::IfNoneAnswers;
    let attach = AttachTo::NewWorkspace {
        cwd_from: None,
        name: None,
    };
    let mut app = ClientApp::for_test_offline();
    // A connection with no server process to stop: Restart Now's stop fails.
    app.server = Server::Live(Connection::pair().0);
    app.launch_request = Some(request(attach.clone(), Some("X"), false));
    let asked = connects_to(&mut app, Connection::pair_for_test);
    app.restart_server();
    app.await_connect();
    assert!(matches!(app.server, Server::Failed(_)), "the stop failed");
    assert!(asked.lock().unwrap().is_empty(), "nothing connected");
    app.restart();
    app.await_connect();
    assert_eq!(
        asked.lock().unwrap()[0].0,
        attach,
        "the retry runs the request"
    );
    app.drain();
    app.restart();
    app.await_connect();
    assert_eq!(asked.lock().unwrap()[1], (AttachTo::Default, IfNoneAnswers));
}

#[test]
fn a_window_told_to_show_the_overview_after_an_upgrade_shows_it() {
    let (mut app, asked) = upgraded_after_launch(Some(request(AttachTo::Default, None, false)));
    assert_eq!(asked.lock().unwrap().len(), 1);
    assert!(app.overview.is_none());
    app.deliver(ServerMsg::OverviewRequest(
        jetty_protocol::OverviewRequest::Show,
    ));
    assert!(app.overview.is_some(), "the Overview is open");
}

#[test]
fn another_upgrade_in_progress_offers_try_again() {
    let fake = FakeUpgrade::with_servers(&[ServerSeen {
        pid: OLD_PID,
        takeover_proto: 1,
    }])
    .will(TakeOver::Busy("an upgrade is already in progress".into()));
    let (mut app, gate) = upgrading_from(&fake);
    let asked = connects_to(&mut app, refusing_older);
    drop(gate);
    app.await_upgrade();
    assert_eq!(
        app.current_banner(),
        Some((
            BUSY.to_owned(),
            BannerAction::TryAgainOrLater {
                closes_window: true
            }
        ))
    );
    assert!(asked.lock().unwrap().is_empty(), "it waits for the user");
    // Try Again connects (starting nothing); the server that answers says what to offer.
    app.banner_clicked(
        BannerAction::TryAgainOrLater {
            closes_window: true,
        },
        true,
        false,
    );
    app.await_connect();
    app.drain();
    assert_eq!(
        *asked.lock().unwrap(),
        [(AttachTo::Default, crate::conn::ServerStart::Never)]
    );
    assert_eq!(
        offered(&mut app),
        Some(BannerAction::UpgradeOrLater {
            closes_window: true
        })
    );
}

// The text carried across a relaunch.

#[test]
fn the_clipboard_fd_is_read_and_set_at_start() {
    // What the relaunched window's command line handed over (`--clipboard-fd`, read by `apps/client`).
    let handed = CarriedText::from_bytes(
        &CarriedText {
            clipboard: Some("copied".into()),
            primary: Some("selected".into()),
        }
        .to_bytes(),
    )
    .expect("the bytes read back");
    let mut app = ClientApp::for_test();
    app.upgrade = UpgradeUi::new(Some(handed));
    let out = app.frame(FrameIn::idle());
    let commands = &out.platform_output.commands;
    assert!(
        commands.contains(&OutputCommand::CopyText("copied".into())),
        "{commands:?}"
    );
    assert!(
        commands.contains(&OutputCommand::TextSelectionSettled("selected".into())),
        "{commands:?}"
    );
    // Once: the next frame sets nothing.
    let out = app.frame(FrameIn::idle());
    assert_eq!(out.platform_output.commands, []);
    // Set by this window now: a later relaunch carries it on while the clipboard still holds it.
    assert_eq!(app.upgrade.copied(), Some("copied"));
}

#[test]
fn closing_a_pane_of_a_split_tab_names_its_tab() {
    let mut app = ClientApp::for_test();
    let mut ws = split(SplitDir::Right, term(1), term(2));
    ws.tabs[0].title = WireName::cut("editor");
    app.show(ws);
    app.deliver(ServerMsg::UpgradeAborted {
        text: WireText::cut("x"),
    });
    app.run(Command::CloseTerminal(term(2)));
    let Some(Dialog::Confirm { text, .. }) = app.dialog.as_ref() else {
        panic!("a confirmation");
    };
    assert_eq!(text, &format!("{ABORTED_CLOSE} This ends:\n  editor\n"));
}

// Fix round 1.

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
        exe: WirePath::new("/opt/jetty-new/jetty").expect("a path"),
        args: WireVec::cut(vec![WireText::cut("--overview")]),
    });
}

#[test]
fn a_relaunch_carries_the_clipboard_only_while_this_window_owns_it() {
    // Another program copied since: nothing is carried.
    let fake = FakeUpgrade::default();
    let mut app = showing();
    relaunching(&mut app, &fake, "ours");
    app.frame(vec![egui::Event::Paste("theirs".into())]);
    app.relaunch_for_test(None);
    // No answer from the clipboard (empty, or the window hidden): nothing either.
    let mut app = showing();
    relaunching(&mut app, &fake, "ours");
    app.relaunch_for_test(None);
    // Still ours (egui hands a paste over with `\n` line ends): carried.
    let mut app = showing();
    relaunching(&mut app, &fake, "line one\r\nline two");
    app.frame(vec![egui::Event::Paste("line one\nline two".into())]);
    app.relaunch_for_test(None);
    let carried: Vec<_> = fake
        .relaunched
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.carried.clone())
        .collect();
    assert_eq!(
        carried,
        [
            CarriedText::default(),
            CarriedText::default(),
            CarriedText {
                clipboard: Some("line one\r\nline two".into()),
                primary: None,
            },
        ]
    );
}

/// An old window that copied "ours", got `Relaunch` and has its token, whose clipboard read was asked at the
/// returned moment.
fn waiting_for_the_clipboard(fake: &FakeUpgrade) -> (ClientApp, Instant) {
    let mut app = showing();
    relaunching(&mut app, fake, "ours");
    let mut r = app.upgrade.take_relaunch().expect("a relaunch waits");
    r.token_ready_for_test(None);
    let asked = r.clipboard_asked_at().expect("the clipboard was asked");
    app.upgrade.relaunching(r);
    (app, asked)
}

#[test]
fn a_relaunch_waits_for_the_clipboard_until_its_read_wait() {
    let fake = FakeUpgrade::default();
    let (mut app, asked) = waiting_for_the_clipboard(&fake);
    let r = app.upgrade.take_relaunch().expect("a relaunch waits");
    app.advance_relaunch(
        r,
        asked + CLIPBOARD_READ_WAIT.saturating_sub(Duration::from_millis(1)),
    );
    app.flush_worker();
    assert_eq!(fake.relaunched.lock().unwrap().len(), 0, "still waiting");
    assert!(app.upgrade.holds_input());
    let r = app.upgrade.take_relaunch().expect("it waits on");
    app.advance_relaunch(r, asked + CLIPBOARD_READ_WAIT);
    app.flush_worker();
    let sent = fake.relaunched.lock().unwrap();
    assert_eq!(sent.len(), 1, "the wait passed");
    assert_eq!(sent[0].carried, CarriedText::default());
}

/// `app`'s relaunch gave up its read and failed; its terminal is back in use.
fn failed_after_a_given_up_read(fake: &FakeUpgrade, app: &mut ClientApp, asked: Instant) {
    let r = app.upgrade.take_relaunch().expect("a relaunch waits");
    app.advance_relaunch(r, asked + CLIPBOARD_READ_WAIT);
    app.flush_worker();
    assert_eq!(fake.relaunched.lock().unwrap().len(), 1);
    assert!(!app.upgrade.holds_input(), "the failure ended the overlay");
    // The window reached a server again (the new build's).
    app.server = Server::Live(Connection::pair().0);
    app.take_sent();
}

fn pastes(sent: &[ClientMsg]) -> Vec<&ClientMsg> {
    sent.iter()
        .filter(|m| matches!(m, ClientMsg::Paste { .. }))
        .collect()
}

#[test]
fn a_late_clipboard_answer_after_a_failed_relaunch_reaches_no_terminal() {
    let fake = FakeUpgrade::default();
    let (mut app, asked) = waiting_for_the_clipboard(&fake);
    failed_after_a_given_up_read(&fake, &mut app, asked);
    // The user pastes; egui answers with the relaunch's late answer first.
    app.run(Command::Paste(term(1)));
    app.frame(vec![egui::Event::Paste("old".into())]);
    assert_eq!(pastes(&app.take_sent()), Vec::<&ClientMsg>::new());
    // The one late answer is all that was swallowed.
    app.frame(vec![egui::Event::Paste("second".into())]);
    assert_eq!(pastes(&app.take_sent()).len(), 1);
}

#[test]
fn a_paste_after_the_stale_bound_is_pasted() {
    let fake = FakeUpgrade::default();
    let (mut app, asked) = waiting_for_the_clipboard(&fake);
    failed_after_a_given_up_read(&fake, &mut app, asked);
    app.run(Command::Paste(term(1)));
    app.frame(FrameIn::new(vec![egui::Event::Paste("late".into())]).at(1.0e6));
    let sent = app.take_sent();
    assert_eq!(pastes(&sent).len(), 1);
}

/// An update of terminal 1's 80 × 24 screen, numbered `seq`.
fn update_of_1(seq: u64) -> ServerMsg {
    let mut u = jetty_protocol::TermUpdate::default();
    u.term = term(1);
    u.seq = seq;
    u.cols = 80;
    u.rows = 24;
    u.row_starts = Some(
        (0..24)
            .map(|l| jetty_protocol::Pos::new(jetty_protocol::ScreenView::Primary, l, 0))
            .collect(),
    );
    ServerMsg::TermUpdate(u)
}

#[test]
fn held_acks_pace_and_size_go_out_after_an_abort() {
    // A window that has drawn nothing yet: its refresh rate and pane sizes are still to be sent.
    let mut app = ClientApp::for_test();
    let mut ws = tabs(&[(1, 1)], 0);
    ws.id = WorkspaceId::from(5);
    app.show(ws);
    app.add_term(term(1), term_view(80, 24, 100, 0));
    app.mirror.focus(term(1));
    // An update arrives, then the upgrade starts; the window draws it under the overlay.
    app.deliver(update_of_1(41));
    app.deliver(ServerMsg::Upgrading);
    app.frame(FrameIn::idle().screen(egui::Rect::from_min_size(
        egui::Pos2::ZERO,
        egui::vec2(900.0, 600.0),
    )));
    assert_eq!(app.take_sent(), Vec::new(), "held under the overlay");
    // No user input meanwhile either.
    app.frame(
        FrameIn::new(vec![text("ls"), press(Key::Enter)]).screen(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(900.0, 600.0),
        )),
    );
    assert_eq!(app.take_sent(), Vec::new());
    app.deliver(ServerMsg::UpgradeAborted {
        text: WireText::cut("The upgrade did not finish."),
    });
    app.frame(FrameIn::idle().screen(egui::Rect::from_min_size(
        egui::Pos2::ZERO,
        egui::vec2(900.0, 600.0),
    )));
    let sent = app.take_sent();
    assert!(
        sent.iter()
            .any(|m| matches!(m, ClientMsg::FrameDone { seq: 41, .. })),
        "the held ack goes: {sent:?}"
    );
    assert!(
        sent.iter().any(|m| matches!(m, ClientMsg::Pace { .. })),
        "{sent:?}"
    );
    assert!(
        sent.iter()
            .any(|m| matches!(m, ClientMsg::Resize { term: t, .. } if *t == term(1))),
        "the size it took under the overlay: {sent:?}"
    );
    assert!(
        !sent.iter().any(|m| matches!(
            m,
            ClientMsg::Text { .. } | ClientMsg::Key { .. } | ClientMsg::Paste { .. }
        )),
        "nothing typed under the overlay: {sent:?}"
    );
}

#[test]
fn a_server_gone_under_the_overlay_leaves_it_and_reconnects_without_starting_one() {
    let mut app = showing();
    app.deliver(ServerMsg::Upgrading);
    app.peer().end(ConnState::ServerGone);
    app.drain();
    app.poll_upgrade();
    assert!(!app.upgrade.holds_input(), "the overlay went");
    assert_eq!(
        app.current_banner(),
        Some((
            "The Jetty server stopped.".to_owned(),
            BannerAction::Reconnect
        ))
    );
    // Restart, right after: the keeper may be handing the terminals to the new server; none is started.
    let asked = connects_to(&mut app, || Connection::pair().0);
    app.banner_clicked(BannerAction::Reconnect, true, false);
    app.await_connect();
    assert_eq!(
        *asked.lock().unwrap(),
        [(AttachTo::Default, crate::conn::ServerStart::Never)]
    );
    // Once [`AWAIT_SERVER`] has passed, a reconnect may start one again.
    assert_eq!(
        app.upgrade
            .reconnect_start(std::time::Instant::now() + crate::AWAIT_SERVER),
        crate::conn::ServerStart::IfNoneAnswers
    );
}

/// The bound is measured from the instant the overlay went up, which the test reads from the app: a clock read after
/// `deliver` would trail it on a loaded machine and make the first call land at the bound.
#[test]
fn a_silent_upgrade_leaves_the_overlay_after_its_bound() {
    let mut app = showing();
    app.deliver(ServerMsg::Upgrading);
    let since = app.upgrade.upgrading_since().expect("the overlay is up");
    app.leave_silent_upgrade(since + UPGRADING_WAIT.saturating_sub(Duration::from_millis(1)));
    assert!(app.upgrade.holds_input(), "not yet");
    app.leave_silent_upgrade(since + UPGRADING_WAIT);
    assert!(!app.upgrade.holds_input(), "the overlay went");
    assert_eq!(
        app.notice.as_ref().map(|(t, _)| t.as_str()),
        Some(UPGRADE_SILENT)
    );
    assert_eq!(
        UPGRADING_WAIT,
        Duration::from_secs(30),
        "past the server's 10 + 10 + 2 + 1 s"
    );
    // The window serves again.
    app.frame(vec![text("ls")]);
    assert!(
        app.take_sent()
            .iter()
            .any(|m| matches!(m, ClientMsg::Text { .. }))
    );
}

#[test]
fn no_window_opens_during_an_upgrade() {
    let mut app = showing();
    // Queued just before: dropped with the old server's launches.
    app.deliver(ServerMsg::OpenWindow {
        workspace: WorkspaceId::from(9),
    });
    app.deliver(ServerMsg::Upgrading);
    assert!(
        app.windows
            .next_launch_for_test(Some("tok".into()))
            .is_none()
    );
    // Asked for under the overlay (a menu clicked in its first frame, the server's last word): refused.
    app.run(Command::NewWindow);
    app.queue_launch(crate::WindowTarget::Workspace(WorkspaceId::from(9)));
    assert!(
        app.windows
            .next_launch_for_test(Some("tok".into()))
            .is_none(),
        "a window started now would find no server and start one"
    );
}

#[test]
fn restart_after_a_failed_relaunch_starts_no_server() {
    let fake = FakeUpgrade::default();
    let mut app = showing();
    relaunching(&mut app, &fake, "x");
    app.peer().end(ConnState::ServerGone);
    app.drain();
    app.relaunch_for_test(None);
    app.flush_worker();
    let asked = connects_to(&mut app, || Connection::pair().0);
    app.banner_clicked(BannerAction::Reconnect, true, false);
    app.await_connect();
    assert_eq!(
        *asked.lock().unwrap(),
        [(AttachTo::Default, crate::conn::ServerStart::Never)],
        "the new server may not listen yet"
    );
}

// The relaunch runs on the link worker (ADR-0053).

/// The banner a failed relaunch shows, up to its error's end.
fn relaunch_failure(app: &ClientApp) -> String {
    let (text, _) = app.current_banner().expect("a banner");
    assert!(
        text.starts_with("Could not reopen this window as the new version: "),
        "{text}"
    );
    text
}

#[test]
fn a_relaunch_runs_once_on_the_link_worker_while_the_overlay_waits() {
    let fake = FakeUpgrade::default();
    let gate = fake.relaunch_gated();
    let mut app = showing();
    let (woke_tx, woke) = unbounded();
    app.link_worker = LinkWorker::spawn(
        FakeFiles::with(&[]),
        Arc::new(FakeDesktop::default()),
        false,
        move || {
            let _ = woke_tx.send(());
        },
    );
    relaunching(&mut app, &fake, "x");
    app.relaunch_for_test(None);
    // The worker holds the relaunch: the window waits under the overlay, and its frames run no second one.
    for _ in 0..3 {
        app.frame(vec![]);
    }
    assert!(app.upgrade.holds_input(), "the overlay stays up");
    assert_eq!(app.current_banner(), None);
    gate.send(()).expect("the relaunch waits at its gate");
    woke.recv_timeout(Duration::from_secs(10))
        .expect("the worker answered");
    app.flush_worker();
    assert_eq!(fake.relaunched.lock().unwrap().len(), 1, "it ran once");
    let threads = fake.relaunch_threads.lock().unwrap().clone();
    assert_eq!(threads.len(), 1);
    assert_ne!(
        threads[0],
        thread::current().id(),
        "the relaunch ran on the worker's thread, not the window's"
    );
    // The `exec` failed: the window says why, and serves on.
    let text = relaunch_failure(&app);
    assert!(text.contains("no exec in a test."), "{text}");
    assert!(!app.upgrade.holds_input());
    assert_eq!(
        app.upgrade.reconnect_start(Instant::now()),
        crate::conn::ServerStart::Never
    );
}

#[test]
fn a_relaunch_with_its_link_worker_off_fails_at_once_and_serves_on() {
    let fake = FakeUpgrade::default();
    let mut app = showing();
    app.link_worker = LinkWorker::off();
    relaunching(&mut app, &fake, "x");
    app.relaunch_for_test(None);
    app.flush_worker();
    assert!(
        fake.relaunched.lock().unwrap().is_empty(),
        "never on the window's thread"
    );
    let text = relaunch_failure(&app);
    assert!(
        text.contains("Jetty's link worker is not running."),
        "{text}"
    );
    assert!(!app.upgrade.holds_input());
    assert_eq!(
        app.upgrade.reconnect_start(Instant::now()),
        crate::conn::ServerStart::Never
    );
}

/// An executor that keeps every job and runs none.
struct Keeps(Arc<Mutex<Vec<Job>>>);

impl Executor for Keeps {
    fn run(&mut self, job: Job) -> Result<(), Job> {
        self.0.lock().unwrap().push(job);
        Ok(())
    }
}

#[test]
fn a_relaunch_the_worker_never_answers_fails_after_the_overlays_bound() {
    let fake = FakeUpgrade::default();
    let mut app = showing();
    let kept = Arc::new(Mutex::new(Vec::new()));
    let keeps = Arc::clone(&kept);
    let (replies_tx, replies) = bounded(1);
    app.link_worker = LinkWorker::new(
        Box::new(|_| Some(Box::new(Keeps(Arc::clone(&kept))))),
        Box::new(move |tx| {
            let _ = replies_tx.send(tx);
            Some(Box::new(Keeps(keeps)))
        }),
    );
    let replies: Sender<Reply> = replies.recv().expect("the worker's reply sender");
    relaunching(&mut app, &fake, "x");
    app.relaunch_for_test(None);
    let ticket = match kept.lock().unwrap().as_slice() {
        [Job::Relaunch { ticket, .. }] => ticket.clone(),
        jobs => panic!("the relaunch went to the worker: {jobs:?}"),
    };
    assert!(fake.relaunched.lock().unwrap().is_empty());
    // The older server hangs up meanwhile: the overlay stays, as the `exec` may yet come.
    app.peer().end(ConnState::ServerGone);
    app.drain();
    app.poll_upgrade();
    assert!(app.upgrade.holds_input());
    assert_eq!(app.current_banner(), None);
    let sent = app
        .upgrade
        .relaunch_sent_at()
        .expect("a relaunch in flight");
    app.leave_silent_upgrade(sent + UPGRADING_WAIT.saturating_sub(Duration::from_millis(1)));
    assert!(app.upgrade.holds_input(), "not yet");
    app.leave_silent_upgrade(sent + UPGRADING_WAIT);
    assert!(!app.upgrade.holds_input(), "the overlay went");
    let text = relaunch_failure(&app);
    assert_eq!(
        text,
        "Could not reopen this window as the new version: the relaunch did not run within 30 s. Its \
         terminals run on in the new version; launching Jetty shows them."
    );
    assert!(ticket.cancelled(), "the worker is told not to run it");
    assert_eq!(
        app.upgrade.reconnect_start(Instant::now()),
        crate::conn::ServerStart::Never
    );
    // The worker's answer, after the window gave up on it: only logged.
    replies
        .send(Reply::RelaunchFailed {
            ticket,
            error: "late".into(),
        })
        .expect("the window's channel");
    app.flush_worker();
    assert_eq!(relaunch_failure(&app), text);
}

#[test]
fn a_relaunch_the_window_gave_up_on_never_runs() {
    let fake = FakeUpgrade::default();
    let mut app = showing();
    let (worker, held) = LinkWorker::held(FakeFiles::with(&[]), Arc::new(FakeDesktop::default()));
    app.link_worker = worker;
    relaunching(&mut app, &fake, "x");
    app.relaunch_for_test(None);
    // The worker's launch thread is stuck (a launch's stat on a hung mount) past the bound: the window gives up and
    // serves on.
    let sent = app
        .upgrade
        .relaunch_sent_at()
        .expect("a relaunch in flight");
    app.leave_silent_upgrade(sent + UPGRADING_WAIT);
    assert!(relaunch_failure(&app).contains("the relaunch did not run within 30 s."));
    // A later upgrade's relaunch, over a new connection, is in flight when the worker comes back.
    app.server = Server::Live(Connection::pair().0);
    relaunching(&mut app, &fake, "y");
    app.relaunch_for_test(None);
    assert!(app.upgrade.holds_input());
    assert!(held.run_next(), "the first relaunch's job");
    app.flush_worker();
    assert!(
        fake.relaunched.lock().unwrap().is_empty(),
        "a relaunch the window gave up on never runs"
    );
    assert!(
        app.upgrade.holds_input(),
        "its answer is not the later relaunch's"
    );
    assert_eq!(app.current_banner(), None);
    // The later one runs, and its own failure is told.
    assert!(held.run_next(), "the second relaunch's job");
    app.flush_worker();
    assert_eq!(fake.relaunched.lock().unwrap().len(), 1);
    assert!(!app.upgrade.holds_input());
    assert!(relaunch_failure(&app).contains("no exec in a test."));
}

// The window under the overlay keeps no bookkeeping of what it could not send.

/// A window showing tab 1 that last told the server it was unfocused, under the overlay (`Upgrading`), with focus
/// moved to terminal 2, the window focused and terminal 1 Done: what a frame would report and mark.
fn changed_under_the_overlay() -> ClientApp {
    use jetty_protocol::{StatusView, TerminalView};
    let mut app = showing();
    app.upgrader = Arc::new(FakeUpgrade::default());
    app.frame(FrameIn::idle().focused(false));
    app.take_sent();
    app.deliver(ServerMsg::Upgrading);
    app.mirror.focus(term(2));
    let mut v = TerminalView::default();
    v.id = term(1);
    v.status = StatusView::Done;
    app.mirror.insert_status(v);
    app.frame(FrameIn::idle().focused(true));
    app.frame(FrameIn::idle().focused(true).hidden());
    assert_eq!(
        app.take_sent(),
        Vec::new(),
        "nothing goes under the overlay"
    );
    app
}

#[test]
fn seen_marks_and_focus_reports_under_the_overlay_go_out_after_an_abort() {
    let mut app = changed_under_the_overlay();
    app.deliver(ServerMsg::UpgradeAborted {
        text: WireText::cut("The upgrade did not finish."),
    });
    app.frame(FrameIn::idle().focused(true));
    let sent = app.take_sent();
    assert!(
        sent.contains(&ClientMsg::WindowFocused { focused: true }),
        "{sent:?}"
    );
    assert!(
        sent.iter().any(
            |m| matches!(m, ClientMsg::FocusReport { term: t, focused: true } if *t == term(2))
        ),
        "{sent:?}"
    );
    assert!(
        sent.contains(&ClientMsg::MarkSeen { term: term(1) }),
        "{sent:?}"
    );
}

#[test]
fn a_relaunch_under_the_overlay_sends_no_focus_report_or_seen_mark() {
    let mut app = changed_under_the_overlay();
    app.deliver(ServerMsg::Relaunch {
        exe: WirePath::new("/opt/jetty-new/jetty").expect("a path"),
        args: WireVec::cut(Vec::new()),
    });
    app.frame(FrameIn::idle().focused(true));
    app.frame(FrameIn::idle().focused(true));
    assert_eq!(app.take_sent(), Vec::new());
}

// A connection cut before `Welcome`.

/// A window whose connect answers each request with a connection the server cut with [`ConnState::ServerGone`],
/// after a `Welcome` when `welcomed`; the requests are recorded as [`connects_to`] does.
fn cut_connects(
    app: &mut ClientApp,
    welcomed: bool,
) -> Arc<Mutex<Vec<(AttachTo, crate::conn::ServerStart)>>> {
    connects_to(app, move || {
        let (conn, peer) = Connection::pair();
        if welcomed {
            peer.ready(P);
        }
        peer.end(ConnState::ServerGone);
        conn
    })
}

#[test]
fn a_connection_that_ends_before_welcome_is_tried_again_without_starting_a_server() {
    use crate::conn::ServerStart::{IfNoneAnswers, Never};
    let mut app = ClientApp::for_test_offline();
    let asked = cut_connects(&mut app, false);
    app.restart();
    app.await_connect();
    app.drain();
    app.await_connect();
    app.drain();
    assert_eq!(
        *asked.lock().unwrap(),
        [
            (AttachTo::Default, IfNoneAnswers),
            (AttachTo::Default, Never)
        ]
    );
    // The second cut shows the banner and asks for nothing more.
    assert_eq!(
        app.current_banner(),
        Some((
            "The Jetty server stopped.".to_owned(),
            BannerAction::Reconnect
        ))
    );
    assert_eq!(asked.lock().unwrap().len(), 2);
}

#[test]
fn a_connection_that_ends_after_welcome_is_not_tried_again() {
    let mut app = ClientApp::for_test_offline();
    let asked = cut_connects(&mut app, true);
    app.restart();
    app.await_connect();
    app.drain();
    assert_eq!(asked.lock().unwrap().len(), 1);
    assert_eq!(
        app.current_banner(),
        Some((
            "The Jetty server stopped.".to_owned(),
            BannerAction::Reconnect
        ))
    );
}

// An older server that did not keep the layout closes every window but one.

/// The window's root viewport commands in `out`.
fn viewport_commands(out: &egui::FullOutput) -> Vec<egui::ViewportCommand> {
    out.viewport_output
        .get(&egui::ViewportId::ROOT)
        .map_or_else(Vec::new, |v| v.commands.clone())
}

#[test]
fn an_old_window_told_window_closed_under_the_overlay_exits_without_a_launch_or_a_server() {
    let fake = FakeUpgrade::default();
    let mut app = showing();
    app.upgrader = Arc::new(fake.clone());
    let opened = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&opened);
    app.open_window = Arc::new(move |l: super::super::WindowLaunch| {
        seen.lock().unwrap().push(l.target);
        Ok(())
    });
    let asked = connects_to(&mut app, || Connection::pair().0);
    // A window asked for just before the upgrade, one asked for under the overlay, then the close.
    let peer = app.peer();
    peer.deliver(ServerMsg::OpenWindow {
        workspace: WorkspaceId::from(9),
    });
    peer.deliver(ServerMsg::Upgrading);
    peer.deliver(ServerMsg::OpenWindow {
        workspace: WorkspaceId::from(10),
    });
    peer.deliver(ServerMsg::WindowClosed);
    let out = app.frame(FrameIn::idle());
    assert_eq!(app.conn_state(), Some(ConnState::Closed));
    let commands = viewport_commands(&out);
    assert!(
        commands.contains(&egui::ViewportCommand::Close),
        "the window closes: {commands:?}"
    );
    assert!(
        !commands.contains(&egui::ViewportCommand::CancelClose),
        "nothing holds the close"
    );
    app.exit_within(Duration::from_secs(5));
    assert!(!app.dialog.is_open(), "no confirmation");
    assert_eq!(*opened.lock().unwrap(), [], "no window opened");
    assert_eq!(*asked.lock().unwrap(), [], "no connect, so no server start");
    assert!(
        fake.relaunched.lock().unwrap().is_empty(),
        "no relaunch, so no text carried"
    );
    assert!(
        !app.take_sent()
            .iter()
            .any(|m| matches!(m, ClientMsg::Detach)),
        "the server closed it: nothing to detach from"
    );
}
