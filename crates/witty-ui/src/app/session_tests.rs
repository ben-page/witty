//! The window's connection through its production path: a test app holds a
//! live [`Connection`] over [`Connection::pair`], so `send`, `drain`,
//! `handle` and `conn_state` run as in the window. A message goes in with
//! [`Peer::deliver`] and the frame's own `drain`; what the window sent comes
//! out of [`Peer::sent`].

use std::io;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use egui::{OutputCommand, pos2};
use witty_config::SettingValue;
use witty_protocol::{
    AttachTo, ClientMsg, LayoutNode, MouseKind, MouseMode, PROTO_VERSION, Pos, PosRange,
    ScreenView, ServerMsg, SplitDir, TermUpdate, TerminalId, WireText, WorkspaceId,
};
use witty_render::ViewKey;

use super::overview_tests::with_two_cards;
use super::panes::pane_lane;
use super::test_support::{AREA, FrameIn, SavesTo, split, term, term_view, with_scratch};
use super::{ClientApp, Server, WindowLaunch, WindowTarget, connection};
use crate::banner::BannerAction;
use crate::command::Command;
use crate::conn::{ConnState, Connection, Peer, UiError};
use crate::key_mode::KeyMode;
use crate::overview::Row;
use crate::overview::overlay::OverviewState;
use crate::panes::panel_edge;
use crate::scrollbar::{Scrollback, thumb};
use crate::selection::{CopyTarget, SelKind, Selection};

/// An update of `t`'s 80 × 24 screen, numbered `seq`, that the server's caps accept.
fn update(t: TerminalId, seq: u64) -> ServerMsg {
    let mut u = TermUpdate::default();
    u.term = t;
    u.seq = seq;
    u.cols = 80;
    u.rows = 24;
    u.row_starts = Some(
        (0..24)
            .map(|l| Pos::new(ScreenView::Primary, l, 0))
            .collect(),
    );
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
    let out = app.pass_in(AREA, time, Vec::new(), |app, _| app.drain());
    out.platform_output.commands
}

fn answer(peer: &Peer, text: &str) {
    peer.deliver(ServerMsg::SelectedText {
        text: WireText::try_new(text).expect("within the cap"),
    });
}

#[test]
fn a_message_sent_while_ready_reaches_the_peer_and_one_sent_offline_does_not() {
    let mut app = ClientApp::for_test();
    let peer = app.peer();
    assert_eq!(app.conn_state(), Some(ConnState::Ready));
    app.send(ClientMsg::Detach);
    assert_eq!(peer.sent(), [ClientMsg::Detach]);

    // The server goes: the connection stays, and what is sent goes nowhere.
    peer.end(ConnState::ServerGone);
    app.send(ClientMsg::Detach);
    // The window takes the end in-band, as its frame's drain does.
    app.drain();
    assert_eq!(app.conn_state(), Some(ConnState::ServerGone));
    assert_eq!(peer.sent(), []);

    // Sent while still connecting: the connection that arrives never hears it.
    let mut app = ClientApp::for_test_offline();
    let (conn, peer) = Connection::pair();
    app.server = Server::Connecting(connection::connected(conn));
    app.send(ClientMsg::Detach);
    assert_eq!(app.conn_state(), None);
    app.poll_server();
    peer.ready(PROTO_VERSION);
    assert_eq!(app.conn_state(), Some(ConnState::Ready));
    assert_eq!(
        peer.sent(),
        [],
        "nothing was queued before the connection was live"
    );
    app.send(ClientMsg::Detach);
    assert_eq!(peer.sent(), [ClientMsg::Detach]);
}

/// The window's root viewport commands in `out`.
fn viewport_commands(out: &egui::FullOutput) -> Vec<egui::ViewportCommand> {
    out.viewport_output
        .get(&egui::ViewportId::ROOT)
        .map_or_else(Vec::new, |v| v.commands.clone())
}

