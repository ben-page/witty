//! The list's tests: when the rows are rebuilt, and how a selected row
//! keeps its place across rebuilds. Logic level only.

use witty_protocol::{CrashProtectionOffView, StatusView, WorkspaceId};

use witty_config::RowLayout;

use super::feedback::ListFeedback;
use super::list_state::ListState;
use super::model::selectable;
use super::row_text::{ROW_H, ROW2_H};
use super::tests::{by_workspace, four_is, mine, overlay_sample, t, tab, term, view, ws};
use super::{GroupBy, ListOptions, Row, StateFilter};

/// The list as the overlay opened in window 1 has it in the workspace view
/// (which most tests use), with terminal 1 focused and the view in.
fn open() -> ListState {
    let mut s = ListState::new(by_workspace(), Some(t(1)));
    s.set_view(overlay_sample());
    s.refresh(&[], mine());
    s
}

/// The status view (the default), with Quiet opened.
fn open_by_status() -> ListState {
    let mut s = ListState::new(ListOptions::default(), Some(t(1)));
    s.set_view(overlay_sample());
    s.toggle_quiet();
    s.refresh(&[], mine());
    s
}

/// The rows, in order.
fn rows(s: &ListState) -> Vec<&Row> {
    s.rows().collect()
}

fn row_of(s: &ListState, id: u64) -> usize {
    s.rows()
        .position(|r| matches!(r, Row::Terminal { id: x, .. } if *x == t(id)))
        .expect("the terminal's row")
}

/// The heading terminal `id` is listed under in the status view (`Idle` for
/// Quiet), or `None` when it is not listed.
fn heading_of(s: &ListState, id: u64) -> Option<StatusView> {
    let rows = rows(s);
    let i = rows
        .iter()
        .position(|r| matches!(r, Row::Terminal { id: x, .. } if *x == t(id)))?;
    rows[..i].iter().rev().find_map(|r| match r {
        Row::StatusHeader { status, .. } => Some(*status),
        Row::QuietHeader { .. } => Some(StatusView::Idle),
        _ => None,
    })
}

#[test]
fn rows_are_rebuilt_only_when_their_inputs_change() {
    let mut s = open();
    let built = s.rebuilds();
    s.refresh(&[], mine());
    s.refresh(&[], mine());
    assert_eq!(s.rebuilds(), built);
    s.set_filter(StateFilter::Only(StatusView::Done));
    s.refresh(&[], mine());
    assert_eq!(s.rebuilds(), built + 1);
    s.toggle_workspace(WorkspaceId::from(3));
    s.refresh(&[], mine());
    assert_eq!(s.rebuilds(), built + 2);
    s.set_view(overlay_sample());
    s.refresh(&[], mine());
    assert_eq!(s.rebuilds(), built + 3);
    s.invalidate();
    s.refresh(&[], mine());
    assert_eq!(s.rebuilds(), built + 4);
}

#[test]
fn the_status_view_holds_a_selected_row_under_its_heading_across_rebuilds() {
    let mut s = open();
    s.set_group(GroupBy::Status);
    s.set_view(overlay_sample());
    s.refresh(&[], mine());
    s.select(row_of(&s, 4));
    let under_done = |s: &ListState| {
        let rows = rows(s);
        let Some(i) = rows
            .iter()
            .position(|r| matches!(r, Row::Terminal { id, .. } if *id == t(4)))
        else {
            return false;
        };
        rows[..i].iter().rev().find_map(|r| match r {
            Row::StatusHeader { status, .. } => Some(*status),
            Row::QuietHeader { .. } => Some(StatusView::Idle),
            _ => None,
        }) == Some(StatusView::Done)
    };
    assert!(under_done(&s));
    // Terminal 4 goes idle, then another update arrives.
    for n in 0..2 {
        let mut v = overlay_sample();
        v.workspaces[2].tabs[0].terminals[0].view.status = StatusView::Idle;
        v.workspaces[0].tabs[1].terminals[0].view.title =
            witty_protocol::WireChars::cut(format!("cargo {n}"));
        s.set_view(v);
        s.refresh(&[], mine());
        assert!(under_done(&s), "after update {n}");
    }
}

#[test]
fn a_pin_is_not_reused_after_the_selection_left_and_came_back() {
    let mut s = open_by_status();
    s.select(row_of(&s, 4));
    s.set_view(four_is(StatusView::Idle));
    s.refresh(&[], mine());
    assert_eq!(heading_of(&s, 4), Some(StatusView::Done));
    // Off and back before the rows are rebuilt: the pin went with the
    // selection, so 4 is listed under its status as it is now.
    s.select(row_of(&s, 3));
    s.select(row_of(&s, 4));
    s.set_view(four_is(StatusView::Idle));
    s.refresh(&[], mine());
    assert_eq!(heading_of(&s, 4), Some(StatusView::Idle));
}

