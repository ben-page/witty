//! The window's connection through its production path: a test app holds a
//! live [`Connection`] over [`Connection::pair`], so `send`, `drain`,
//! `handle` and `conn_state` run as in the window. A message goes in with
//! [`Peer::deliver`] and the frame's own `drain`; what the window sent comes
//! out of [`Peer::sent`].

use std::io;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use egui::OutputCommand;
use jetty_protocol::{
    AttachTo, ClientMsg, LayoutNode, PROTO_VERSION, Pos, ScreenView, ServerMsg, SplitDir,
    TermUpdate, TerminalId, WireText,
};
use jetty_render::ViewKey;

use super::banner::BannerAction;
use super::overview_tests::with_two_cards;
use super::test_support::{AREA, split, term, term_view};
use super::{ClientApp, CopyTarget, Link, session};
use crate::conn::{ConnState, Connection, Peer, UiError};
use crate::overview::Row;
use crate::overview::overlay::OverviewState;
use crate::selection::Selection;

/// An update of `t`'s 80 × 24 screen, numbered `seq`, that the server's caps accept.
fn update(t: TerminalId, seq: u64) -> ServerMsg {
    let mut u = TermUpdate::default();
    u.term = t;
    u.seq = seq;
    u.cols = 80;
    u.rows = 24;
    u.row_starts = (0..24)
        .map(|l| Pos::new(ScreenView::Primary, l, 0))
        .collect();
    ServerMsg::TermUpdate(u)
}

/// The `seq`s the window acknowledged in `sent`, in order.
fn acknowledged(sent: &[ClientMsg]) -> Vec<u64> {
    sent.iter()
        .filter_map(|m| match m {
            ClientMsg::FrameDone { seq, .. } => Some(*seq),
            _ => None,
        })
        .collect()
}

/// Runs a frame that drains what arrived (as `logic` does) and returns the
/// clipboard commands it gave egui.
fn drain_frame(app: &mut ClientApp) -> Vec<OutputCommand> {
    let time = app.ctx.input(|i| i.time) + 1.0;
    let out = app.frame_in(AREA, time, Vec::new(), |app, _| app.drain());
    out.platform_output.commands
}

fn answer(peer: &Peer, text: &str) {
    peer.deliver(ServerMsg::SelectedText {
        text: WireText::try_new(text).expect("within the cap"),
    });
}

#[test]
fn a_message_sent_while_ready_reaches_the_peer_and_one_sent_offline_does_not() {
    let app = ClientApp::for_test();
    let peer = app.peer();
    assert_eq!(app.conn_state(), Some(ConnState::Ready));
    app.send(ClientMsg::Detach);
    assert_eq!(peer.sent(), [ClientMsg::Detach]);

    // The server goes: the link stays, and what is sent goes nowhere.
    peer.end(ConnState::ServerGone);
    app.send(ClientMsg::Detach);
    assert_eq!(app.conn_state(), Some(ConnState::ServerGone));
    assert_eq!(peer.sent(), []);

    // Sent while still connecting: the connection that arrives never hears it.
    let mut app = ClientApp::for_test_offline();
    let (conn, peer) = Connection::pair();
    app.link = Link::Connecting(session::connected(conn));
    app.send(ClientMsg::Detach);
    assert_eq!(app.conn_state(), None);
    app.poll_link();
    peer.ready(PROTO_VERSION);
    assert_eq!(app.conn_state(), Some(ConnState::Ready));
    assert_eq!(
        peer.sent(),
        [],
        "nothing was queued before the link was live"
    );
    app.send(ClientMsg::Detach);
    assert_eq!(peer.sent(), [ClientMsg::Detach]);
}

/// `t`'s row in the open Overview.
fn row_of(app: &ClientApp, t: TerminalId) -> usize {
    app.overview
        .as_ref()
        .expect("open")
        .rows()
        .iter()
        .position(|r| matches!(r, Row::Terminal { id, .. } if *id == t))
        .expect("the terminal's row")
}

/// [`with_two_cards`] with terminal 3 (another workspace's) previewed: the
/// server streams it to the Overview.
fn previewing_three() -> (ClientApp, Peer) {
    let mut app = with_two_cards();
    let peer = app.peer();
    let row = row_of(&app, term(3));
    app.overview.as_mut().expect("open").select(row);
    app.overview_frame(&[], |_| {});
    assert_eq!(
        app.overview.as_ref().and_then(OverviewState::streamed),
        Some(term(3))
    );
    peer.sent();
    (app, peer)
}