/// A `WindowClosed` straight after an `OpenWindow`, both arrived since the
/// last drain: the end is the window's only once the drain handled what came
/// before it, so the window closes and the `OpenWindow` is still carried out
/// (its launch opens on the way out, as `on_exit` flushes it).
#[test]
fn an_open_window_before_window_closed_is_carried_out() {
    let opened = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&opened);
    let mut app = ClientApp::for_test();
    app.open_window = Arc::new(move |l: WindowLaunch| {
        seen.lock().expect("lock").push(l.target);
        Ok(())
    });
    let peer = app.peer();
    peer.deliver(ServerMsg::OpenWindow {
        workspace: WorkspaceId::from(7),
    });
    peer.deliver(ServerMsg::WindowClosed);
    // An end state is the channel's last item: the window reads no end before the drain takes the OpenWindow.
    assert_eq!(
        app.conn_state(),
        Some(ConnState::Ready),
        "the end is not the window's before the drain took what came first"
    );
    let out = app.frame(FrameIn::idle());
    assert_eq!(app.conn_state(), Some(ConnState::Closed));
    assert!(
        viewport_commands(&out).contains(&egui::ViewportCommand::Close),
        "the window closes"
    );
    app.flush_launches(super::windows::LAUNCH_EXIT_WAIT);
    assert_eq!(
        *opened.lock().expect("lock"),
        [WindowTarget::Workspace(WorkspaceId::from(7))],
        "the OpenWindow was carried out"
    );
}

/// An incompatible server's refusal, taken in-band, leaves the window its
/// connection, so Restart Now can still stop that server and connect again.
#[test]
fn an_incompatible_end_taken_in_band_can_restart_the_server() {
    let mut app = ClientApp::for_test();
    app.peer().end(ConnState::Incompatible {
        server_version: "0.9.0".into(),
        server_proto: PROTO_VERSION - 1,
    });
    app.drain();
    assert!(matches!(
        app.server,
        Server::Ended(_, ConnState::Incompatible { .. })
    ));
    app.restart_server();
    assert!(
        matches!(app.server, Server::Connecting(_)),
        "the ended connection went to the restart"
    );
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
    app.frame(FrameIn::new(vec![]).after(0.1));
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
            .is_some_and(|ov| ov.screen(None).is_some()),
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
            app.frame(FrameIn::new(vec![]).after(0.1));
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
            "Could not start the Witty server: another server uses the state folder.".into(),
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
    alone.tabs[0].layout_mut().expect("terminal tab").nodes = [LayoutNode::Leaf(term(1))].into();
    let open_both = |app: &mut ClientApp| {
        peer.deliver(ServerMsg::Workspace(both.clone()));
        peer.deliver(update(term(1), 1));
        peer.deliver(update(term(2), 2));
        drain_frame(app);
        assert!(app.mirror.term(term(2)).is_some());
    };

    // A selection being dragged in terminal 2; then 2 closes.
    open_both(&mut app);
    app.selection
        .set(Some(Selection::new(term(2), Pos::default())));
    app.pointer.start_selection_drag(term(2));
    peer.deliver(ServerMsg::Workspace(alone.clone()));
    drain_frame(&mut app);
    assert!(
        app.mirror.term(term(2)).is_none(),
        "its screen is forgotten"
    );
    assert!(app.removed.contains(&ViewKey::Terminal(term(2))));
    assert!(app.selection.current().is_none(), "the selection ends");
    assert!(app.pointer.selection_drag().is_none(), "the drag ends");

    // A selection in the terminal that stays is kept.
    open_both(&mut app);
    app.selection
        .set(Some(Selection::new(term(1), Pos::default())));
    peer.deliver(ServerMsg::Workspace(alone.clone()));
    drain_frame(&mut app);
    assert!(app.selection.is_some(), "terminal 1 is still shown");

    // Select mode in terminal 2; then 2 closes: the view's own frame ends it,
    // with its selection.
    open_both(&mut app);
    app.mirror.focus(term(2));
    app.enter_select_mode(term(2));
    assert!(matches!(app.mode, KeyMode::Select(_)), "select mode is on");
    peer.deliver(ServerMsg::Workspace(alone));
    drain_frame(&mut app);
    assert!(matches!(app.mode, KeyMode::Normal), "select mode ends");
    assert!(app.selection.current().is_none());
}

