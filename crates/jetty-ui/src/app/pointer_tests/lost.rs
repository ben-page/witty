//! Pointer tests: lost releases and focus loss for drags.

use egui::pos2;
use jetty_config::SettingValue;
use jetty_protocol::{ClientMsg, SplitDir};

use super::{
    drag_target, edge, grab, is_mouse_move, scroll_to_offset, stacked_with_panel,
    terminal_2_reports, thumb_of,
};
use crate::app::ClientApp;
use crate::app::test_support::{FrameIn, split, term, term_view, with_scratch};

/// Today's behaviour, pinned (a likely bug, #150): a focus
/// loss ends every drag but the selection's, so after the window comes back
/// with the button up, a move with no button held still extends the
/// selection, and a press on a separator starts a second drag beside it.
#[test]
fn after_a_focus_loss_mid_selection_a_move_with_no_button_extends_it() {
    let mut app = stacked_with_panel();
    let p = app.pane_rects(term(2)).0.center();
    app.press_at(p);
    app.move_to(p - egui::vec2(40.0, 0.0));
    let before = app.selection.current().expect("a selection").range();
    app.frame(FrameIn::new(vec![egui::Event::WindowFocused(false)]));
    // The release happened elsewhere; the window finds the button up.
    app.lose_release(p);
    app.frame(FrameIn::idle());
    assert_eq!(
        app.pointer.selection_drag(),
        Some(term(2)),
        "the drag ended"
    );
    app.move_to(p - egui::vec2(120.0, 0.0));
    let after = app.selection.current().expect("a selection").range();
    assert!(after.start < before.start, "{before:?} -> {after:?}");
    // A second drag starts beside it.
    app.press_at(grab(&app).center());
    assert!(app.pointer.sep_drag().is_some());
    assert_eq!(app.pointer.selection_drag(), Some(term(2)));
}

#[test]
fn a_lost_release_ends_the_separator_drag_like_its_release() {
    let mut app = stacked_with_panel();
    let g = grab(&app);
    app.press_at(g.center());
    app.move_to(g.center() + egui::vec2(0.0, 40.0));
    assert_eq!(app.take_sent(), []);
    app.lose_release(g.center());
    app.frame(FrameIn::idle());
    assert!(
        app.pointer.sep_drag().is_none(),
        "the separator drag goes on"
    );
    let sent = app.take_sent();
    // The frame first lays the panes out at the dragged ratio and sends their new sizes (#437's
    // ledger: a bare pointer step sent no sizes).
    assert!(
        matches!(
            sent.as_slice(),
            [ClientMsg::Resize { term: a, .. }, ClientMsg::Resize { term: b, .. }, ClientMsg::SetRatio { .. }]
                if *a == term(1) && *b == term(2)
        ),
        "{sent:?}"
    );
    app.move_to(g.center() + egui::vec2(0.0, 80.0));
    // The drag is over: the move only asks about the link under the pointer.
    let sent = app.take_sent();
    assert!(
        matches!(sent.as_slice(), [ClientMsg::LinkAt { .. }]),
        "{sent:?}"
    );
}

#[test]
fn a_lost_release_ends_the_scratch_edge_drag() {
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
    let p = pos2(10.0, scratch.bottom() - 1.0);
    app.press_at(p);
    assert!(app.pointer.edge_drag().is_some());
    app.lose_release(p);
    app.frame(FrameIn::idle());
    assert!(app.pointer.edge_drag().is_none(), "the edge drag goes on");
}

#[test]
fn a_lost_release_ends_the_panel_drag_and_saves_once() {
    let mut app = stacked_with_panel();
    let e = edge(&app, term(1));
    app.press_at(e.center());
    app.move_to(pos2(650.0, e.center().y));
    app.lose_release(pos2(650.0, e.center().y));
    // The frame that delivers the late release also saves once.
    app.frame(FrameIn::idle());
    assert!(app.pointer.panel_drag().is_none(), "the panel drag goes on");
    assert_eq!(
        app.take_saved(),
        vec![ClientApp::catalogue_edit(
            "activity_panel.width_px",
            &SettingValue::Float(550.0)
        )]
    );
    app.release_at(pos2(650.0, e.center().y));
    app.move_to(pos2(500.0, e.center().y));
    assert_eq!(app.settings.get().activity_panel.width_px, 550.0);
    assert_eq!(app.take_saved(), [], "saved twice");
}

#[test]
fn a_lost_release_ends_the_thumb_drag() {
    let mut app = stacked_with_panel();
    app.add_term(term(1), term_view(80, 24, 100, 0));
    let t = thumb_of(&app, term(1));
    app.press_at(t.center());
    assert!(
        app.pointer.scroll_drag().is_some(),
        "the press took the thumb"
    );
    app.lose_release(t.center());
    app.frame(FrameIn::idle());
    assert!(
        app.pointer.scroll_drag().is_none(),
        "the thumb drag goes on"
    );
    app.take_sent();
    app.move_to(t.center() - egui::vec2(0.0, 100.0));
    assert_eq!(app.take_sent(), []);
}

