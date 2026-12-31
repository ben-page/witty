//! The list by status: a heading per status, the quiet terminals folded
//! under Quiet, then Recently closed. A child of `model`, so it reaches the
//! row builders there.

use witty_protocol::{OverviewWorkspace, SessionView, StatusView, WindowId};

use super::{SCRATCH_TITLE, terminal_matches, terminal_row, terminal_title};
use crate::overview::row_types::{Collapsed, Keep, Row, STATUS_ORDER};
use crate::status::listed_status;

pub(super) fn status_view(
    order: &[&OverviewWorkspace],
    closed: &[SessionView],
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
                _ => listed_status(&t.view),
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

    closed_rows(closed, query, collapsed, out);
}

/// Recently closed: a header with its sessions whose title or folder holds the
/// lowercased `query`, folded unless searching; nothing when none is left.
fn closed_rows(closed: &[SessionView], query: &str, collapsed: &Collapsed, out: &mut Vec<Row>) {
    let searching = !query.is_empty();
    let sessions: Vec<&SessionView> = closed
        .iter()
        .filter(|s| super::matches(query, &s.title, "", s.cwd.as_deref(), None))
        .collect();
    if sessions.is_empty() {
        return;
    }
    let folded = collapsed.closed() && !searching;
    out.push(Row::ClosedHeader {
        count: sessions.len(),
        collapsed: folded,
    });
    if !folded {
        out.extend(sessions.into_iter().map(|s| Row::Closed {
            session: s.id,
            title: s.title.to_string(),
            cwd: s.cwd.as_deref().map(str::to_owned),
            has_command: s.last_command.as_deref().is_some_and(|c| !c.is_empty()),
        }));
    }
}