/// A window in switcher mode whose workspace ended is sent a view of another workspace: every terminal it showed is
/// gone at once, and the window stays open on the new view.
#[test]
fn a_view_of_another_workspace_after_every_shown_terminal_ended_shows_it_in_place() {
    let mut app = ClientApp::for_test();
    let peer = app.peer();
    let both = split(SplitDir::Right, term(1), term(2));
    peer.deliver(ServerMsg::Workspace(both.clone()));
    peer.deliver(update(term(1), 1));
    peer.deliver(update(term(2), 2));
    drain_frame(&mut app);
    assert!(app.mirror.term(term(2)).is_some());
    app.selection
        .set(Some(Selection::new(term(1), Pos::default())));

    let mut other = both;
    other.id = WorkspaceId::from(9);
    other.tabs[0].layout_mut().expect("terminal tab").nodes = [LayoutNode::Leaf(term(3))].into();
    peer.deliver(ServerMsg::Workspace(other));
    let out = app.frame(FrameIn::idle());

    assert_eq!(
        app.mirror.workspace().map(|w| w.id),
        Some(WorkspaceId::from(9))
    );
    for t in [term(1), term(2)] {
        assert!(app.mirror.term(t).is_none(), "its screen is forgotten");
        assert!(app.removed.contains(&ViewKey::Terminal(t)));
    }
    assert!(app.selection.current().is_none(), "the selection ends");
    assert!(
        !viewport_commands(&out).contains(&egui::ViewportCommand::Close),
        "the window stays open"
    );
    assert_eq!(app.conn_state(), Some(ConnState::Ready));
    assert!(!any_sent(&peer.sent(), |m| matches!(m, ClientMsg::Detach)));
}

/// What a drag or a held press left behind after a reconnect, as the window
/// shows it to the new server: the same split (terminal 1 scrolled back with
/// its activity panel open, terminal 2 reporting the mouse) and the new
/// server's end, which has only what the frame showing the split sent.
fn reconnected_while(hold: impl FnOnce(&mut ClientApp)) -> (ClientApp, Peer) {
    let shown = |app: &mut ClientApp| {
        app.show(split(SplitDir::Down, term(1), term(2)));
        app.add_term(term(1), term_view(80, 24, 100, 0));
        let mut v = term_view(80, 24, 0, 0);
        v.modes.mouse = MouseMode::Motion;
        app.add_term(term(2), v);
        app.open_panel(term(1));
        // Positions are read from the layout a frame draws. Not `settle`: after the
        // reconnect, what the frame sends is what the cases check.
        app.frame(FrameIn::idle());
    };
    let mut app = ClientApp::for_test();
    shown(&mut app);
    hold(&mut app);
    let peer = app.reconnect();
    shown(&mut app);
    (app, peer)
}

/// `term`'s scrollbar thumb as its screen is now.
fn thumb_of(app: &ClientApp, t: TerminalId) -> egui::Rect {
    let (inner, outer) = app.pane_rects(t);
    let v = app.mirror.term(t).expect("a screen");
    let sb = Scrollback {
        rows: v.grid.rows(),
        history: v.history,
        offset: v.viewport_offset,
    };
    thumb(pane_lane(inner, outer).expect("a lane"), &sb).expect("a thumb")
}

/// `t`'s activity panel drag handle.
fn panel_edge_of(app: &ClientApp, t: TerminalId) -> egui::Rect {
    panel_edge(app.panel_rect(t), app.settings.get().activity_panel.side)
}

