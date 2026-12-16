//! The Overview says, as its first row, that crash protection is off (#442).

use egui::{Key, Modifiers};
use jetty_protocol::CrashProtectionOffView::{self, KeeperLost, NoKeeper};
use jetty_protocol::{OverviewView, WindowId};

use super::feedback::{Feedback, ListFeedback};
use super::overlay::OverviewState;
use super::row_text::{Lines, ROW_H, ROW2_H};
use super::row_text_tests::tops_of;
use super::tests::{facts, mine, open, overlay_sample, press, services, t};
use super::*;
use crate::test_events::press_with;

/// The overlay's sample view with crash protection `off`.
fn sample(off: Option<CrashProtectionOffView>) -> OverviewView {
    let mut v = overlay_sample();
    v.crash_protection_off = off;
    v
}

fn list(v: &OverviewView, group: GroupBy, query: &str) -> Vec<Row> {
    let opts = ListOptions {
        group,
        query: query.to_owned(),
        ..Default::default()
    };
    let here = Some(WindowId::from(1));
    rows(v, &[], &opts, &Collapsed::default(), here, None)
}

/// The row the Overview shows while crash protection is `off`.
fn notice(off: CrashProtectionOffView) -> Row {
    let [text, detail] = off.lines().map(str::to_owned);
    Row::Notice {
        text,
        detail: Some(detail),
    }
}

/// The open overlay with crash protection off, as its rows show it.
fn opened() -> OverviewState {
    let mut s = open();
    take(&mut s, sample(Some(KeeperLost)));
    assert_eq!(s.rows().first(), Some(&notice(KeeperLost)));
    s
}

/// The overlay takes `v` from the server and rebuilds its rows.
fn take(s: &mut OverviewState, v: OverviewView) {
    s.set_view(v);
    s.refresh(&[], mine());
}

fn selected_terminal(s: &OverviewState) -> Option<jetty_protocol::TerminalId> {
    match s.selected_row() {
        Some(Row::Terminal { id, .. }) => Some(*id),
        _ => None,
    }
}

#[test]
fn the_crash_notice_is_first_in_each_grouping_and_under_a_search() {
    for off in [KeeperLost, NoKeeper] {
        let mut v = sample(Some(off));
        v.truncated = true;
        v.desktop = services(true, false, false);
        for group in [GroupBy::Workspace, GroupBy::Status] {
            for query in ["", "no such terminal"] {
                let r = list(&v, group, query);
                assert_eq!(r.first(), Some(&notice(off)), "{group:?} {query:?}: {r:?}");
                let notices = r.iter().filter(|r| matches!(r, Row::Notice { .. }));
                assert_eq!(notices.count(), 4, "{group:?} {query:?}: {r:?}");
            }
        }
    }
}

#[test]
fn a_protected_server_shows_no_crash_notice() {
    for group in [GroupBy::Workspace, GroupBy::Status] {
        let r = list(&sample(None), group, "");
        assert!(
            !r.iter().any(|r| matches!(r, Row::Notice { .. })),
            "{group:?}: {r:?}"
        );
    }

    // Back on while the Overview is open: the row goes at the next refresh,
    // and the selection stays on its terminal.
    let mut s = opened();
    press(&mut s, &press_with(Key::ArrowDown, Modifiers::NONE));
    assert_eq!(selected_terminal(&s), Some(t(2)));
    take(&mut s, sample(None));
    assert!(!s.rows().iter().any(|r| matches!(r, Row::Notice { .. })));
    assert_eq!(selected_terminal(&s), Some(t(2)));
}

#[test]
fn the_crash_notice_takes_two_lines_at_every_width() {
    let mut v = sample(Some(KeeperLost));
    v.desktop = services(true, false, true);
    for group in [GroupBy::Workspace, GroupBy::Status] {
        let r = list(&v, group, "");
        for (status, header) in [(false, false), (false, true), (true, false), (true, true)] {
            let lines = Lines { status, header };
            let tops = tops_of(&r, group, lines);
            assert_eq!(tops[1] - tops[0], ROW2_H, "{group:?} {lines:?}");
            // The desktop notice after it has one line.
            assert_eq!(tops[2] - tops[1], ROW_H, "{group:?} {lines:?}");
        }
    }
}

#[test]
fn the_crash_notice_is_never_selected() {
    let mut s = opened();
    press(&mut s, &press_with(Key::Home, Modifiers::NONE));
    let first = s.selected_row().cloned();
    assert!(
        matches!(first, Some(Row::Workspace { .. })),
        "the first selectable row: {first:?}"
    );
    press(&mut s, &press_with(Key::ArrowUp, Modifiers::NONE));
    assert_eq!(s.selected_row().cloned(), first);
    let click = Feedback {
        list: ListFeedback {
            press: Some((0, 1.0)),
            clicked: Some(0),
            select: Some(0),
            ..ListFeedback::default()
        },
        ..Feedback::default()
    };
    s.apply(click, facts());
    assert_eq!(s.selected_row().cloned(), first);
}
