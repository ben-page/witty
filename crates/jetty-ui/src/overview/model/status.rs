//! The list by status: a heading per status, the quiet terminals folded
//! under Quiet. A child of `model`, so it reaches the row builders there.

use jetty_protocol::{OverviewWorkspace, StatusView, WindowId};

use super::{SCRATCH_TITLE, terminal_matches, terminal_row, terminal_title};
use crate::overview::row_types::{Collapsed, Keep, Row, STATUS_ORDER};

pub(super) fn status_view(
    order: &[&OverviewWorkspace],
    query: &str,
    collapsed: &Collapsed,
    here: Option<WindowId>,
    keep: Option<Keep>,
    out: &mut Vec<Row>,
) {
    // The status each terminal is listed under, with its row.
    let mut placed: Vec<(StatusView, Row)> = Vec::new();
    for ws in order {
        let is_here = here.is_some() && ws.window == here;
        let tabs = ws.tabs.iter().flat_map(|tab| {
            tab.terminals
                .iter()
                .map(|t| (t, Some(tab.id), terminal_title(t, &tab.title)))
        });
        // The scratch terminal follows its workspace's tabs: the badge
        // counts it, so the view lists it.
        let scratch = ws
            .scratch_terminal
            .iter()
            .map(|t| (t, None, SCRATCH_TITLE.to_owned()));
        for (t, tab, title) in tabs.chain(scratch) {
            if !terminal_matches(query, ws, &title, t) {
                continue;
            }
            let under = match keep {
                Some(k) if k.term == t.view.id => k.status,
                _ => t.view.status,
            };
            placed.push((under, terminal_row(ws, tab, &title, t, is_here, false)));
        }
    }

    for status in STATUS_ORDER {
        let rows: Vec<&Row> = placed
            .iter()
            .filter(|(s, _)| *s == status)
            .map(|(_, r)| r)
            .collect();
        if !rows.is_empty() {
            out.push(Row::StatusHeader {
                status,
                count: rows.len(),
            });
            out.extend(rows.into_iter().cloned());
        }
    }

    let quiet: Vec<&Row> = placed
        .iter()
        .filter(|(s, _)| !STATUS_ORDER.contains(s))
        .map(|(_, r)| r)
        .collect();
    if !quiet.is_empty() {
        let folded = collapsed.quiet() && query.is_empty();
        out.push(Row::QuietHeader {
            count: quiet.len(),
            collapsed: folded,
        });
        if !folded {
            out.extend(quiet.into_iter().cloned());
        }
    }
}
