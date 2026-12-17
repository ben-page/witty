//! The input method in the Overview's focused preview (#472), through the
//! real `ClientApp`: the preedit is drawn into the screen the preview paints
//! and shows through its crop at the cursor, a commit goes to the previewed
//! terminal as text, keys during a preedit reach nothing, and a composition
//! ends when the preview's terminal changes.

use egui::{IMEPurpose, Key, Rect};
use witty_protocol::{ClientMsg, OverviewRequest, SplitDir, TerminalId};
use witty_render::GridView;

use super::ClientApp;
use super::overview_tests::{move_keyboard, previewing_nine, row_center, select_term, witty_view};
use super::test_support::{AREA, FrameIn, callback_rects, split, term, term_view};
use crate::mirror::test_views::update;
use crate::overview::KeyboardAt;
use crate::term_view::TermView;
use crate::test_events::{commit, preedit, press, primary, text};

/// The text of row `r` of `g`, trailing blanks cut.
fn row_text(g: &GridView, r: u16) -> String {
    let s: String = g
        .row(r)
        .iter()
        .map(|c| {
            if c.text.is_empty() {
                " "
            } else {
                c.text.as_str()
            }
        })
        .collect();
    s.trim_end().to_owned()
}

/// The text typed into terminals in `sent`, by terminal.
fn typed(sent: &[ClientMsg]) -> Vec<(TerminalId, String)> {
    sent.iter()
        .filter_map(|m| match m {
            ClientMsg::Text { term, text } => Some((*term, text.as_str().to_owned())),
            _ => None,
        })
        .collect()
}

/// The terminals in `sent` that a key press reached.
fn keyed(sent: &[ClientMsg]) -> Vec<TerminalId> {
    sent.iter()
        .filter_map(|m| match m {
            ClientMsg::Key { term, event } if event.kind != witty_protocol::KeyKind::Release => {
                Some(*term)
            }
            _ => None,
        })
        .collect()
}

/// The preview's grid rect this frame.
fn preview_rect(app: &ClientApp) -> Rect {
    app.overview_layout(AREA, AREA).expect("open").1
}

/// The grid the preview paints, copied as the frame prepares it.
fn painted(app: &mut ClientApp) -> GridView {
    let grid = preview_rect(app);
    app.preview_grid(grid).expect("a screen").clone()
}

/// Terminals 1 and 2 side by side, terminal 1's cursor at (3, 1); the
/// Overview open previewing 1, the keys in the preview.
fn own_preview() -> ClientApp {
    let mut app = ClientApp::for_test();
    app.show(split(SplitDir::Right, term(1), term(2)));
    let mut one = term_view(80, 24, 0, 0);
    one.program_cursor.col = 3;
    one.program_cursor.row = 1;
    one.program_cursor.visible = true;
    one.grid.cursor = one.program_cursor;
    app.add_term(term(1), one);
    app.add_term(term(2), term_view(80, 24, 0, 0));
    app.open_overview(OverviewRequest::Show);
    let view = witty_view(&app);
    app.overview_view(view);
    app.refresh_overview();
    for _ in 0..2 {
        app.frame(FrameIn::idle().after(0.1));
    }
    select_term(&mut app, term(1));
    move_keyboard(&mut app, KeyboardAt::Preview);
    app.frame(FrameIn::idle().after(0.1));
    app.take_sent();
    app
}

/// Terminal 9 of another window, streamed `cols` × 6 with its cursor at
/// (`col`, 1); the keys in the preview.
fn streamed_preview(cols: u16, col: u16) -> ClientApp {
    streamed_preview_with(cols, col, true)
}

/// [`streamed_preview`], the program's cursor `visible` or hidden.
fn streamed_preview_with(cols: u16, col: u16, visible: bool) -> ClientApp {
    let mut app = previewing_nine(false, false, false);
    let mut u = update(9, 1);
    u.cols = cols;
    u.rows = 6;
    u.cursor.col = col;
    u.cursor.row = 1;
    u.cursor.visible = visible;
    app.overview.as_mut().expect("open").apply_preview(&u);
    move_keyboard(&mut app, KeyboardAt::Preview);
    app.frame(FrameIn::idle().after(0.1));
    app.take_sent();
    app
}

/// The streamed screen of the preview, if any.
fn streamed_screen(app: &ClientApp) -> Option<&TermView> {
    app.overview.as_ref().expect("open").screen(None)
}

