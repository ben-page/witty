//! Hover and redraw: a link request per new cell, a stale reply, the arm on Ctrl, and what drops a hover.

use super::*;

#[test]
fn moving_into_a_new_cell_sends_one_link_request() {
    let mut app = app();
    app.move_to(at(&app, 3, 2));
    assert_eq!(one_request(&app).1, p(3, 2));
    // Elsewhere in the same cell: still that cell.
    app.move_to(at(&app, 3, 2) + vec2(2.0, 3.0));
    assert_eq!(requests(&app), []);
    app.move_to(at(&app, 4, 2));
    assert_eq!(one_request(&app).1, p(4, 2));
}

#[test]
fn moving_within_the_hover_sends_nothing() {
    let mut app = app();
    hovering_url(&mut app, 3, 2, 2, 10);
    app.move_to(at(&app, 9, 2));
    assert_eq!(requests(&app), []);
    assert!(app.links.hover().is_some(), "still hovering");
    // Out of its ranges: dropped, and the new cell is asked about.
    app.move_to(at(&app, 11, 2));
    assert_eq!(one_request(&app).1, p(11, 2));
    assert!(app.links.hover().is_none());
}

#[test]
fn a_stale_reply_is_dropped() {
    let mut app = app();
    app.move_to(at(&app, 3, 2));
    let (a, _) = one_request(&app);
    app.move_to(at(&app, 4, 2));
    let (b, _) = one_request(&app);
    answer(&mut app, a, Some(url(2, 2, 10)));
    assert!(app.links.hover().is_none(), "an older request's answer");
    // The pending answer, but the pointer is not on it.
    answer(&mut app, b, Some(url(5, 0, 10)));
    assert!(app.links.hover().is_none(), "the pointer is not on it");
    answer(&mut app, b, Some(url(2, 2, 10)));
    assert!(app.links.hover().is_none(), "answered once");
    app.move_to(at(&app, 5, 2));
    let (c, _) = one_request(&app);
    answer(&mut app, c, Some(url(2, 2, 10)));
    assert!(app.links.hover().is_some());
}

#[test]
fn a_file_hover_waits_for_the_worker() {
    let mut app = app();
    let text = FileFacts {
        kind: FileKind::Text,
        mime: Some("text/plain".into()),
    };
    let files = FakeFiles::with(&[("/p/gone", None), ("/p/a.rs", Some(text.clone()))]);
    app.link_worker = LinkWorker::inline(files, Arc::new(FakeDesktop::default()));
    app.move_to(at(&app, 3, 2));
    let (a, _) = one_request(&app);
    answer(&mut app, a, Some(file(2, 2, 10, "/p/gone")));
    app.flush_worker();
    assert!(app.links.hover().is_none(), "a missing file is no link");

    app.move_to(at(&app, 4, 2));
    let (b, _) = one_request(&app);
    answer(&mut app, b, Some(file(2, 2, 10, "/p/a.rs")));
    assert!(app.links.hover().is_none(), "not before the worker answers");
    app.flush_worker();
    let hover = app.links.hover().expect("a file that is there is a link");
    assert_eq!(hover.facts, Some(text));
    assert!(grid_link(&mut app).is_some());
}

#[test]
fn ctrl_arms_without_moving() {
    let mut app = app();
    hovering_url(&mut app, 3, 2, 2, 10);
    let cells = vec![SelRange {
        start: (2, 2),
        end: (2, 10),
        block: false,
    }];
    assert_eq!(grid_link(&mut app), Some((cells.clone(), LinkLook::Hover)));
    let here = at(&app, 3, 2);
    let icon = app.hover_with(next(&app), here, Modifiers::CTRL);
    assert_eq!(requests(&app), [], "arming asks nothing");
    assert!(app.links.hover().is_some_and(|h| h.armed));
    assert_eq!(icon, CursorIcon::PointingHand);
    assert_eq!(grid_link(&mut app), Some((cells.clone(), LinkLook::Armed)));
    assert!(
        app.armed_link_at(term(1), Cell { row: 2, col: 5 })
            .is_some()
    );
    assert!(
        app.armed_link_at(term(1), Cell { row: 2, col: 11 })
            .is_none(),
        "off the link"
    );
    let icon = app.hover_with(next(&app), here, Modifiers::NONE);
    assert!(app.links.hover().is_some_and(|h| !h.armed));
    assert_eq!(icon, CursorIcon::Default);
    assert_eq!(grid_link(&mut app), Some((cells, LinkLook::Hover)));
    assert!(
        app.armed_link_at(term(1), Cell { row: 2, col: 5 })
            .is_none(),
        "not armed"
    );
}

