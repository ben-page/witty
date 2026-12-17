//! The empty window's tests.

use witty_protocol::{LaunchSpec, ServerMsg, SplitDir, TerminalId, WorkspaceId};

use super::super::test_support::{connects_to, split, term};
use super::*;
use crate::conn::{Connection, ServerStart};

#[test]
fn a_workspace_the_server_attaches_closes_the_overlay() {
    let mut app = ClientApp::for_test();
    app.empty = EmptyWindow::new(&AttachTo::Overview);
    app.open_overview(OverviewRequest::Show);
    assert!(app.overview.is_some());
    // Nothing chosen here: the server attaches a workspace (a launch's
    // handoff, the tray's open in single window mode).
    app.inbox.push(ServerMsg::Workspace(split(
        SplitDir::Right,
        term(1),
        term(2),
    )));
    app.drain();
    assert!(app.has_workspace());
    assert!(
        app.overview.is_none(),
        "the workspace shows, not the overlay"
    );
}

#[test]
fn overview_window_has_no_workspace_until_it_attaches() {
    assert!(EmptyWindow::new(&AttachTo::Overview).is_empty());
    for normal in [
        AttachTo::Default,
        AttachTo::Workspace(WorkspaceId::from(2)),
        AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
    ] {
        assert!(!EmptyWindow::new(&normal).is_empty(), "{normal:?}");
    }
    let mut w = EmptyWindow::new(&AttachTo::Overview);
    // Choosing a workspace: the overlay stays until the view arrives.
    assert_eq!(w.close_step(true), CloseStep::WhenAttached);
    assert!(w.is_empty(), "no workspace until its view arrives");
    assert!(w.workspace_arrived(), "the overlay closes with the view");
    assert!(!w.is_empty());
    // A normal window now: closing the overlay keeps the window.
    assert_eq!(w.close_step(false), CloseStep::Overlay);
    assert!(!w.workspace_arrived(), "later views close nothing");

    // A window with no workspace that attached any other way: a normal
    // window, and its view leaves the overlay open.
    let mut w = EmptyWindow::new(&AttachTo::Overview);
    w.connected(&AttachTo::Default);
    assert!(!w.is_empty());
    assert!(!w.workspace_arrived());
    // Attached as asked: still empty until a view arrives.
    let mut w = EmptyWindow::new(&AttachTo::Overview);
    w.connected(&AttachTo::Overview);
    assert!(w.is_empty());
}

/// A window that asked for the Overview is empty only if the connection attached as asked: the connect says which.
#[test]
fn a_window_learns_at_connect_whether_it_is_empty() {
    for (attached, empty) in [(AttachTo::Overview, true), (AttachTo::Default, false)] {
        let mut app = ClientApp::for_test_offline();
        let attach = attached.clone();
        let asked = connects_to(&mut app, move || {
            let (mut conn, _peer) = Connection::pair();
            conn.set_attach(attach.clone());
            conn
        });
        app.reconnect_to(&AttachTo::Overview, ServerStart::IfNoneAnswers);
        assert!(app.empty.is_empty(), "{attached:?}: empty while connecting");
        app.await_connect();
        assert_eq!(asked.lock().unwrap().len(), 1, "{attached:?}");
        assert_eq!(app.empty.is_empty(), empty, "{attached:?}");
    }
}

#[test]
fn closing_an_empty_overview_window_exits() {
    let w = EmptyWindow::new(&AttachTo::Overview);
    assert_eq!(w.close_step(false), CloseStep::Window);
    let normal = EmptyWindow::new(&AttachTo::Default);
    assert_eq!(normal.close_step(false), CloseStep::Overlay);
    assert_eq!(normal.close_step(true), CloseStep::Overlay);
    // A refused choice leaves the overlay open; closing it then exits.
    assert_eq!(w.close_step(true), CloseStep::WhenAttached);
    assert_eq!(w.close_step(false), CloseStep::Window);
}

#[test]
fn attach_here_sends_switch_workspace() {
    let to = AttachTo::Workspace(WorkspaceId::from(4));
    assert_eq!(
        EmptyWindow::attach(to.clone()),
        ClientMsg::SwitchWorkspace { to, launch: None }
    );
}

#[test]
fn new_window_tab_and_workspace_attach_a_new_workspace_in_place() {
    let default = 2;
    for cmd in [Command::NewWindow, Command::NewTab] {
        assert_eq!(attach_new_profile(&cmd, default), Some(2), "{cmd:?}");
    }
    assert_eq!(
        attach_new_profile(&Command::NewTabWith(4), default),
        Some(4)
    );
    for other in [
        Command::NewWorkspace,
        Command::Split(TerminalId::from(1), SplitDir::Right),
        Command::ToggleScratch,
        Command::OpenOverview,
        Command::RenameWorkspace,
        Command::EndWorkspace(WorkspaceId::from(1)),
    ] {
        assert_eq!(attach_new_profile(&other, default), None, "{other:?}");
    }
    let mut spec = LaunchSpec::default();
    spec.profile = witty_protocol::WireName::cut("Claude");
    assert_eq!(
        EmptyWindow::attach_new(spec.clone(), Some(WireName::cut("docs"))),
        ClientMsg::SwitchWorkspace {
            to: AttachTo::NewWorkspace {
                cwd_from: None,
                name: Some(witty_protocol::WireName::cut("docs"))
            },
            launch: Some(spec),
        }
    );
}