/// Four workspaces (the first folded when `fold_first`), each with two tabs
/// of two terminals: cards with headers, tab headings and gaps.
fn cards() -> ListState {
    let n = |w: u64, k: u64| w * 100 + k;
    let workspaces = (1..=4)
        .map(|w| {
            let tabs = (1..=2)
                .map(|k| {
                    let terms = (1..=2)
                        .map(|i| term(n(w, k * 10 + i), "zsh", StatusView::Idle))
                        .collect();
                    tab(n(w, k), "tab", terms)
                })
                .collect();
            ws(w, &format!("ws{w}"), Some(w), None, tabs)
        })
        .collect();
    let mut s = ListState::new(by_workspace(), Some(t(111)));
    s.set_view(view(workspaces));
    s.refresh(&[], mine());
    s
}

/// A list's last drawn height, as the view reports it.
fn drawn(s: &mut ListState, viewport_height: f32) {
    s.keep_metrics(&ListFeedback {
        viewport_height,
        ..ListFeedback::default()
    });
}

/// The selectable rows' indices.
fn selectable_rows(s: &ListState) -> Vec<usize> {
    (0..s.entries().len())
        .filter(|&i| selectable(&s.entries()[i].row))
        .collect()
}

/// Where a page key from row `from` goes, by the rule: at most `height`
/// from its top, at least the next selectable row, stopping at the end.
fn paged(s: &mut ListState, from: usize, forward: bool) -> usize {
    assert!(s.select(from));
    let to = s.page_target(forward).unwrap_or(from);
    s.select(to);
    to
}

#[test]
fn a_page_key_moves_at_most_one_list_height() {
    // Every start, both ways, heights from a sliver to several cards:
    // with two-line headers (a narrow list), with one-line ones, folded.
    for (layout, width) in [
        (RowLayout::TwoLine, 100.0),
        (RowLayout::OneLine, 2000.0),
        (RowLayout::Auto, 400.0),
    ] {
        for fold in [false, true] {
            let mut s = cards();
            if fold {
                s.toggle_workspace(WorkspaceId::from(2));
                s.refresh(&[], mine());
            }
            s.set_lines(layout, width);
            let sel = selectable_rows(&s);
            let tops: Vec<f32> = s.entries().iter().map(|e| e.top).collect();
            for height in [1.0, 20.0, 24.0, 60.0, 130.0, 200.0, 333.0, 5000.0] {
                drawn(&mut s, height);
                for (p, &from) in sel.iter().enumerate() {
                    let top = |i: usize| tops[i];
                    // Forward.
                    let to = paged(&mut s, from, true);
                    let next = sel.get(p + 1).copied().unwrap_or(from);
                    let beyond = sel.get(sel.iter().position(|&i| i == to).unwrap() + 1);
                    assert!(
                        to == next || top(to) - top(from) <= height,
                        "{layout:?} fold {fold} h {height}: {from} -> {to} moved too far"
                    );
                    assert!(
                        beyond.is_none_or(|&b| top(b) - top(from) > height),
                        "{layout:?} fold {fold} h {height}: {from} -> {to} stopped short"
                    );
                    // Back.
                    let to = paged(&mut s, from, false);
                    let prev = p.checked_sub(1).map_or(from, |q| sel[q]);
                    assert!(
                        to == prev || top(from) - top(to) <= height,
                        "{layout:?} fold {fold} h {height}: {from} <- {to} moved too far"
                    );
                    let at = sel.iter().position(|&i| i == to).unwrap();
                    assert!(
                        at == 0 || top(from) - top(sel[at - 1]) > height,
                        "{layout:?} fold {fold} h {height}: {from} <- {to} stopped short"
                    );
                }
            }
        }
    }
}

#[test]
fn a_page_key_takes_the_next_row_when_the_viewport_is_shorter_than_one() {
    let mut s = cards();
    drawn(&mut s, 3.0);
    let sel = selectable_rows(&s);
    assert_eq!(paged(&mut s, sel[1], true), sel[2]);
    assert_eq!(paged(&mut s, sel[1], false), sel[0]);
}