#[test]
fn a_plain_click_on_a_link_asks_again_so_ctrl_arms_without_moving() {
    let (mut app, _, desktop) = app_with(&[]);
    hovering_url(&mut app, 3, 2, 2, 10);
    app.take_sent();
    let here = at(&app, 3, 2);
    app.press_at(here);
    assert!(app.links.hover().is_none(), "the press started a selection");
    app.release_at(here);
    assert!(app.selection.current().is_none(), "no drag, no selection");
    let (id, asked) = one_request(&app);
    assert_eq!(asked, p(3, 2), "the cell under the pointer");
    answer(&mut app, id, Some(url(2, 2, 10)));
    assert!(app.links.hover().is_some());
    app.hover_with(next(&app), here, Modifiers::CTRL);
    assert!(app.links.hover().is_some_and(|h| h.armed), "Ctrl arms");
    assert_eq!(requests(&app), []);
    click_with(&mut app, 3, 2, Modifiers::CTRL);
    assert_eq!(
        opened(&desktop),
        [DesktopCall::Url("https://a.example/x".into())]
    );
}

#[test]
fn a_drag_does_not_ask_on_release() {
    let mut app = app();
    hovering_url(&mut app, 3, 2, 2, 10);
    app.take_sent();
    app.press_at(at(&app, 3, 2));
    app.move_to(at(&app, 8, 2));
    app.release_at(at(&app, 8, 2));
    assert!(app.selection.is_some(), "a selection");
    assert_eq!(requests(&app), [], "a selection's release asks nothing");
}

#[test]
fn a_redrawn_row_drops_the_hover() {
    let mut app = app();
    hovering_url(&mut app, 3, 2, 2, 10);
    let other = update(&app, &[5], 0);
    app.inbox.push(other);
    app.drain();
    assert!(app.links.hover().is_some(), "another row changed");
    let mine = update(&app, &[2], 0);
    app.inbox.push(mine);
    app.drain();
    assert!(app.links.hover().is_none(), "its row was redrawn");
    assert_eq!(grid_link(&mut app), None);
    assert_eq!(
        requests(&app),
        [],
        "nothing is asked until the pointer moves"
    );
}

#[test]
fn scrolling_drops_the_hover() {
    let mut app = app();
    hovering_url(&mut app, 3, 2, 2, 10);
    let scrolled = update(&app, &[], 1);
    app.inbox.push(scrolled);
    app.drain();
    assert!(app.links.hover().is_none());
    assert_eq!(requests(&app), []);
}

#[test]
fn an_update_under_the_pointer_cancels_a_pending_request() {
    for (why, rows, offset) in [
        ("the pointer's row was redrawn", &[2_u16][..], 0),
        ("the view scrolled", &[][..], 1),
    ] {
        let mut app = app();
        app.move_to(at(&app, 3, 2));
        let (id, _) = one_request(&app);
        let u = update(&app, rows, offset);
        app.inbox.push(u);
        app.drain();
        // The answer was computed before the change.
        answer(&mut app, id, Some(url(2, 2, 10)));
        assert!(app.links.hover().is_none(), "{why}");
        assert_eq!(
            requests(&app),
            [],
            "{why}: nothing is asked until the pointer moves"
        );
    }
    // Another row redrawn: the answer still hovers.
    let mut app = app();
    app.move_to(at(&app, 3, 2));
    let (id, _) = one_request(&app);
    let u = update(&app, &[5], 0);
    app.inbox.push(u);
    app.drain();
    answer(&mut app, id, Some(url(2, 2, 10)));
    assert!(app.links.hover().is_some(), "another row changed");
}

#[test]
fn a_selection_drag_or_leaving_the_pane_drops_the_hover() {
    let mut app = app();
    hovering_url(&mut app, 3, 2, 2, 10);
    app.press_at(at(&app, 3, 2));
    assert!(app.links.hover().is_none(), "a selection drag started");
    app.release_at(at(&app, 3, 2));
    app.take_sent();
    hovering_url(&mut app, 4, 2, 2, 10);
    app.frame(FrameIn::new(vec![egui::Event::PointerGone]));
    assert!(app.links.hover().is_none(), "the pointer left the window");
    assert_eq!(requests(&app), []);
}

