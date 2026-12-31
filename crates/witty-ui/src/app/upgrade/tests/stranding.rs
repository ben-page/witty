//! After an aborted upgrade, what would leave the window's terminals in a workspace no window shows is held back, and
//! what would not still goes.

use witty_config::WindowMode;
use witty_protocol::{
    OverviewRequest, OverviewTab, OverviewTerminal, OverviewView, OverviewWorkspace, PlacedView,
    TerminalId, WindowId, WorkspaceSummary,
};

use super::*;

/// The workspace [`showing`]'s window shows, one another window shows and one no window shows.
const OWN: u64 = 5;
const SHOWN: u64 = 6;
const DETACHED: u64 = 7;

/// The message saying a tab went to `workspace`.
fn placed_in(workspace: u64) -> ServerMsg {
    ServerMsg::Placed {
        workspace: WorkspaceId::from(workspace),
        name: WireName::cut("docs"),
        what: PlacedView::Moved,
        elsewhere: workspace == SHOWN,
    }
}

/// [`showing`] in window mode `mode`, its upgrade aborted, the Overview open over it. Terminal 1 is the window's own,
/// 3 is in [`SHOWN`] and 4 in [`DETACHED`].
fn aborted(mode: WindowMode) -> ClientApp {
    let mut app = showing();
    app.settings.get_mut().workspaces.window_mode = mode;
    let list =
        [(OWN, true), (SHOWN, true), (DETACHED, false)].map(|(id, shown)| WorkspaceSummary {
            id: WorkspaceId::from(id),
            shown,
            ..WorkspaceSummary::default()
        });
    app.deliver(ServerMsg::Workspaces(list.into()));
    app.open_overview(OverviewRequest::Show);
    let workspaces = [(OWN, 1, true), (SHOWN, 3, true), (DETACHED, 4, false)];
    let mut view = OverviewView::default();
    view.workspaces = workspaces
        .map(|(id, t, shown)| {
            let mut terminal = OverviewTerminal::default();
            terminal.view.id = term(t);
            let mut tab = OverviewTab::default();
            tab.terminals = [terminal].into();
            let mut ws = OverviewWorkspace::default();
            ws.id = WorkspaceId::from(id);
            ws.window = shown.then(|| WindowId::from(id));
            ws.tabs = [tab].into();
            ws
        })
        .into();
    app.deliver(ServerMsg::Overview(view));
    app.deliver(ServerMsg::UpgradeAborted {
        text: WireText::cut("no"),
    });
    app.take_sent();
    app
}

fn raise(workspace: u64) -> ClientMsg {
    ClientMsg::RaiseWorkspace {
        workspace: WorkspaceId::from(workspace),
        activation_token: None,
    }
}

fn reveal(term: TerminalId) -> ClientMsg {
    ClientMsg::Reveal {
        term,
        activation_token: None,
    }
}

/// Whether `msg` went; when it did not, the next frame says why.
fn goes(app: &mut ClientApp, msg: &ClientMsg) -> bool {
    app.notice = None;
    app.send(msg.clone());
    app.poll_upgrade();
    let sent = app.take_sent();
    let said = app.notice.as_ref().map(|(t, _)| t.as_str());
    if sent.is_empty() {
        assert_eq!(said, Some(NO_DETACH), "{msg:?}");
        false
    } else {
        assert_eq!(sent, std::slice::from_ref(msg));
        assert_eq!(said, None, "{msg:?}");
        true
    }
}

#[test]
fn a_raise_that_would_switch_the_window_is_held_back_after_an_abort() {
    for mode in [WindowMode::Switcher, WindowMode::Single] {
        let mut app = aborted(mode);
        assert!(!goes(&mut app, &raise(DETACHED)), "{mode:?}");
        // The list is cut at its cap: one it leaves out may be detached.
        assert!(!goes(&mut app, &raise(99)), "{mode:?}");
        assert!(goes(&mut app, &raise(SHOWN)), "{mode:?}");
        assert!(goes(&mut app, &raise(OWN)), "{mode:?}");
    }
    // The server checks the destination before asking for a new window.
    assert!(goes(&mut aborted(WindowMode::Window), &raise(DETACHED)));
}

#[test]
fn a_reveal_that_would_switch_the_window_is_held_back_after_an_abort() {
    for mode in [WindowMode::Switcher, WindowMode::Single] {
        let mut app = aborted(mode);
        assert!(!goes(&mut app, &reveal(term(4))), "{mode:?}");
        assert!(!goes(&mut app, &reveal(term(9))), "{mode:?}: not listed");
        assert!(goes(&mut app, &reveal(term(3))), "{mode:?}");
        assert!(goes(&mut app, &reveal(term(1))), "{mode:?}");
    }
    assert!(goes(&mut aborted(WindowMode::Window), &reveal(term(4))));
}

/// A reveal may be held back late in a frame, once its activation token arrives: nothing else would draw the notice.
#[test]
fn a_message_held_back_after_an_abort_asks_for_the_frame_that_says_so() {
    let mut app = aborted(WindowMode::Single);
    for _ in 0..10 {
        app.frame(FrameIn::idle());
    }
    assert!(!app.ctx.has_requested_repaint(), "the window is idle");
    app.send(raise(DETACHED));
    assert!(app.ctx.has_requested_repaint());
}

#[test]
fn a_terminal_does_not_move_to_a_new_window_after_an_abort() {
    for mode in [WindowMode::Window, WindowMode::Switcher, WindowMode::Single] {
        let moves = ClientMsg::MoveTerminalToNewWindow { term: term(1) };
        assert!(!goes(&mut aborted(mode), &moves), "{mode:?}");
    }
}

/// Its button would switch the window. The offer's says why it does nothing.
#[test]
fn an_abort_takes_where_a_tab_went_away() {
    for workspace in [SHOWN, DETACHED] {
        let mut app = showing();
        app.settings.get_mut().workspaces.auto_per_repo = true;
        app.deliver(placed_in(workspace));
        app.offer_repo_move(term(1), "/src/repo/.git", "repo");
        app.deliver(ServerMsg::Upgrading);
        app.deliver(ServerMsg::UpgradeAborted {
            text: WireText::cut("no"),
        });
        let up: Vec<_> = app
            .toasts
            .visible(Instant::now())
            .map(|t| t.about)
            .collect();
        assert_eq!(up, [crate::toast::About::Offer(term(1))]);
    }
}

#[test]
fn a_reveal_waiting_for_a_token_still_goes_after_the_overview_closed() {
    for mode in [WindowMode::Window, WindowMode::Switcher, WindowMode::Single] {
        let mut app = aborted(mode);
        let frame = eframe::Frame::_new_kittest();
        let now = Instant::now();
        app.reveal_with_token(crate::raise::Bring::Terminal(term(3)));
        app.reveal_tokens(&frame, now);
        app.close_overview();
        app.take_sent();
        app.raise.toolkit.answered("tok");
        app.reveal_tokens(&frame, now);
        assert_eq!(
            app.take_sent(),
            [ClientMsg::Reveal {
                term: term(3),
                activation_token: witty_protocol::WireToken::try_new("tok").ok(),
            }],
            "{mode:?}"
        );
    }
}