#[test]
fn the_last_page_stops_at_the_last_row_and_the_first_at_the_first() {
    let mut s = cards();
    drawn(&mut s, 100_000.0);
    let sel = selectable_rows(&s);
    assert_eq!(paged(&mut s, sel[3], true), *sel.last().unwrap());
    assert_eq!(
        paged(&mut s, *sel.last().unwrap(), true),
        *sel.last().unwrap()
    );
    assert_eq!(paged(&mut s, sel[3], false), sel[0]);
    assert_eq!(paged(&mut s, sel[0], false), sel[0]);
}

#[test]
fn a_page_key_skips_the_status_views_headings() {
    let mut s = open_by_status();
    s.set_lines(RowLayout::TwoLine, 100.0);
    drawn(&mut s, 5000.0);
    let last = *selectable_rows(&s).last().unwrap();
    let first = selectable_rows(&s)[0];
    assert!(selectable(&s.entries()[last].row));
    assert_eq!(paged(&mut s, first, true), last);
    // One short page from the first row lands on a terminal, not a heading.
    drawn(&mut s, 40.0);
    let to = paged(&mut s, first, true);
    assert!(selectable(&s.entries()[to].row));
    assert!(to > first);
}

/// Twelve idle terminals under Quiet, `unit` high each, paged by heights
/// at and just over whole rows.
fn equal_rows(layout: RowLayout, width: f32, unit: f32) {
    // Twelve idle terminals under Quiet, one line each: every row is as
    // tall as the next.
    let terms = (1..=12).map(|i| term(i, "zsh", StatusView::Idle)).collect();
    let mut s = ListState::new(ListOptions::default(), None);
    s.set_view(view(vec![ws(
        1,
        "a",
        Some(1),
        None,
        vec![tab(10, "t", terms)],
    )]));
    s.toggle_quiet();
    s.refresh(&[], mine());
    s.set_lines(layout, width);
    let sel = selectable_rows(&s);
    // The first selectable row is the Quiet header: page from the terminals.
    let sel = &sel[1..];
    let step = s.entries()[sel[1]].top - s.entries()[sel[0]].top;
    assert!(
        (step - unit).abs() < 0.01,
        "a row is {step} high, not {unit}"
    );
    assert!(
        sel.windows(2)
            .all(|w| (s.entries()[w[1]].top - s.entries()[w[0]].top - step).abs() < 0.01),
        "the rows differ in height"
    );
    for rows in 1..=5_u8 {
        // Exactly the rows' height, and a point more: both hold `rows` rows
        // (as the old `floor(height / unit)` did).
        for extra in [0.0, 1.0] {
            drawn(&mut s, f32::from(rows) * step + extra);
            let to = paged(&mut s, sel[0], true);
            assert_eq!(
                sel.iter().position(|&i| i == to),
                Some(usize::from(rows)),
                "{rows} rows and {extra}"
            );
        }
    }
}

#[test]
fn rows_of_equal_height_page_as_many_rows_as_the_viewport_holds() {
    equal_rows(RowLayout::OneLine, 2000.0, ROW_H);
}

#[test]
fn two_line_rows_of_equal_height_page_as_many_rows_as_the_viewport_holds() {
    equal_rows(RowLayout::TwoLine, 100.0, ROW2_H);
}

#[test]
fn before_the_list_is_drawn_a_page_is_ten_selectable_rows() {
    let mut s = cards();
    let sel = selectable_rows(&s);
    assert!(sel.len() > 11);
    assert_eq!(paged(&mut s, sel[0], true), sel[10]);
    assert_eq!(paged(&mut s, sel[11], false), sel[1]);
    // A zero height (no room for the list) is a drawn list: one row.
    drawn(&mut s, 0.0);
    assert_eq!(paged(&mut s, sel[0], true), sel[1]);
    assert_eq!(paged(&mut s, sel[5], false), sel[4]);
}

#[test]
fn a_click_on_the_first_selectable_row_does_not_scroll_it_from_under_the_next_press() {
    // Scrolled past the notice, the workspace header under it in view.
    let mut v = overlay_sample();
    v.crash_protection_off = Some(CrashProtectionOffView::KeeperLost);
    let mut s = open();
    s.set_view(v);
    s.refresh(&[], mine());
    let (viewport_height, offset) = (100.0, ROW2_H);
    s.keep_metrics(&ListFeedback {
        viewport_height,
        offset,
        ..ListFeedback::default()
    });
    s.press(1, 1.0);
    assert!(s.select(1));
    assert_eq!(s.scroll_to(viewport_height), None, "a press may follow");
    // A key ends the click sequence: the notice comes into view.
    s.release_rows();
    assert!(s.select(1));
    assert_eq!(s.scroll_to(viewport_height), Some(0.0));
}

