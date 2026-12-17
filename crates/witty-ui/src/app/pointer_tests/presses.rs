//! Pointer tests: what a press reaches, the first frame after a dialog closes, and menu mode over the Overview.

use egui::pos2;
use witty_protocol::{ClientMsg, MouseMode, SplitDir};

use super::{
    drag_target, edge, grab, is_mouse_press, lane, scroll_to_offset, stacked_with_panel, thumb_of,
};
use crate::app::test_support::{FrameIn, split, term, term_view, with_scratch};

#[test]
fn panel_edge_press_beats_the_separator_beside_it() {
    let mut app = stacked_with_panel();
    let sep = grab(&app);
    // The bottom of the panel's edge, inside the separator's grab band.
    let p = pos2(edge(&app, term(1)).center().x, sep.center().y - 1.0);
    assert!(edge(&app, term(1)).contains(p) && sep.contains(p));
    app.press_at(p);
    assert_eq!(app.pointer.panel_drag().map(|d| d.term), Some(term(1)));
    assert!(
        app.pointer.sep_drag().is_none(),
        "the separator took the press"
    );
}

#[test]
fn separator_press_beats_the_pane() {
    let mut app = stacked_with_panel();
    let sep = grab(&app);
    let p = pos2(400.0, sep.center().y - 1.0);
    assert!(app.pane_at(p).is_some());
    app.press_at(p);
    assert!(app.pointer.sep_drag().is_some());
    assert!(app.selection.current().is_none());
    assert_eq!(app.take_sent(), []);
}

#[test]
fn lane_press_beats_the_pane() {
    let mut app = stacked_with_panel();
    let mut v = term_view(80, 24, 100, 0);
    v.modes.mouse = MouseMode::Click;
    app.add_term(term(1), v);
    // The keyboard on pane 2: a press on pane 1's lane focuses it.
    app.mirror.focus(term(2));
    // What the frame sends by itself for the keyboard's move (focus reports) is dropped.
    app.settle();
    let lane = lane(&app, term(1));
    let thumb = thumb_of(&app, term(1));
    // Above the thumb: a page up, not a mouse report.
    app.press_at(pos2(lane.center().x, lane.top() + 2.0));
    // The frame reports the keyboard's move to the two programs (#437's ledger: a bare pointer
    // step sent no focus reports).
    assert_eq!(
        app.take_sent(),
        vec![
            ClientMsg::Focus { term: term(1) },
            ClientMsg::Scroll {
                term: term(1),
                delta: 24
            },
            ClientMsg::FocusReport {
                term: term(2),
                focused: false
            },
            ClientMsg::FocusReport {
                term: term(1),
                focused: true
            },
        ]
    );
    app.release_at(pos2(lane.center().x, lane.top() + 2.0));
    assert_eq!(app.take_sent(), []);
    // On the thumb: a drag, still no report and no selection.
    app.press_at(thumb.center());
    assert_eq!(app.pointer.scroll_drag().map(|d| d.term), Some(term(1)));
    assert_eq!(app.take_sent(), []);
    assert!(app.selection.current().is_none() && !app.pointer.holds_press());
}

#[test]
fn scratch_edge_beats_a_panel_edge_under_it() {
    let mut app = stacked_with_panel();
    app.show(with_scratch(
        split(SplitDir::Down, term(1), term(2)),
        term(9),
    ));
    app.add_term(term(9), term_view(80, 10, 0, 0));
    // Positions are read from the layout a frame draws.
    app.settle();
    let scratch = app
        .mirror
        .scratch_rect()
        .expect("the scratch terminal is shown");
    let p = pos2(edge(&app, term(1)).center().x, scratch.bottom() - 1.0);
    assert!(edge(&app, term(1)).contains(p));
    app.press_at(p);
    assert!(app.pointer.edge_drag().is_some());
    assert!(app.pointer.panel_drag().is_none());
}

#[test]
fn panel_edge_press_inside_the_scratch_terminal_goes_to_the_scratch_terminal() {
    let mut app = stacked_with_panel();
    app.show(with_scratch(
        split(SplitDir::Down, term(1), term(2)),
        term(9),
    ));
    app.add_term(term(9), term_view(80, 10, 0, 0));
    // Positions are read from the layout a frame draws.
    app.settle();
    // The keyboard back on the panes: only the press can give it to the
    // scratch terminal.
    app.scratch.has_keyboard = false;
    let scratch = app
        .mirror
        .scratch_rect()
        .expect("the scratch terminal is shown");
    let p = pos2(edge(&app, term(1)).center().x, scratch.center().y);
    assert!(edge(&app, term(1)).contains(p));
    app.press_at(p);
    assert!(app.pointer.panel_drag().is_none(), "a panel drag started");
    assert!(
        app.scratch.has_keyboard,
        "the scratch terminal did not get the keys"
    );
    assert_eq!(app.pointer.selection_drag(), Some(term(9)));
    assert_eq!(app.selection.current().map(|s| s.term), Some(term(9)));
}