#[test]
fn hovering_leaves_mouse_reports_as_they_were() {
    let mut app = app();
    app.mirror
        .term_mut(term(1))
        .expect("terminal 1")
        .modes
        .mouse = MouseMode::Motion;
    app.move_to(at(&app, 3, 2));
    let sent = app.take_sent();
    let moves: Vec<_> = sent
        .iter()
        .filter_map(|m| match m {
            ClientMsg::Mouse { event, .. } => Some((event.kind, event.col, event.row)),
            _ => None,
        })
        .collect();
    assert_eq!(moves, [(MouseKind::Move, 3, 2)]);
    assert!(
        sent.iter().any(|m| matches!(m, ClientMsg::LinkAt { .. })),
        "and the link is asked about"
    );
}

/// Terminal 1 answering a text file over row 2, columns 2..=10, whose worker reply is ready but not
/// yet applied (the inline worker answers when the job is sent).
fn checking_a_file() -> ClientApp {
    let mut app = app();
    let text = facts(FileKind::Text, "text/plain");
    let files = FakeFiles::with(&[("/p/a.rs", Some(text))]);
    app.link_worker = LinkWorker::inline(files, Arc::new(FakeDesktop::default()));
    app.move_to(at(&app, 3, 2));
    let (a, _) = one_request(&app);
    answer(&mut app, a, Some(file(2, 2, 10, "/p/a.rs")));
    assert!(app.links.hover().is_none(), "waiting on the worker");
    app
}

#[test]
fn a_redrawn_row_while_the_worker_checks_drops_the_file() {
    let mut app = checking_a_file();
    let other = update(&app, &[5], 0);
    app.inbox.push(other);
    app.drain();
    app.flush_worker();
    assert!(
        app.links.hover().is_some(),
        "another row changed: the file still hovers"
    );

    let mut app = checking_a_file();
    let mine = update(&app, &[2], 0);
    app.inbox.push(mine);
    app.drain();
    app.flush_worker();
    assert!(
        app.links.hover().is_none(),
        "its row was redrawn while the worker checked"
    );
    assert_eq!(grid_link(&mut app), None);
    assert_eq!(
        requests(&app),
        [],
        "nothing is asked until the pointer moves"
    );
}

#[test]
fn scrolling_while_the_worker_checks_drops_the_file() {
    let mut app = checking_a_file();
    let scrolled = update(&app, &[], 1);
    app.inbox.push(scrolled);
    app.drain();
    app.flush_worker();
    assert!(app.links.hover().is_none());
    assert_eq!(requests(&app), []);
}

#[test]
fn a_dialog_drops_the_hover() {
    let mut app = app();
    hovering_url(&mut app, 3, 2, 2, 10);
    assert!(app.open_dialog(super::super::Dialog::About));
    app.move_to(at(&app, 3, 2));
    assert!(app.links.hover().is_none());
}

/// #503: in the first frame after a dialog closes egui still finds the
/// dialog's layer; a move over a cell there asks about its link. (No link is
/// armed in that frame: opening the dialog dropped the hover, and arming
/// takes the reply to this request.)
#[test]
fn a_move_in_the_first_frame_after_a_dialog_closes_asks_about_the_link() {
    for by_button in [false, true] {
        let mut app = app();
        let here = at(&app, 3, 2);
        app.close_a_dialog_over(here, by_button);
        app.move_to(here);
        assert_eq!(requests(&app).len(), 1, "closed by its button: {by_button}");
    }
}

#[test]
fn a_hover_on_a_terminal_no_longer_drawn_is_dropped() {
    let mut app = app();
    hovering_url(&mut app, 3, 2, 2, 10);
    // Another tab of the workspace is shown: terminal 1 stays in it, undrawn.
    let mut other = one_pane();
    let mut tab = other.tabs[0].clone();
    tab.id = jetty_protocol::TabId::from(1);
    tab.layout.nodes = [LayoutNode::Leaf(term(2))].into();
    tab.focused = term(2);
    other.tabs.try_push(tab).expect("within the cap");
    other.active_tab = 1;
    app.add_term(term(2), term_view(80, 24, 10, 0));
    app.show(other);
    assert_eq!(grid_link(&mut app), None);
    assert!(app.links.hover().is_none(), "terminal 1 is not drawn");
}