#[test]
fn a_commit_in_a_focused_preview_goes_to_its_terminal_as_text() {
    let mut app = streamed_preview(40, 3);
    let out = app
        .frame(vec![preedit("ni")])
        .platform_output
        .ime
        .expect("the input method is on in the preview");
    assert_eq!(out.purpose, IMEPurpose::Terminal);
    assert_eq!(typed(&app.take_sent()), vec![], "a preedit is not typed");
    app.frame(vec![commit("你")]);
    let sent = app.take_sent();
    assert_eq!(
        typed(&sent),
        vec![(term(9), "你".to_owned())],
        "to the previewed terminal only, never the window's keyboard terminal: {sent:?}"
    );
    assert!(!app.ime.showing());
    assert!(!streamed_screen(&app).is_some_and(TermView::has_preedit));
}

#[test]
fn a_preedit_shows_in_the_preview_at_the_cursor() {
    // The window's own screen: the pane under the Overview shows it too.
    let mut app = own_preview();
    app.frame(vec![preedit("ni")]);
    let shown = painted(&mut app);
    assert_eq!(row_text(&shown, 1), "   ni", "the preview's cursor row");
    assert_eq!((shown.cursor.col, shown.cursor.row), (5, 1), "the caret");
    let own = app.mirror.term(term(1)).expect("own");
    assert_eq!(row_text(&own.grid, 1), "   ni", "the window's own screen");
    assert!(!app.mirror.term(term(2)).is_some_and(TermView::has_preedit));
    // A streamed screen.
    let mut app = streamed_preview(40, 3);
    app.frame(vec![preedit("ni")]);
    let shown = painted(&mut app);
    assert_eq!(row_text(&shown, 1), "   ni", "the preview's cursor row");
    assert!(
        !app.mirror.term(term(1)).is_some_and(TermView::has_preedit),
        "the window's keyboard terminal shows nothing"
    );
    // The preedit ends: the preview shows the terminal again.
    app.frame(vec![preedit("")]);
    assert_eq!(row_text(&painted(&mut app), 1), "");
}

#[test]
fn a_preedit_past_the_box_edge_keeps_the_caret_in_the_preview() {
    let probe = streamed_preview(400, 0);
    let (fit, _) = probe.preview_fit(preview_rect(&probe));
    // The program's cursor shown, or hidden as many full-screen programs
    // keep it: the preedit is followed either way.
    for visible in [true, false] {
        // The cursor two columns short of the box's right edge.
        let mut app = streamed_preview_with(400, fit - 2, visible);
        let out = app.frame(vec![preedit("nihao")]);
        let ime = out.platform_output.ime.expect("the input method is on");
        let grid = preview_rect(&app);
        assert_eq!(ime.rect, grid, "visible {visible}: the preview's grid");
        let callbacks = callback_rects(&out);
        assert!(
            callbacks.iter().any(|r| r.contains_rect(ime.cursor_rect)),
            "visible {visible}: the caret {:?} in what is painted {callbacks:?}",
            ime.cursor_rect
        );
        // The view followed the caret: the preedit's end is in the box,
        // the caret at its end.
        let shown = painted(&mut app);
        assert_eq!(shown.cursor.visible, visible);
        assert!(
            row_text(&shown, 1).ends_with("nihao"),
            "visible {visible}: {:?}",
            row_text(&shown, 1)
        );
        assert_eq!(shown.cursor.col, fit - 1, "visible {visible}");
    }
}

#[test]
fn selecting_another_row_ends_the_previews_composition() {
    let mut app = own_preview();
    app.frame(vec![preedit("ni")]);
    assert!(app.mirror.term(term(1)).is_some_and(TermView::has_preedit));
    // Terminal 2's row, the keys still in the preview.
    select_term(&mut app, term(2));
    let out = app
        .frame(vec![commit("你")])
        .platform_output
        .ime
        .expect("the preview of 2 takes text");
    assert!(out.should_interrupt_composition);
    assert!(!app.ime.showing());
    assert!(!app.mirror.term(term(1)).is_some_and(TermView::has_preedit));
    assert!(!app.mirror.term(term(2)).is_some_and(TermView::has_preedit));
    assert_eq!(
        typed(&app.take_sent()),
        vec![],
        "the late commit reaches neither terminal"
    );
    // A new composition after the interrupt goes to the new preview.
    app.frame(vec![commit("吗")]);
    assert_eq!(typed(&app.take_sent()), vec![(term(2), "吗".to_owned())]);
}