/// Whether `sent` holds a message `is` matches.
fn any_sent(sent: &[ClientMsg], is: impl Fn(&ClientMsg) -> bool) -> bool {
    sent.iter().any(is)
}

/// A panel-edge drag: the width it reached is the window's, saved once as its
/// release would save it; the drag itself is over.
fn reconnect_mid_panel_drag() -> Vec<String> {
    let mut wrong = Vec::new();
    let (mut app, _) = reconnected_while(|app| {
        let e = panel_edge_of(app, term(1));
        app.press_at(e.center());
        app.move_to(pos2(650.0, e.center().y));
    });
    let saved = app.take_saved();
    if saved
        != [ClientApp::catalogue_edit(
            "activity_panel.width_px",
            &SettingValue::Float(550.0),
        )]
    {
        wrong.push(format!("panel: the dragged width is saved once: {saved:?}"));
    }
    let y = panel_edge_of(&app, term(1)).center().y;
    app.move_to(pos2(500.0, y));
    app.release_at(pos2(500.0, y));
    let width = app.settings.get().activity_panel.width_px;
    let saved = app.take_saved();
    if (width - 550.0).abs() > f32::EPSILON || !saved.is_empty() {
        wrong.push(format!(
            "panel: the drag went on: width {width}, saved {saved:?}"
        ));
    }
    wrong
}

/// The scratch terminal's edge drag: the height it reached is saved, as its
/// release would save it, and the drag is over: a move and the release after
/// the reconnect change the height no more and save nothing again.
fn reconnect_mid_scratch_edge_drag() -> Vec<String> {
    let (to_store, saved_states) = crossbeam_channel::unbounded();
    let mut app = ClientApp::for_test();
    app.client_state_store = Arc::new(SavesTo(Mutex::new(to_store)));
    let shown = |app: &mut ClientApp| {
        app.show(with_scratch(
            split(SplitDir::Down, term(1), term(2)),
            term(9),
        ));
        app.add_term(term(9), term_view(80, 10, 0, 0));
        // Positions are read from the layout a frame draws.
        app.settle();
        app.mirror
            .scratch_rect()
            .expect("the scratch terminal is shown")
    };
    let scratch = shown(&mut app);
    app.press_at(pos2(10.0, scratch.bottom() - 1.0));
    app.move_to(pos2(10.0, scratch.bottom() + 60.0));
    let dragged = app.client_state.scratch_height();
    app.reconnect();
    let mut wrong = Vec::new();
    let saved = saved_states
        .recv_timeout(Duration::from_secs(10))
        .map(|s| s.scratch_height());
    if saved != Ok(dragged) {
        wrong.push(format!("scratch edge: {dragged} is not saved: {saved:?}"));
    }
    let scratch = shown(&mut app);
    let lower = pos2(10.0, scratch.bottom() + 120.0);
    app.move_to(lower);
    app.release_at(lower);
    let height = app.client_state.scratch_height();
    // A save the release would start is spawned before it returns, and its
    // thread holds a clone of the store until after it has saved. So once
    // the app holds the only reference again, every such save has reached
    // the channel and `try_recv` is decisive.
    let deadline = Instant::now() + Duration::from_secs(10);
    while Arc::strong_count(&app.client_state_store) > 1 && Instant::now() < deadline {
        thread::yield_now();
    }
    assert_eq!(
        Arc::strong_count(&app.client_state_store),
        1,
        "a save thread is still running"
    );
    let again = saved_states.try_recv().map(|s| s.scratch_height());
    if (height - dragged).abs() > f32::EPSILON || again.is_ok() {
        wrong.push(format!(
            "scratch edge: the drag went on: height {height}, saved again {again:?}"
        ));
    }
    wrong
}

