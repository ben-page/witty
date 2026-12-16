//! The Overview says when the server cut it at its cap (#367).

use super::model::CUT_NOTICE;
use super::tests::{idle, tab, view, ws};
use super::*;
use jetty_protocol::{OverviewView, WindowId};

fn cut(truncated: bool) -> OverviewView {
    let mut v = view(vec![ws(
        1,
        "notes",
        Some(1),
        None,
        vec![tab(1, "main", vec![idle(1)])],
    )]);
    v.truncated = truncated;
    v
}

fn list(group: GroupBy, query: &str) -> ListOptions {
    ListOptions {
        group,
        query: query.to_owned(),
        ..Default::default()
    }
}

fn cut_rows(v: &OverviewView, group: GroupBy, query: &str) -> Vec<Row> {
    rows(
        v,
        &[],
        &list(group, query),
        &Collapsed::default(),
        Some(WindowId::from(1)),
        None,
    )
}

fn is_cut_notice(r: &Row) -> bool {
    matches!(r, Row::Notice { text, .. } if text == CUT_NOTICE)
}

#[test]
fn a_cut_overview_says_so_first_in_each_grouping_and_under_a_query_that_matches_nothing() {
    let v = cut(true);
    for (group, query) in [
        (GroupBy::Workspace, ""),
        (GroupBy::Status, ""),
        (GroupBy::Workspace, "no such terminal"),
        (GroupBy::Status, "no such terminal"),
    ] {
        let r = cut_rows(&v, group, query);
        assert!(
            r.first().is_some_and(is_cut_notice),
            "{group:?} {query:?}: {r:?}"
        );
    }
    assert_eq!(CUT_NOTICE, "Showing the first 1,024 terminals.");
}

#[test]
fn an_uncut_overview_says_nothing_of_it() {
    for group in [GroupBy::Workspace, GroupBy::Status] {
        let r = cut_rows(&cut(false), group, "");
        assert!(!r.iter().any(is_cut_notice), "{group:?}: {r:?}");
    }
}