/// [`cards`] as it opens, its last terminal focused and no row drawn yet,
/// with the crash notice above the rows.
fn opening(options: ListOptions) -> ListState {
    let mut v = cards().view().expect("a view").clone();
    v.crash_protection_off = Some(CrashProtectionOffView::KeeperLost);
    let mut s = ListState::new(options, Some(t(422)));
    s.set_view(v);
    s.refresh(&[], mine());
    s
}

#[test]
fn the_opening_places_the_row_where_the_line_mode_puts_it() {
    let mut s = opening(by_workspace());
    let one_line = s.span(row_of(&s, 422)).unwrap().1;
    // The line mode is set after the rows are built, just before the draw.
    s.set_lines(RowLayout::TwoLine, 100.0);
    let bottom = s.span(row_of(&s, 422)).unwrap().1;
    assert!(bottom > one_line);
    assert_eq!(s.scroll_to(100.0), Some(bottom - 100.0));
}

#[test]
fn a_search_that_matches_nothing_keeps_the_opening_for_the_focused_terminal() {
    // The notice is listed whatever the search, so there is a row, but none
    // to select.
    let mut s = opening(ListOptions {
        query: "nothing has this".into(),
        ..by_workspace()
    });
    assert_eq!((s.entries().len(), s.selected()), (1, None));
    assert_eq!(s.scroll_to(100.0), Some(0.0), "at the top");
    drawn(&mut s, 100.0);
    assert_eq!(s.scroll_to(100.0), None, "free to scroll");
    s.set_query(String::new(), false);
    s.refresh(&[], mine());
    let i = row_of(&s, 422);
    assert_eq!(s.selected(), Some(i));
    let bottom = s.span(i).unwrap().1;
    assert_eq!(s.scroll_to(100.0), Some(bottom - 100.0));
    drawn(&mut s, 100.0);
    assert_eq!(s.scroll_to(100.0), None, "used once");
}

#[test]
fn the_cut_search_row_does_not_scroll_the_list() {
    // The selected row is out of view, below and above what the list shows:
    // a row added over it moves it, and the list stays where the user left
    // it.
    for (focused, offset) in [(422, 0.0), (1, 300.0)] {
        let mut s = ListState::new(by_workspace(), Some(t(focused)));
        s.set_view(cards().view().expect("a view").clone());
        // Blank, so every terminal is still listed.
        s.set_query("  ".into(), false);
        s.refresh(&[], mine());
        s.keep_metrics(&ListFeedback {
            viewport_height: 100.0,
            offset,
            ..ListFeedback::default()
        });
        let before = s.selected().expect("the focused terminal");
        s.set_query("  ".into(), true);
        assert!(s.refresh(&[], mine()));
        assert_eq!(s.selected(), Some(before + 1), "one row over it");
        assert_eq!(s.scroll_to(100.0), None, "{focused}");
    }
}

#[test]
fn a_scroll_with_nothing_to_select_ends_the_opening() {
    let nothing = || {
        opening(ListOptions {
            query: "nothing has this".into(),
            ..by_workspace()
        })
    };
    // The notice alone is higher than the viewport: scrolled in the first
    // draw, or in a later one.
    for draws in [0, 1, 3] {
        let mut s = nothing();
        for _ in 0..draws {
            drawn(&mut s, 20.0);
        }
        s.keep_metrics(&ListFeedback {
            viewport_height: 20.0,
            offset: 8.0,
            ..ListFeedback::default()
        });
        s.set_query(String::new(), false);
        s.refresh(&[], mine());
        assert_eq!(s.selected(), Some(row_of(&s, 422)));
        assert_eq!(s.scroll_to(20.0), None, "after {draws} draws");
    }
}

#[test]
fn a_list_with_no_room_keeps_its_place_and_its_scroll_request() {
    let mut s = opening(by_workspace());
    let bottom = s.span(row_of(&s, 422)).unwrap().1;
    let no_room = |s: &mut ListState| {
        // What egui makes of an offset in a list with no height.
        s.keep_metrics(&ListFeedback {
            viewport_height: 0.0,
            offset: s.height(),
            ..ListFeedback::default()
        });
    };
    no_room(&mut s);
    assert_eq!(s.scroll_to(100.0), Some(bottom - 100.0), "still opening");
    // Scrolled by the user, then without room for a while.
    s.keep_metrics(&ListFeedback {
        viewport_height: 100.0,
        offset: 30.0,
        ..ListFeedback::default()
    });
    assert_eq!(s.scroll_to(100.0), None);
    no_room(&mut s);
    assert_eq!(s.scroll_to(100.0), Some(30.0), "back where it was");
}