/// A scrollbar thumb drag: no offset goes to the new server.
fn reconnect_mid_thumb_drag() -> Vec<String> {
    let (mut app, peer) = reconnected_while(|app| {
        let t = thumb_of(app, term(1));
        app.press_at(t.center());
        assert!(
            app.pointer.scroll_drag().is_some(),
            "thumb: the press took the thumb"
        );
    });
    let up = thumb_of(&app, term(1)).center() - egui::vec2(0.0, 100.0);
    app.move_to(up);
    app.release_at(up);
    let sent = peer.sent();
    if any_sent(&sent, |m| matches!(m, ClientMsg::ScrollToOffset { .. })) {
        vec![format!("thumb: the drag went on: {sent:?}")]
    } else {
        Vec::new()
    }
}

/// A separator drag: its ratio was for the old server's tab.
fn reconnect_mid_separator_drag() -> Vec<String> {
    let grab_of = |app: &ClientApp| {
        let g = app.mirror.separators()[0].grab;
        pos2(g.x + g.w / 2.0, g.y + g.h / 2.0)
    };
    let (mut app, peer) = reconnected_while(|app| {
        let at = grab_of(app);
        app.press_at(at);
        app.move_to(at + egui::vec2(0.0, 100.0));
        assert!(
            app.pointer.sep_drag().is_some(),
            "separator: the press took the separator"
        );
    });
    let up = grab_of(&app) - egui::vec2(0.0, 100.0);
    app.move_to(up);
    app.release_at(up);
    let sent = peer.sent();
    if any_sent(&sent, |m| matches!(m, ClientMsg::SetRatio { .. })) {
        vec![format!(
            "separator: a ratio went to the new server: {sent:?}"
        )]
    } else {
        Vec::new()
    }
}

/// A selection being dragged: its release offers nothing as PRIMARY.
fn reconnect_mid_selection_drag() -> Vec<String> {
    let (mut app, peer) = reconnected_while(|app| {
        let p = app.pane_rects(term(1)).0.center();
        app.press_at(p);
        app.move_to(p + egui::vec2(40.0, 0.0));
        assert_eq!(
            app.pointer.selection_drag(),
            Some(term(1)),
            "selection: a drag started"
        );
    });
    let p = app.pane_rects(term(1)).0.center() + egui::vec2(80.0, 0.0);
    app.move_to(p);
    app.release_at(p);
    let sent = peer.sent();
    if any_sent(&sent, |m| matches!(m, ClientMsg::SelectRange { .. })) {
        vec![format!("selection: the drag went on: {sent:?}")]
    } else {
        Vec::new()
    }
}

/// A press held in a reporting terminal: the new server never had it, so no
/// release (lost or real) and no held motion goes to it.
fn reconnect_with_a_held_press() -> Vec<String> {
    let (mut app, peer) = reconnected_while(|app| {
        let p = app.pane_rects(term(2)).0.center();
        app.press_at(p);
        app.move_to(p + egui::vec2(30.0, 20.0));
        assert!(
            app.pointer.holds_press(),
            "press: terminal 2 holds the press"
        );
    });
    app.frame(FrameIn::idle());
    let p = app.pane_rects(term(2)).0.center();
    app.move_to(p);
    app.release_at(p);
    let sent = peer.sent();
    let held = |m: &ClientMsg| {
        matches!(m, ClientMsg::Mouse { event, .. }
            if event.kind == MouseKind::Release || (event.kind == MouseKind::Move && event.button == 0))
    };
    if any_sent(&sent, held) {
        vec![format!("press: the old press is still held: {sent:?}")]
    } else {
        Vec::new()
    }
}

/// A paste waiting for the clipboard: the text that arrives after the
/// reconnect goes nowhere.
fn reconnect_with_a_queued_paste() -> Vec<String> {
    let (mut app, peer) = reconnected_while(|app| app.run(Command::Paste(term(1))));
    app.frame(vec![egui::Event::Paste("x".into())]);
    let sent = peer.sent();
    let pasted = |m: &ClientMsg| matches!(m, ClientMsg::Paste { .. } | ClientMsg::PasteRaw { .. });
    if any_sent(&sent, pasted) || app.dialog.is_open() {
        vec![format!("paste: the queued paste went on: {sent:?}")]
    } else {
        Vec::new()
    }
}

