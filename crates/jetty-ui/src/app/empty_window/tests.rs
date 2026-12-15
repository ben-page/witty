//! The empty window's tests.

use jetty_protocol::{LaunchSpec, ServerMsg, SplitDir, TerminalId, WorkspaceId};

use super::super::test_support::{split, term};
use super::*;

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
    spec.profile = jetty_protocol::WireName::cut("Claude");
    assert_eq!(
        EmptyWindow::attach_new(spec.clone(), Some(WireName::cut("docs"))),
        ClientMsg::SwitchWorkspace {
            to: AttachTo::NewWorkspace {
                cwd_from: None,
                name: Some(jetty_protocol::WireName::cut("docs"))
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
