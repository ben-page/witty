//! Where the list is when the Overview opens: at the top, or scrolled just
//! far enough to show the selected row, wherever it was when last closed.

use witty_protocol::AttachTo;

use super::super::empty_window::EmptyWindow;
use super::*;

/// The focused terminal when its row is near the top of the list.
const NEAR: u64 = 1;
/// The focused terminal when its row is the last, far past the first
/// viewport.
const FAR: u64 = 2;

/// The crash notice, then `witty`, shown here, with forty terminals between
/// 1 and 2 (`last`), all Working, so every one is listed in both groupings.
fn long_view(app: &ClientApp) -> OverviewView {
    let mut view = witty_view(app);
    view.crash_protection_off = Some(CrashProtectionOffView::KeeperLost);
    let mut last = overview_term(term(FAR), StatusView::Working);
    last.view.title = witty_protocol::WireName::cut("last");
    let terms = &mut view.workspaces[0].tabs[0].terminals;
    *terms = [overview_term(term(NEAR), StatusView::Working)].into();
    let between = (100..140).map(|n| overview_term(term(n), StatusView::Working));
    for t in between.chain([last]) {
        terms.try_push(t).expect("within the cap");
    }
    view
}

/// A window showing terminals 1 and 2, its Overview grouped by `group` and
/// not opened yet.
fn window(group: witty_core::OverviewGrouping) -> ClientApp {
    let mut app = ClientApp::for_test();
    app.client_state.overview.group = group;
    app.show(split(SplitDir::Right, term(1), term(2)));
    app.add_term(term(1), term_view(80, 24, 0, 0));
    app.add_term(term(2), term_view(80, 24, 0, 0));
    app
}

/// [`long_view`] without its last `cut` terminals.
fn shorter_view(app: &ClientApp, cut: usize) -> OverviewView {
    let mut view = long_view(app);
    let terms = &mut view.workspaces[0].tabs[0].terminals;
    let kept: Vec<_> = terms.iter().take(terms.len() - cut).cloned().collect();
    *terms = [].into();
    for t in kept {
        terms.try_push(t).expect("within the cap");
    }
    view
}

/// One frame, 0.1 s after the last.
fn frame_of(app: &mut ClientApp) -> egui::FullOutput {
    app.frame(FrameIn::idle().after(0.1))
}

/// Opens the Overview with terminal `focus` focused, `blank` frames before
/// its view arrives, and returns the first frame drawn with the view.
fn open(app: &mut ClientApp, focus: u64, blank: usize) -> egui::FullOutput {
    app.give_keyboard(term(focus));
    app.open_overview(OverviewRequest::Show);
    for _ in 0..blank {
        frame_of(app);
    }
    let view = long_view(app);
    app.overview_view(view);
    let out = frame_of(app);
    assert_eq!(selected_terminal(app), Some(term(focus)));
    out
}

/// The list's scroll offset as last drawn.
fn offset(app: &ClientApp) -> f32 {
    app.overview.as_ref().expect("open").list_offset()
}

/// The offset of a list scrolled to its end.
fn end(app: &ClientApp) -> f32 {
    let list = app
        .overview_layout(AREA, app.mirror.area())
        .expect("open")
        .0
        .list;
    let height = *app
        .overview
        .as_ref()
        .expect("open")
        .row_tops()
        .last()
        .expect("a height");
    height - list.height()
}

/// The bottom of terminal `id`'s row in the list.
fn bottom_of(app: &ClientApp, id: u64) -> f32 {
    let ov = app.overview.as_ref().expect("open");
    let row = ov
        .rows()
        .iter()
        .position(|r| matches!(r, Row::Terminal { id: x, .. } if *x == term(id)))
        .expect("its row");
    ov.row_tops()[row + 1]
}

/// Scrolls the list to its end by the wheel, then lets egui's smoothing of
/// the wheel run out, so none of it is left for the next opening.
fn scroll_to_the_end(app: &mut ClientApp) {
    wheel_down(app);
    for _ in 0..10 {
        frame_of(app);
    }
    assert!(end(app) > 400.0, "far longer than its viewport");
    assert!((offset(app) - end(app)).abs() < 0.5, "at the end");
}

/// Whether the crash notice is wholly in view.
fn notice_shown(out: &egui::FullOutput) -> bool {
    in_list(out, AREA).0
}

const GROUPS: [witty_core::OverviewGrouping; 2] = [
    witty_core::OverviewGrouping::Status,
    witty_core::OverviewGrouping::Workspace,
];