/// One way the Overview stops previewing a terminal.
type Stop = fn(&mut ClientApp);

#[test]
fn an_update_for_a_terminal_not_in_view_is_acknowledged_and_dropped() {
    // The preview's terminal: its update goes to the preview, not the window.
    let (mut app, peer) = previewing_three();
    peer.deliver(update(term(3), 1));
    drain_frame(&mut app);
    assert!(app.mirror.term(term(3)).is_none(), "no copy in the window");
    assert!(
        app.overview
            .as_ref()
            .is_some_and(|ov| ov.preview_view.is_some()),
        "the preview shows it"
    );
    app.frame_done(Instant::now());
    assert_eq!(acknowledged(&peer.sent()), [1]);

    // A terminal the Overview stopped previewing (another row selected, or
    // the Overview closed): an update still in flight is dropped, and still
    // acknowledged so the server's pacing goes on.
    let stops: [(&str, Stop); 2] = [
        ("another row", |app| {
            let row = row_of(app, term(1));
            app.overview.as_mut().expect("open").select(row);
            app.overview_frame(&[], |_| {});
        }),
        ("closed", ClientApp::close_overview),
    ];
    for (name, stop) in stops {
        let (mut app, peer) = previewing_three();
        stop(&mut app);
        assert!(
            app.mirror.stopped_previews().contains(&term(3)),
            "{name}: stopped"
        );
        peer.sent();
        peer.deliver(update(term(3), 2));
        drain_frame(&mut app);
        assert!(app.mirror.term(term(3)).is_none(), "{name}: dropped");
        app.frame_done(Instant::now());
        assert_eq!(acknowledged(&peer.sent()), [2], "{name}");
    }
}

#[test]
fn an_update_for_a_terminal_outside_the_workspace_is_kept_until_the_next_view_prunes_it() {
    // Today's behaviour, pinned: with no preview stopped, an update for a
    // terminal the workspace does not show is applied to the window's own
    // copy (its workspace view may not have arrived yet), and acknowledged.
    let mut app = ClientApp::for_test();
    let peer = app.peer();
    let ws = split(SplitDir::Right, term(1), term(2));
    peer.deliver(ServerMsg::Workspace(ws.clone()));
    drain_frame(&mut app);
    peer.deliver(update(term(4), 4));
    drain_frame(&mut app);
    assert!(app.mirror.term(term(4)).is_some(), "kept");
    app.frame_done(Instant::now());
    assert_eq!(acknowledged(&peer.sent()), [4]);
    // The next workspace view without it prunes it, and its renderer state
    // is queued for removal.
    peer.deliver(ServerMsg::Workspace(ws));
    drain_frame(&mut app);
    assert!(
        app.mirror.term(term(4)).is_none(),
        "pruned by the next view"
    );
    assert!(app.removed.contains(&ViewKey::Terminal(term(4))));
}

#[test]
fn a_selected_text_answer_goes_to_the_target_that_asked() {
    let mut app = ClientApp::for_test();
    let peer = app.peer();
    app.show(split(SplitDir::Right, term(1), term(2)));
    app.add_term(term(1), term_view(80, 24, 0, 0));
    let sel = Selection::new(term(1), Pos::default());
    let asks = |app: &mut ClientApp, targets: &[CopyTarget]| {
        for &t in targets {
            app.request_text(&sel, t);
        }
        let sent = peer.sent();
        assert_eq!(sent.len(), targets.len(), "{sent:?}");
        assert!(
            sent.iter()
                .all(|m| matches!(m, ClientMsg::SelectRange { term: t, .. } if *t == term(1)))
        );
    };

    asks(&mut app, &[CopyTarget::Primary, CopyTarget::Clipboard]);
    answer(&peer, "a");
    answer(&peer, "b");
    assert_eq!(
        drain_frame(&mut app),
        [
            OutputCommand::TextSelectionSettled("a".into()),
            OutputCommand::CopyText("b".into())
        ]
    );

    // An empty answer takes its target and sets nothing.
    asks(&mut app, &[CopyTarget::Clipboard, CopyTarget::Primary]);
    answer(&peer, "");
    answer(&peer, "c");
    assert_eq!(
        drain_frame(&mut app),
        [OutputCommand::TextSelectionSettled("c".into())]
    );

    // An answer nobody asked for sets nothing, and takes no later target.
    answer(&peer, "stray");
    assert_eq!(drain_frame(&mut app), []);
    asks(&mut app, &[CopyTarget::Clipboard]);
    answer(&peer, "d");
    assert_eq!(drain_frame(&mut app), [OutputCommand::CopyText("d".into())]);
}