/// Clicks the middle of terminal 1 and asks for the word there: the position
/// and the request's id, as `peer` saw it.
fn click_and_ask_span(app: &mut ClientApp, peer: &Peer) -> (Pos, u32) {
    let p = app.pane_rects(term(1)).0.center();
    app.press_at(p);
    let cell = app.cell(term(1), p).expect("a cell");
    let at = app.pos_of(term(1), cell).expect("a position");
    app.request_span(term(1), at);
    let request = peer.sent().iter().find_map(|m| match m {
        ClientMsg::Span { request, .. } => Some(*request),
        _ => None,
    });
    (at, request.expect("the server was asked"))
}

/// A word span asked of the old server for a clicked selection: an answer
/// carrying its id is not one the new connection waits for, and its own
/// request's answer is taken as ever.
fn reconnect_with_a_span_asked() -> Vec<String> {
    let mut wrong = Vec::new();
    let mut asked = None;
    let (mut app, peer) = reconnected_while(|app| {
        let peer = app.peer();
        asked = Some(click_and_ask_span(app, &peer));
    });
    let (at, old) = asked.expect("asked");
    let span = |request| ServerMsg::Span {
        term: term(1),
        request,
        range: Some(PosRange::new(at, at)),
    };
    let mut answer = |app: &mut ClientApp, request, want: Option<SelKind>, what: &str| {
        peer.deliver(span(request));
        drain_frame(app);
        let kind = app.selection.current().map(|s| s.kind);
        if kind != want {
            wrong.push(format!("span: {what}: {kind:?}"));
        }
    };
    answer(&mut app, old, None, "the old request's answer was taken");
    let (_, new) = click_and_ask_span(&mut app, &peer);
    assert_ne!(old, new);
    answer(
        &mut app,
        old,
        Some(SelKind::Cell),
        "the old request's answer was taken",
    );
    answer(
        &mut app,
        new,
        Some(SelKind::Word),
        "the new request's answer was not taken",
    );
    wrong
}

