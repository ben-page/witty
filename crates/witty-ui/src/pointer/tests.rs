//! The pointer state: separator drags, held presses and what a release reports.

use super::*;
use witty_core::{Rect, SplitDir};

fn t(n: u64) -> TerminalId {
    TerminalId::from(n)
}

fn sep() -> Separator {
    let r = Rect {
        x: 0.0,
        y: 0.0,
        w: 10.0,
        h: 10.0,
    };
    Separator {
        node: 0,
        dir: SplitDir::Right,
        grab: r,
        area: r,
        a: t(1),
        b: t(2),
    }
}

/// Every drag on at once, and a press held.
fn all_on() -> PointerState {
    let mut p = PointerState::default();
    p.start_sep_drag(sep(), TabId::from(1));
    p.start_panel_drag(t(1), 400.0);
    p.start_scroll_drag(ScrollDrag {
        term: t(2),
        grab_dy: 3.0,
        last_sent: 7,
    });
    p.start_edge_drag(0.4);
    p.start_selection_drag(t(3));
    p.hold(ReportedPress {
        term: t(2),
        button: 0,
        cell: Cell { row: 2, col: 1 },
    });
    p
}

#[test]
fn ending_every_drag_ends_all_five_and_gives_back_what_ended() {
    let mut p = all_on();
    assert!(p.dragging());
    let ended = p.end_drags();
    assert!(!p.dragging(), "{p:?}");
    assert_eq!(ended.sep.map(|s| s.tab), Some(TabId::from(1)));
    assert_eq!(ended.panel.map(|d| d.term), Some(t(1)));
    assert_eq!(ended.edge, Some(0.4));
    assert_eq!(ended.selection, Some(t(3)));
    assert!(p.holds_press(), "a press is not a drag");
}

#[test]
fn a_new_state_holds_nothing() {
    let mut p = all_on();
    p.motion_reported(t(2), Cell { row: 6, col: 5 });
    p = PointerState::default();
    assert!(!p.dragging() && !p.holds_press());
    assert_eq!(p.last_report_cell(), None);
}

#[test]
fn motion_moves_the_cell_of_each_press_held_in_its_terminal() {
    let mut p = PointerState::default();
    p.hold(ReportedPress {
        term: t(1),
        button: 0,
        cell: Cell { row: 0, col: 0 },
    });
    p.hold(ReportedPress {
        term: t(2),
        button: 2,
        cell: Cell { row: 1, col: 1 },
    });
    let moved = Cell { row: 4, col: 4 };
    p.motion_reported(t(2), moved);
    assert_eq!(p.reported(0).map(|r| r.cell), Some(Cell { row: 0, col: 0 }));
    assert_eq!(p.reported(2).map(|r| r.cell), Some(moved));
    assert_eq!(p.last_report_cell(), Some(moved));
    assert_eq!(p.lowest_held().map(|r| r.term), Some(t(1)));
    assert_eq!(p.let_go(0).map(|r| r.term), Some(t(1)));
    assert_eq!(p.let_go(0), None, "released once");
    assert_eq!(p.let_go(7), None, "no such button");
}