#[test]
fn the_keys_leaving_the_preview_end_its_composition() {
    let mut app = streamed_preview(40, 3);
    app.frame(vec![preedit("ni")]);
    assert!(streamed_screen(&app).is_some_and(TermView::has_preedit));
    // A click on a row gives the list the keys.
    let at = row_center(&app, 1);
    for pressed in [true, false] {
        app.frame(
            FrameIn::new(vec![egui::Event::PointerMoved(at), primary(at, pressed)]).after(0.1),
        );
    }
    assert_ne!(
        app.overview.as_ref().expect("open").keyboard(),
        KeyboardAt::Preview
    );
    // The click is applied after the frame's boundary: the composition ends
    // before the next frame's first unit, so its late commit is dropped.
    app.frame(vec![commit("你")]);
    assert!(!app.ime.showing());
    assert!(!streamed_screen(&app).is_some_and(TermView::has_preedit));
    assert_eq!(typed(&app.take_sent()), vec![]);
}

#[test]
fn the_overview_closing_ends_the_previews_composition() {
    let mut app = streamed_preview(40, 3);
    app.frame(vec![preedit("ni")]);
    app.close_overview();
    let out = app
        .frame(vec![commit("你")])
        .platform_output
        .ime
        .expect("the window's terminal takes text");
    assert!(out.should_interrupt_composition);
    assert!(!app.ime.showing());
    assert_eq!(
        typed(&app.take_sent()),
        vec![],
        "the late commit is dropped"
    );
}

#[test]
fn the_preedit_follows_the_preview_from_the_streamed_screen_to_the_windows() {
    let mut app = streamed_preview(40, 3);
    app.frame(vec![preedit("ni")]);
    // Terminal 9 joins this window's layout: its streamed screen becomes
    // the window's copy, the composition goes on there.
    app.show(split(SplitDir::Right, term(1), term(9)));
    app.refresh_overview();
    app.frame(FrameIn::idle().after(0.1));
    assert!(app.ime.showing(), "the preview's terminal did not change");
    let own = app.mirror.term(term(9)).expect("adopted");
    assert_eq!(row_text(&own.grid, 1), "   ni");
    assert_eq!(row_text(&painted(&mut app), 1), "   ni");
    app.frame(vec![commit("你")]);
    assert_eq!(typed(&app.take_sent()), vec![(term(9), "你".to_owned())]);
    assert!(!app.mirror.term(term(9)).is_some_and(TermView::has_preedit));
}

#[test]
fn the_preedit_follows_the_preview_from_the_windows_screen_to_the_streamed_one() {
    // Terminal 9 of another window that a pane of this window shows too:
    // the window's copy is the screen the preview paints.
    let mut app = previewing_nine(true, true, false);
    for _ in 0..2 {
        app.frame(FrameIn::idle().after(0.1));
    }
    move_keyboard(&mut app, KeyboardAt::Preview);
    app.frame(vec![preedit("ni")]);
    assert!(app.mirror.term(term(9)).is_some_and(TermView::has_preedit));
    // 9 leaves this window's layout: the preview streams it now.
    app.show(split(SplitDir::Right, term(1), term(2)));
    app.refresh_overview();
    // The window's copy of 9 is pruned when 9 leaves the layout, so the preedit left with it.
    assert!(
        app.mirror.term(term(9)).is_none(),
        "the window's copy is gone"
    );
    let mut u = update(9, 1);
    u.cols = 40;
    u.rows = 6;
    u.cursor.col = 3;
    u.cursor.row = 1;
    app.overview.as_mut().expect("open").apply_preview(&u);
    app.frame(FrameIn::idle().after(0.1));
    assert!(app.ime.showing(), "the preview's terminal did not change");
    let streamed = streamed_screen(&app).expect("streamed");
    assert_eq!(row_text(&streamed.grid, 1), "   ni");
    assert_eq!(row_text(&painted(&mut app), 1), "   ni");
    app.take_sent();
    app.frame(vec![commit("你")]);
    assert_eq!(typed(&app.take_sent()), vec![(term(9), "你".to_owned())]);
}

#[test]
fn keys_during_a_preedit_do_not_reach_the_previewed_terminal() {
    let mut app = streamed_preview(40, 3);
    app.frame(vec![
        preedit("n"),
        press(Key::Backspace),
        text("b"),
        press(Key::Enter),
        press(Key::Escape),
    ]);
    let sent = app.take_sent();
    assert_eq!(keyed(&sent), vec![], "{sent:?}");
    assert_eq!(typed(&sent), vec![]);
    // The composition ends: the keys are the terminal's again.
    app.frame(vec![preedit(""), press(Key::Backspace)]);
    assert_eq!(keyed(&app.take_sent()), vec![term(9)]);
}