/// Runs `check` on the first frame with the view of each opening with
/// `focus` focused: in both groupings, the first one and after the list was
/// closed at its top and at its end, with the view there at once and after
/// two frames. The very first frame of the first Overview has no output to
/// check: egui only measures its sheet.
fn every_opening(focus: u64, check: impl Fn(&ClientApp, Option<&egui::FullOutput>, &str)) {
    for group in GROUPS {
        for blank in [0, 2] {
            for closed_at in [None, Some("top"), Some("end")] {
                let mut app = window(group);
                if let Some(at) = closed_at {
                    open(&mut app, NEAR, 0);
                    if at == "end" {
                        scroll_to_the_end(&mut app);
                    }
                    app.close_overview();
                    frame_of(&mut app);
                }
                let case = format!("{group:?}, {blank} blank, closed at {closed_at:?}");
                let out = open(&mut app, focus, blank);
                let drawn = closed_at.is_some() || blank > 0;
                check(&app, drawn.then_some(&out), &case);
                // It stays there.
                let out = frame_of(&mut app);
                check(&app, Some(&out), &format!("{case}, the next frame"));
            }
        }
    }
}

#[test]
fn the_list_opens_at_the_top_when_the_selected_row_is_in_view_there() {
    every_opening(NEAR, |app, out, case| {
        assert!(offset(app).abs() < 0.01, "{case}: {}", offset(app));
        assert!(out.is_none_or(notice_shown), "{case}");
    });
}

#[test]
fn the_list_opens_with_a_row_further_down_at_its_bottom() {
    every_opening(FAR, |app, out, case| {
        // The last row, so its bottom is the list's.
        let want = end(app);
        assert!((offset(app) - want).abs() < 0.5, "{case}: {}", offset(app));
        let last_only = |out| text_in_list(out, AREA, "last") && !notice_shown(out);
        assert!(out.is_none_or(last_only), "{case}");
    });
}

#[test]
fn a_row_in_the_middle_opens_as_the_last_whole_row_in_view() {
    for group in GROUPS {
        let mut app = window(group);
        open(&mut app, NEAR, 0);
        scroll_to_the_end(&mut app);
        app.close_overview();
        // Terminal 2 in the middle of the list.
        app.give_keyboard(term(FAR));
        app.open_overview(OverviewRequest::Show);
        let mut view = long_view(&app);
        view.workspaces[0].tabs[0].terminals[25].view.id = term(FAR);
        view.workspaces[0].tabs[0].terminals[41].view.id = term(124);
        app.overview_view(view);
        frame_of(&mut app);
        assert_eq!(selected_terminal(&app), Some(term(FAR)));
        let bottom = bottom_of(&app, FAR);
        let seen_to = offset(&app) + layout().list.height();
        assert!(
            (seen_to - bottom).abs() < 0.5,
            "{group:?}: {seen_to} {bottom}"
        );
    }
}

#[test]
fn a_later_view_leaves_the_list_where_the_user_scrolled_it() {
    for group in GROUPS {
        let mut app = window(group);
        open(&mut app, NEAR, 2);
        scroll_to_the_end(&mut app);
        let before = offset(&app);
        let mut view = long_view(&app);
        view.workspaces[0].tabs[0].terminals[0].view.status = StatusView::Done;
        app.overview_view(view);
        for _ in 0..2 {
            frame_of(&mut app);
            assert!((offset(&app) - before).abs() < 0.01, "{group:?}");
        }
    }
}

#[test]
fn opened_again_while_open_the_list_stays_where_it_is() {
    for group in GROUPS {
        let mut app = window(group);
        open(&mut app, NEAR, 0);
        scroll_to_the_end(&mut app);
        let before = offset(&app);
        app.open_overview(OverviewRequest::Show);
        for _ in 0..2 {
            frame_of(&mut app);
            assert!((offset(&app) - before).abs() < 0.01, "{group:?}");
        }
    }
}

#[test]
fn a_remembered_search_that_matches_nothing_opens_at_the_top() {
    for group in GROUPS {
        for focus in [NEAR, FAR] {
            let mut app = window(group);
            open(&mut app, NEAR, 0);
            scroll_to_the_end(&mut app);
            // Closed before another frame draws the search's empty list.
            let ov = app.overview.as_mut().expect("open");
            ov.set_query("nothing has this");
            app.close_overview();

            app.give_keyboard(term(focus));
            app.open_overview(OverviewRequest::Show);
            let view = long_view(&app);
            app.overview_view(view);
            for _ in 0..2 {
                let out = frame_of(&mut app);
                assert_eq!(selected_terminal(&app), None);
                assert!(offset(&app).abs() < 0.01, "{group:?} {focus}");
                assert!(notice_shown(&out), "{group:?} {focus}");
            }
            // Cleared, the list moves only as far as the selected row needs.
            app.overview.as_mut().expect("open").set_query("");
            for _ in 0..2 {
                frame_of(&mut app);
                assert_eq!(selected_terminal(&app), Some(term(focus)));
                let want = if focus == NEAR { 0.0 } else { end(&app) };
                assert!((offset(&app) - want).abs() < 0.5, "{group:?} {focus}");
            }
        }
    }
}