#[test]
fn a_release_in_the_frame_egui_sees_it_saves_once() {
    let mut app = stacked_with_panel();
    let e = edge(&app, term(1));
    app.press_at(e.center());
    app.move_to(pos2(650.0, e.center().y));
    app.release_at(pos2(650.0, e.center().y));
    assert_eq!(
        app.take_saved(),
        vec![ClientApp::catalogue_edit(
            "activity_panel.width_px",
            &SettingValue::Float(550.0)
        )]
    );
}

#[test]
fn losing_focus_ends_a_panel_drag_and_saves_once() {
    let mut app = stacked_with_panel();
    terminal_2_reports(&mut app);
    let e = edge(&app, term(1));
    app.press_at(e.center());
    app.move_to(pos2(650.0, e.center().y));
    assert_eq!(app.take_saved(), []);
    app.frame(FrameIn::new(vec![egui::Event::WindowFocused(false)]));
    assert!(app.pointer.panel_drag().is_none(), "the panel drag goes on");
    assert_eq!(
        app.take_saved(),
        vec![ClientApp::catalogue_edit(
            "activity_panel.width_px",
            &SettingValue::Float(550.0)
        )]
    );
    app.take_sent();
    let over_2 = app.pane_rects(term(2)).0.center();
    app.move_to(over_2);
    let sent = app.take_sent();
    assert!(sent.iter().any(|m| is_mouse_move(m, term(2))), "{sent:?}");
    assert_eq!(app.take_saved(), [], "saved twice");
}

#[test]
fn losing_focus_ends_a_thumb_drag() {
    let mut app = stacked_with_panel();
    terminal_2_reports(&mut app);
    app.add_term(term(1), term_view(80, 24, 100, 0));
    let t = thumb_of(&app, term(1));
    app.press_at(t.center());
    assert!(app.pointer.scroll_drag().is_some());
    app.frame(FrameIn::new(vec![egui::Event::WindowFocused(false)]));
    assert!(
        app.pointer.scroll_drag().is_none(),
        "the thumb drag goes on"
    );
    app.take_sent();
    app.move_to(app.pane_rects(term(2)).0.center());
    let sent = app.take_sent();
    assert!(sent.iter().any(|m| is_mouse_move(m, term(2))), "{sent:?}");
}

#[test]
fn a_move_in_the_frame_of_the_release_still_drags_the_panel() {
    let mut app = stacked_with_panel();
    let e = edge(&app, term(1));
    app.press_at(e.center());
    app.move_to(pos2(650.0, e.center().y));
    let end = pos2(600.0, e.center().y);
    app.frame(FrameIn::new(vec![
        egui::Event::PointerMoved(end),
        crate::test_events::primary(end, false),
    ]));
    assert_eq!(
        app.take_saved(),
        vec![ClientApp::catalogue_edit(
            "activity_panel.width_px",
            &SettingValue::Float(600.0)
        )]
    );
}

#[test]
fn a_move_in_the_frame_of_the_release_still_drags_the_separator() {
    let mut app = stacked_with_panel();
    let g = grab(&app);
    app.press_at(g.center());
    app.move_to(g.center() + egui::vec2(0.0, 20.0));
    let end = g.center() + egui::vec2(0.0, 40.0);
    app.frame(FrameIn::new(vec![
        egui::Event::PointerMoved(end),
        crate::test_events::primary(end, false),
    ]));
    let sent = app.take_sent();
    let expected = crate::panes::drag_ratio(&app.mirror.separators()[0], (end.x, end.y));
    // The frame first lays the panes out at the ratio of the last move and sends their new sizes
    // (#437's ledger: a bare pointer step sent no sizes).
    assert!(
        matches!(
            sent.as_slice(),
            [ClientMsg::Resize { term: a, .. }, ClientMsg::Resize { term: b, .. }, ClientMsg::SetRatio { ratio, .. }]
                if *a == term(1) && *b == term(2) && (*ratio - expected).abs() < 1e-4
        ),
        "{sent:?} expected {expected}"
    );
}

#[test]
fn a_move_in_the_frame_of_the_release_still_drags_the_thumb() {
    let mut app = stacked_with_panel();
    terminal_2_reports(&mut app);
    app.add_term(term(1), term_view(80, 24, 100, 0));
    let t = thumb_of(&app, term(1));
    app.press_at(t.center());
    app.take_sent();
    let end = t.center() - egui::vec2(0.0, 100.0);
    let target = drag_target(&app, term(1), end.y);
    assert!(target > 0, "{target}");
    app.frame(FrameIn::new(vec![
        egui::Event::PointerMoved(end),
        crate::test_events::primary(end, false),
    ]));
    assert_eq!(app.take_sent(), vec![scroll_to_offset(target)]);
}