#[test]
fn a_reconnect_ends_every_drag_and_forgets_every_held_press() {
    let cases: [fn() -> Vec<String>; 8] = [
        reconnect_mid_panel_drag,
        reconnect_mid_scratch_edge_drag,
        reconnect_mid_thumb_drag,
        reconnect_mid_separator_drag,
        reconnect_mid_selection_drag,
        reconnect_with_a_held_press,
        reconnect_with_a_queued_paste,
        reconnect_with_a_span_asked,
    ];
    let wrong: Vec<String> = cases.into_iter().flat_map(|case| case()).collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_reconnect_ends_the_modes_tied_to_a_terminal_or_tab_and_keeps_menu_mode() {
    // Before, resize mode outlived the reconnect too; the decision row ends
    // it with the old server's tab.
    type Enter = fn(&mut ClientApp);
    let modes: [(&str, Enter, bool); 4] = [
        ("menu mode", ClientApp::toggle_menu_mode, true),
        ("resize mode", ClientApp::toggle_resize_mode, false),
        ("search bar", |a| a.open_search(term(1)), false),
        ("select mode", |a| a.enter_select_mode(term(1)), false),
    ];
    for (mode, enter, kept) in modes {
        let (app, _) = reconnected_while(|app| {
            app.mirror.focus(term(1));
            enter(app);
            assert!(!matches!(app.mode, KeyMode::Normal), "{mode} is on");
        });
        assert_eq!(!matches!(app.mode, KeyMode::Normal), kept, "{mode}");
    }
}

/// `ws`'s first tab with terminal 1 left of terminal 2, terminal 1 taking
/// `ratio` of the width.
fn split_at(ratio: f32) -> witty_protocol::WorkspaceView {
    let mut ws = split(SplitDir::Right, term(1), term(2));
    ws.tabs[0].layout_mut().expect("terminal tab").nodes = [
        LayoutNode::Split {
            dir: SplitDir::Right,
            ratio,
        },
        LayoutNode::Leaf(term(1)),
        LayoutNode::Leaf(term(2)),
    ]
    .into();
    ws
}

#[test]
fn a_frame_runs_the_windows_order() {
    use super::overview_tests::{move_keyboard, pane_size, resize, size_msgs, with_preview};
    use crate::overview::KeyboardAt;
    use crate::test_events::{preedit, primary};

    // The pane pass in the frame the panes change size, while the preview
    // has the keys: every pane's size goes out, the previewed terminal's too.
    let mut app = with_preview();
    move_keyboard(&mut app, KeyboardAt::Preview);
    app.frame(FrameIn::idle().after(0.1));
    app.take_sent();
    app.show(split_at(0.7));
    app.frame(FrameIn::idle().after(0.1));
    assert_eq!(
        size_msgs(app.take_sent()),
        [
            resize(term(1), pane_size(&app, term(1))),
            resize(term(2), pane_size(&app, term(2)))
        ],
        "both panes are resized in the frame the split moves"
    );

    // Panels before pane widgets: where the scratch terminal covers terminal
    // 1's activity panel, a click is the scratch terminal's, not the
    // panel's close button under it.
    app.close_overview();
    app.show(with_scratch(split_at(0.7), term(9)));
    app.add_term(term(9), term_view(80, 10, 0, 0));
    app.open_panel(term(1));
    app.scratch.has_keyboard = false;
    let mut out = app.frame(FrameIn::idle());
    for _ in 0..2 {
        out = app.frame(FrameIn::idle().after(0.1));
    }
    let close = super::test_support::button_in(&out, "×", app.panel_rect(term(1)));
    let scratch = app.mirror.scratch_rect().expect("the scratch terminal");
    assert!(scratch.contains_rect(close), "{close:?} under {scratch:?}");
    let at = close.center();
    app.frame(FrameIn::new(vec![egui::Event::PointerMoved(at), primary(at, true)]).after(0.1));
    app.frame(FrameIn::new(vec![primary(at, false)]).after(0.1));
    assert!(app.activity_panel_open(term(1)), "the panel under it stays");
    assert!(
        app.scratch.has_keyboard,
        "the scratch terminal took the click"
    );

    // The input method after the geometry and the pointer: a preedit in the
    // scratch terminal, then a frame that moves the split and clicks
    // terminal 2 (below the scratch terminal, inside it before and after
    // the move): the input method's rect is terminal 2's new grid.
    app.frame(vec![preedit("ni")]);
    app.show(with_scratch(split_at(0.5), term(9)));
    let at = pos2(1100.0, 760.0);
    let ime = app
        .frame(vec![egui::Event::PointerMoved(at), primary(at, true)])
        .platform_output
        .ime
        .expect("the input method runs");
    let (grid2, _) = app.pane_rects(term(2));
    assert!(grid2.contains(at));
    assert_eq!(app.key_target(), Some(term(2)));
    // Its 80 x 24 screen is drawn on the grid's bottom-left corner.
    let shown = app.drawn_grid(term(2)).intersect(grid2);
    assert_eq!(ime.rect, shown, "terminal 2's grid in this frame's layout");
    assert!(grid2.contains_rect(ime.cursor_rect));
}

#[test]
fn a_witty_mode_message_sets_the_window() {
    let mut app = ClientApp::for_test();
    assert!(app.witty_mode, "on until the server says otherwise");
    let peer = app.peer();
    peer.deliver(ServerMsg::WittyMode { on: false });
    app.drain();
    assert!(!app.witty_mode);
    peer.deliver(ServerMsg::WittyMode { on: true });
    app.drain();
    assert!(app.witty_mode);
}