#[test]
fn a_failed_connect_shows_its_reason_and_a_restart_connects_again() {
    let mut app = ClientApp::for_test_offline();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let calls = Arc::new(AtomicUsize::new(0));
    app.connect = {
        let (asked, calls) = (Arc::clone(&asked), Arc::clone(&calls));
        Arc::new(move |req| {
            asked.lock().expect("not poisoned").push(req.attach);
            if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                Err(UiError::StartServer(io::Error::other(
                    "another server uses the state folder",
                )))
            } else {
                Ok(Connection::pair().0)
            }
        })
    };
    // The first connect fails: the banner says why and offers Restart.
    app.restart();
    app.await_connect();
    assert_eq!(
        app.current_banner(),
        Some((
            "Could not start the Jetty server: another server uses the state folder.".into(),
            BannerAction::Reconnect
        ))
    );
    // Restart (the banner's button) connects again.
    app.restart();
    app.await_connect();
    let peer = app.peer();
    assert_eq!(
        app.current_banner().map(|(_, a)| a),
        Some(BannerAction::None),
        "connecting"
    );
    peer.ready(PROTO_VERSION);
    assert_eq!(app.current_banner(), None);
    app.send(ClientMsg::Detach);
    assert_eq!(peer.sent(), [ClientMsg::Detach]);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(
        *asked.lock().expect("not poisoned"),
        [AttachTo::Default, AttachTo::Default]
    );
}

#[test]
fn a_workspace_view_ends_what_pointed_at_a_gone_terminal() {
    let mut app = ClientApp::for_test();
    let peer = app.peer();
    let both = split(SplitDir::Right, term(1), term(2));
    let mut alone = both.clone();
    alone.tabs[0].layout.nodes = [LayoutNode::Leaf(term(1))].into();
    let open_both = |app: &mut ClientApp| {
        peer.deliver(ServerMsg::Workspace(both.clone()));
        peer.deliver(update(term(1), 1));
        peer.deliver(update(term(2), 2));
        drain_frame(app);
        assert!(app.mirror.term(term(2)).is_some());
    };

    // A selection being dragged in terminal 2; then 2 closes.
    open_both(&mut app);
    app.selection = Some(Selection::new(term(2), Pos::default()));
    app.sel_drag = Some(term(2));
    peer.deliver(ServerMsg::Workspace(alone.clone()));
    drain_frame(&mut app);
    assert!(
        app.mirror.term(term(2)).is_none(),
        "its screen is forgotten"
    );
    assert!(app.removed.contains(&ViewKey::Terminal(term(2))));
    assert!(app.selection.is_none(), "the selection ends");
    assert!(app.sel_drag.is_none(), "the drag ends");

    // A selection in the terminal that stays is kept.
    open_both(&mut app);
    app.selection = Some(Selection::new(term(1), Pos::default()));
    peer.deliver(ServerMsg::Workspace(alone.clone()));
    drain_frame(&mut app);
    assert!(app.selection.is_some(), "terminal 1 is still shown");

    // Select mode in terminal 2; then 2 closes: the view leaves it on (today's
    // timing, ruling T4-b), and the next frame's keys end it, with its
    // selection.
    open_both(&mut app);
    app.mirror.focus(term(2));
    app.enter_select_mode(term(2));
    assert!(app.select.is_some(), "select mode is on");
    peer.deliver(ServerMsg::Workspace(alone));
    drain_frame(&mut app);
    assert!(app.select.is_some(), "the view alone does not end it");
    app.key_frame(Vec::new());
    assert!(app.select.is_none(), "select mode ends");
    assert!(app.selection.is_none());
}
