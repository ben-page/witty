//! The list's tests: when the rows are rebuilt, and how a selected row
//! keeps its place across rebuilds. Logic level only.

use jetty_protocol::{StatusView, WorkspaceId};

use super::list_state::ListState;
use super::tests::{by_workspace, four_is, mine, overlay_sample, t};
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
        v.workspaces[0].tabs[1].terminals[0].title =
            jetty_protocol::WireChars::cut(format!("cargo {n}"));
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