#[test]
fn an_overview_that_fills_its_window_opens_at_the_top_too() {
    for (group, blank) in GROUPS.into_iter().flat_map(|g| [(g, 0), (g, 2)]) {
        // The view is built in a window that has a workspace to list.
        let view = long_view(&window(group));
        let mut app = ClientApp::for_test();
        app.client_state.overview.group = group;
        app.empty = EmptyWindow::new(&AttachTo::Overview);
        app.open_overview(OverviewRequest::Show);
        app.overview_view(view.clone());
        frame_of(&mut app);
        scroll_to_the_end(&mut app);
        // A lost connection takes the Overview with it.
        app.forget_overview_on_reconnect();
        app.open_overview(OverviewRequest::Show);
        for _ in 0..blank {
            frame_of(&mut app);
        }
        app.overview_view(view);
        frame_of(&mut app);
        assert_eq!(selected_terminal(&app), Some(term(NEAR)));
        let at = offset(&app);
        assert!(at.abs() < 0.01, "{group:?}, {blank} blank: {at}");
    }
}

/// Checks that the list is at its end now and stays there for 50 frames
/// `dt` seconds apart.
fn stays_at_the_end(app: &mut ClientApp, dt: f64, case: &str) {
    for n in 0..50 {
        let (at, want) = (offset(app), end(app));
        assert!(
            (at - want).abs() < 0.5,
            "{case}, frame {n}: {at}, not {want}"
        );
        app.frame(FrameIn::idle().after(dt));
    }
}

#[test]
fn a_list_that_grew_while_closed_opens_at_the_selected_row_and_stays_there() {
    for group in GROUPS {
        for (cut, dt) in [(1, 0.016), (1, 0.1), (20, 0.016), (20, 0.1)] {
            let mut app = window(group);
            app.give_keyboard(term(NEAR));
            app.open_overview(OverviewRequest::Show);
            let view = shorter_view(&app, cut);
            app.overview_view(view);
            for _ in 0..3 {
                app.frame(FrameIn::idle().after(dt));
            }
            assert!(end(&app) > 1.0, "longer than its viewport");
            app.close_overview();
            app.frame(FrameIn::idle().after(dt));
            // A hidden window opens it and takes the view without drawing.
            app.give_keyboard(term(FAR));
            app.open_overview(OverviewRequest::Show);
            app.frame(FrameIn::idle().after(dt).hidden());
            let view = long_view(&app);
            app.overview_view(view);
            app.frame(FrameIn::idle().after(dt));
            stays_at_the_end(&mut app, dt, &format!("{group:?}, {cut} more, {dt} s"));
        }
    }
}

#[test]
fn end_in_the_frame_the_list_grew_goes_to_the_new_end_and_stays_there() {
    for dt in [0.016, 0.1] {
        let mut app = window(GROUPS[1]);
        app.open_overview(OverviewRequest::Show);
        let view = shorter_view(&app, 20);
        app.overview_view(view);
        for _ in 0..3 {
            app.frame(FrameIn::idle().after(dt));
        }
        let view = long_view(&app);
        app.overview_view(view);
        app.frame(FrameIn::new(vec![press_with(Key::End, Modifiers::NONE)]).after(dt));
        assert_eq!(selected_terminal(&app), Some(term(FAR)));
        stays_at_the_end(&mut app, dt, &format!("{dt} s"));
    }
}

#[test]
fn a_list_closed_while_it_bounced_off_its_end_opens_still() {
    let mut app = window(GROUPS[1]);
    open(&mut app, NEAR, 0);
    scroll_to_the_end(&mut app);
    // A trackpad's momentum runs into the end of the list.
    let momentum = vec![
        Event::PointerMoved(pos2(300.0, 300.0)),
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -60.0),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
            source: egui::MouseWheelSource::Momentum,
        },
    ];
    app.frame(FrameIn::new(momentum).after(0.016));
    app.close_overview();
    for _ in 0..10 {
        frame_of(&mut app);
    }
    open(&mut app, NEAR, 0);
    for n in 0..20 {
        assert!(offset(&app).abs() < 0.01, "frame {n}: {}", offset(&app));
        app.frame(FrameIn::idle().after(0.016));
    }
}

#[test]
fn a_list_with_no_room_at_first_opens_at_the_selected_row_once_it_has_some() {
    let tiny = Rect::from_min_size(AREA.min, egui::vec2(AREA.width(), 100.0));
    assert!(frame::layout(tiny, tiny, true).list.height() <= 0.0);
    for group in GROUPS {
        for focus in [NEAR, FAR] {
            let mut app = window(group);
            app.give_keyboard(term(focus));
            app.open_overview(OverviewRequest::Show);
            let mut view = long_view(&app);
            let terms = &mut view.workspaces[0].tabs[0].terminals;
            terms[25].view.id = term(FAR);
            terms[41].view.id = term(124);
            app.overview_view(view);
            for _ in 0..2 {
                app.frame(FrameIn::idle().after(0.1).screen(tiny));
            }
            for _ in 0..2 {
                frame_of(&mut app);
                let want = if focus == NEAR {
                    0.0
                } else {
                    bottom_of(&app, FAR) - layout().list.height()
                };
                let at = offset(&app);
                assert!(
                    (at - want).abs() < 0.5,
                    "{group:?} {focus}: {at}, not {want}"
                );
            }
        }
    }
}