#[test]
fn lane_press_without_scrollback_reaches_the_program() {
    let mut app = stacked_with_panel();
    let p = lane(&app, term(1)).center();
    // No reporting: a selection starts.
    app.press_at(p);
    assert_eq!(app.pointer.selection_drag(), Some(term(1)));
    app.release_at(p);
    // Reporting: the program gets the press.
    let mut v = term_view(80, 24, 0, 0);
    v.modes.mouse = MouseMode::Click;
    app.add_term(term(1), v);
    app.take_sent();
    app.press_at(p);
    let sent = app.take_sent();
    assert!(sent.iter().any(|m| is_mouse_press(m, term(1))), "{sent:?}");
    assert!(app.pointer.scroll_drag().is_none());
}

#[test]
fn a_middle_press_on_the_lane_is_not_swallowed() {
    let mut app = stacked_with_panel();
    let mut v = term_view(80, 24, 100, 0);
    v.modes.mouse = MouseMode::Click;
    app.add_term(term(1), v);
    app.take_sent();
    app.press_button(lane(&app, term(1)).center(), egui::PointerButton::Middle);
    let sent = app.take_sent();
    assert!(sent.iter().any(|m| is_mouse_press(m, term(1))), "{sent:?}");
    assert!(app.pointer.scroll_drag().is_none());
}

#[test]
fn lane_press_on_the_alternate_screen_reaches_the_program() {
    let mut app = stacked_with_panel();
    let mut v = term_view(80, 24, 100, 0);
    v.modes.alt_screen = true;
    v.modes.mouse = MouseMode::Click;
    app.add_term(term(1), v);
    app.press_at(lane(&app, term(1)).center());
    let sent = app.take_sent();
    assert!(sent.iter().any(|m| is_mouse_press(m, term(1))), "{sent:?}");
    assert!(!sent.iter().any(|m| matches!(m, ClientMsg::Scroll { .. })));
    assert!(app.pointer.scroll_drag().is_none());
}

// --- The first frame after a dialog closes (#503) ---
//
// egui still finds the closed dialog's layer there; a press reaches what is under it now. Each
// test closes the dialog both ways: between frames, and by its own button in a frame of its own.

#[test]
fn a_thumb_pressed_in_the_first_frame_after_a_dialog_closes_drags() {
    for by_button in [false, true] {
        let mut app = stacked_with_panel();
        app.add_term(term(1), term_view(80, 24, 100, 0));
        app.settle();
        let t = thumb_of(&app, term(1));
        app.close_a_dialog_over(t.center(), by_button);
        app.press_at(t.center());
        assert!(
            app.pointer.scroll_drag().is_some(),
            "the thumb took no press (closed by its button: {by_button})"
        );
        let up = t.center() - egui::vec2(0.0, 100.0);
        let target = drag_target(&app, term(1), up.y);
        app.move_to(up);
        assert!(
            app.take_sent().contains(&scroll_to_offset(target)),
            "the drag scrolled (closed by its button: {by_button})"
        );
    }
}

#[test]
fn a_pane_pressed_in_the_first_frame_after_a_dialog_closes_takes_the_keyboard() {
    for by_button in [false, true] {
        let mut app = stacked_with_panel();
        app.mirror.focus(term(2));
        app.settle();
        let p = app.pane_rects(term(1)).0.center();
        app.close_a_dialog_over(p, by_button);
        app.press_at(p);
        let sent = app.take_sent();
        assert!(
            sent.contains(&ClientMsg::Focus { term: term(1) }),
            "closed by its button: {by_button}: {sent:?}"
        );
    }
}

#[test]
fn a_pane_pressed_where_the_palette_was_in_the_first_frame_after_it_closes_takes_the_keyboard() {
    let mut app = stacked_with_panel();
    app.mirror.focus(term(2));
    app.settle();
    app.run(crate::command::Command::OpenPalette);
    assert!(app.dialog.is_open());
    app.show_dialog(crate::app::test_support::AREA, 3, Vec::new());
    let id = crate::palette::modal_id();
    let p = app
        .ctx
        .memory(|m| m.area_rect(id))
        .expect("the palette is shown")
        .center();
    assert_eq!(app.pane_at(p).map(|(t, _)| t), Some(term(1)));
    app.close_dialog();
    assert_eq!(app.ctx.layer_id_at(p).map(|l| l.id), Some(id));
    app.take_sent();
    app.press_at(p);
    let sent = app.take_sent();
    assert!(
        sent.contains(&ClientMsg::Focus { term: term(1) }),
        "{sent:?}"
    );
}

#[test]
fn a_separator_pressed_in_the_first_frame_after_a_dialog_closes_drags() {
    for by_button in [false, true] {
        let mut app = stacked_with_panel();
        let g = grab(&app).center();
        app.close_a_dialog_over(g, by_button);
        app.press_at(g);
        assert!(
            app.pointer.sep_drag().is_some(),
            "the separator took no press (closed by its button: {by_button})"
        );
    }
}

#[test]
fn a_middle_click_paste_on_the_lane_pastes() {
    let mut app = stacked_with_panel();
    app.add_term(term(1), term_view(80, 24, 100, 0));
    let p = lane(&app, term(1)).center();
    app.press_button(p, egui::PointerButton::Middle);
    app.frame(FrameIn::new(vec![egui::Event::MiddleClickPaste {
        pos: p,
        text: "hi".to_owned(),
    }]));
    let sent = app.take_sent();
    assert!(
        sent.contains(&ClientMsg::Paste {
            term: term(1),
            text: witty_protocol::WireText::try_new("hi".to_owned()).expect("within the cap")
        }),
        "{sent:?}"
    );
}