#[test]
fn open_overview_toggles_locally() {
    let normal = EmptyWindow::new(&AttachTo::Default);
    assert_eq!(normal.toggle(false), Toggle::Open(OverviewRequest::Show));
    assert_eq!(normal.toggle(true), Toggle::Close(CloseStep::Overlay));
    let empty = EmptyWindow::new(&AttachTo::Overview);
    assert_eq!(empty.toggle(true), Toggle::Close(CloseStep::Window));
}

/// A window with no workspace, its first frame run (nothing sent since).
fn no_workspace() -> ClientApp {
    let mut app = ClientApp::for_test();
    app.settle();
    app.empty = EmptyWindow::new(&AttachTo::Overview);
    app
}

/// The `Sync` id `sent` ends with: the attach's barrier.
fn barrier(sent: &[ClientMsg]) -> u64 {
    match sent.last() {
        Some(ClientMsg::Sync { id }) => *id,
        _ => panic!("no trailing Sync: {sent:?}"),
    }
}

fn switches(sent: &[ClientMsg]) -> usize {
    sent.iter()
        .filter(|m| matches!(m, ClientMsg::SwitchWorkspace { .. }))
        .count()
}

#[test]
fn a_second_new_window_before_the_view_sends_nothing() {
    let mut app = no_workspace();
    app.run(Command::NewWindow);
    app.run(Command::NewWindow);
    let sent = app.take_sent();
    assert!(
        matches!(
            sent.as_slice(),
            [
                ClientMsg::SwitchWorkspace {
                    to: AttachTo::NewWorkspace { .. },
                    launch: Some(_),
                },
                ClientMsg::Sync { .. },
            ]
        ),
        "{sent:?}"
    );
    assert!(app.empty.attaching());
}

#[test]
fn every_choice_waits_for_the_pending_attach() {
    // New Window, New Tab, New Workspace once named, and the Overview's
    // AttachHere: one SwitchWorkspace in all.
    let mut app = no_workspace();
    app.run(Command::NewWindow);
    app.run(Command::NewTab);
    app.start_new_workspace(None);
    app.attach_here(AttachTo::Workspace(WorkspaceId::from(4)));
    let sent = app.take_sent();
    assert_eq!(switches(&sent), 1, "{sent:?}");
    assert_eq!(sent.len(), 2, "{sent:?}");

    // A `Synced` below the attach's barrier keeps the guard.
    let id = barrier(&sent);
    app.deliver(ServerMsg::Synced { id: id - 1 });
    assert!(app.empty.attaching());
    app.attach_here(AttachTo::Workspace(WorkspaceId::from(4)));
    assert_eq!(app.take_sent(), vec![]);

    // A refusal: its notice, then the barrier. The next choice sends again.
    app.deliver(ServerMsg::notice("Not attached"));
    app.deliver(ServerMsg::Synced { id });
    assert!(!app.empty.attaching());
    app.attach_here(AttachTo::Workspace(WorkspaceId::from(4)));
    let sent = app.take_sent();
    assert_eq!(
        sent.first(),
        Some(&ClientMsg::SwitchWorkspace {
            to: AttachTo::Workspace(WorkspaceId::from(4)),
            launch: None,
        }),
        "{sent:?}"
    );
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(barrier(&sent) > id, "the ids keep rising");
    assert!(app.empty.attaching());
}

#[test]
fn the_view_makes_new_window_a_launch() {
    let mut app = no_workspace();
    app.run(Command::NewWindow);
    assert_eq!(switches(&app.take_sent()), 1);
    app.deliver(ServerMsg::Workspace(split(
        SplitDir::Right,
        term(1),
        term(2),
    )));
    assert!(app.has_workspace());
    app.take_sent();
    app.run(Command::NewWindow);
    let sent = app.take_sent();
    assert_eq!(switches(&sent), 0, "{sent:?}");
    assert!(
        app.windows.next_launch_for_test(Some("t".into())).is_some(),
        "a window opens"
    );
}

#[test]
fn a_reconnect_ends_the_guard() {
    let mut app = no_workspace();
    app.run(Command::NewWindow);
    assert!(app.empty.attaching());
    let _peer = app.reconnect();
    assert!(!app.empty.attaching());
}

#[test]
fn a_press_whose_sync_is_not_sent_sets_no_guard() {
    let mut app = no_workspace();
    app.deliver(ServerMsg::Upgrading);
    app.take_sent();
    app.run(Command::NewWindow);
    app.attach_here(AttachTo::Workspace(WorkspaceId::from(4)));
    app.attach_new_here(0, None);
    assert_eq!(app.take_sent(), vec![]);
    assert!(!app.empty.attaching());
}
