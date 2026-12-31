//! The Overview's rows: notices, sections, sub-groups, terminals and, by status, Recently
//! closed.
//!
//! `row_types` holds the row and option types. Here are the list's entry
//! point and the row builders its children share: `status` (the list by
//! status) and `workspace` (the list by workspace, with its worktree groups
//! and repo line), which takes its repository and worktree names from
//! `crate::context`.

mod status;
mod workspace;

use status::status_view;
#[cfg(test)]
pub(super) use workspace::repo_line;
use workspace::workspace_view;

use witty_protocol::{
    MAX_OVERVIEW_TERMINALS, OverviewTerminal, OverviewView, OverviewWorkspace, SessionView,
    StatusView, TabId, TerminalView, WindowId, asks_line,
};

use super::row_types::{Collapsed, GroupBy, Keep, ListOptions, Row};
use crate::context::branch_label;
use crate::search::SEARCH_CUT_NOTICE;

/// The title the scratch terminal's row carries.
pub(super) const SCRATCH_TITLE: &str = "scratch";

/// A terminal with the tab it sits in.
struct Entry<'a> {
    term: &'a OverviewTerminal,
    tab: Option<TabId>,
    title: String,
}

/// The title a terminal's row shows: its own, else its tab's.
pub(crate) fn terminal_title(t: &OverviewTerminal, tab_title: &str) -> String {
    if !t.title.is_empty() {
        t.title.to_string()
    } else if !tab_title.is_empty() {
        tab_title.to_owned()
    } else {
        "terminal".to_owned()
    }
}

/// The rows of the list: the notices, then the terminals grouped as `opts.group`
/// says. `here` is the window drawing the list (`None` for a window with no
/// workspace).
///
/// By workspace: every workspace (this window's first, then the other shown
/// ones in the server's order, then detached ones, newest detached first)
/// with its terminals. A terminal shows when it
/// matches `opts.filter` or is `keep` (the selected row, pinned while its
/// status no longer matches), and matches the query; a workspace with
/// nothing left disappears. Recently closed is not listed. Inside a workspace the
/// terminals are grouped by worktree when its terminals are in more than one
/// (those without context follow ungrouped); in one worktree or none they
/// are listed in tab order with no group. The scratch terminal is last.
///
/// By status: a heading per status that has terminals (see
/// [`STATUS_ORDER`](super::row_types::STATUS_ORDER)), its terminals in workspace, tab, then pane order (a
/// workspace's scratch terminal after its tabs), and Quiet last for the idle
/// ones, then Recently closed (folded unless searching, its sessions matched
/// by title or folder, absent when none is left); the filter is left out. `keep` lists
/// its terminal under the status it was selected in.
///
/// A non-empty query opens every fold.
#[must_use]
pub fn rows(
    view: &OverviewView,
    closed: &[SessionView],
    opts: &ListOptions,
    collapsed: &Collapsed,
    here: Option<WindowId>,
    keep: Option<Keep>,
) -> Vec<Row> {
    let mut out = notices(view, opts.query_cut);
    let mut order = ordered_workspaces(view);
    if here.is_some() {
        // Stable: the rest keep their order.
        order.sort_by_key(|w| w.window != here);
    }
    let query = opts.query.trim().to_lowercase();
    match opts.group {
        GroupBy::Workspace => {
            workspace_view(&order, opts, &query, collapsed, here, keep, &mut out);
        }
        GroupBy::Status => status_view(&order, closed, &query, collapsed, here, keep, &mut out),
    }
    out
}

/// What the Overview says when the server cut it at its cap (#367). It names [`MAX_OVERVIEW_TERMINALS`].
pub(super) const CUT_NOTICE: &str = "Showing the first 1,024 terminals.";
const _: () = assert!(MAX_OVERVIEW_TERMINALS == 1024);

/// What the user should know before the list: that crash protection is off
/// first (running programs are at risk), then that the search text was cut
/// (`query_cut`), then that the list is cut, then the desktop services that
/// are missing.
fn notices(view: &OverviewView, query_cut: bool) -> Vec<Row> {
    let mut out = Vec::new();
    if let Some(off) = view.crash_protection_off {
        let [text, detail] = off.lines().map(str::to_owned);
        out.push(Row::Notice {
            text,
            detail: Some(detail),
        });
    }
    if query_cut {
        out.push(Row::Notice {
            text: SEARCH_CUT_NOTICE.to_owned(),
            detail: None,
        });
    }
    if view.truncated {
        out.push(Row::Notice {
            text: CUT_NOTICE.to_owned(),
            detail: None,
        });
    }
    if view.desktop.checked {
        if !view.desktop.tray_host {
            out.push(Row::Notice {
                text: "No system tray found: the tray icon needs a StatusNotifier host \
                       (GNOME needs the AppIndicator extension)."
                    .to_owned(),
                detail: None,
            });
        }
        if !view.desktop.notification_service {
            out.push(Row::Notice {
                text: "No notification service found: install one, such as mako or dunst, \
                       for desktop notifications."
                    .to_owned(),
                detail: None,
            });
        }
    }
    out
}

/// Whether a terminal matches `query` (lowercased and trimmed, as [`rows`]
/// makes it): a substring of its title, workspace name, folder or branch
/// label.
pub(super) fn matches(
    query: &str,
    title: &str,
    ws_name: &str,
    folder: Option<&str>,
    branch: Option<&str>,
) -> bool {
    query.is_empty()
        || [Some(title), Some(ws_name), folder, branch]
            .into_iter()
            .flatten()
            .any(|field| field.to_lowercase().contains(query))
}

fn terminal_matches(
    query: &str,
    ws: &OverviewWorkspace,
    title: &str,
    t: &OverviewTerminal,
) -> bool {
    // The branch label is only built when there is something to match.
    query.is_empty() || {
        let branch = t
            .view
            .context
            .as_ref()
            .and_then(|c| branch_label(&c.branch));
        matches(
            query,
            title,
            &ws.name,
            t.view.cwd.as_deref(),
            branch.as_deref(),
        )
    }
}

/// The workspaces in list order: shown ones as the server sent them, then
/// detached ones, newest detached first.
pub(super) fn ordered_workspaces(view: &OverviewView) -> Vec<&OverviewWorkspace> {
    let mut ordered: Vec<&OverviewWorkspace> = view
        .workspaces
        .iter()
        .filter(|w| w.window.is_some())
        .collect();
    let mut detached: Vec<&OverviewWorkspace> = view
        .workspaces
        .iter()
        .filter(|w| w.window.is_none())
        .collect();
    detached.sort_by_key(|w| std::cmp::Reverse(w.detached_at_unix));
    ordered.extend(detached);
    ordered
}

/// The status a terminal is listed under and shows: Needs you while its agent asks the user, whatever its own is.
pub(super) fn listed_status(t: &TerminalView) -> StatusView {
    if t.needs_user() {
        StatusView::NeedsYou
    } else {
        t.status
    }
}

fn terminal_row(
    ws: &OverviewWorkspace,
    tab: Option<TabId>,
    title: &str,
    t: &OverviewTerminal,
    here: bool,
    grouped: bool,
) -> Row {
    Row::Terminal {
        id: t.view.id,
        ws: ws.id,
        tab,
        title: title.to_owned(),
        ws_name: ws.name.to_string(),
        folder: t.view.cwd.as_deref().map(str::to_owned),
        status: listed_status(&t.view),
        asks: t.view.asking().map(|other| asks_line(other)),
        progress: t.view.progress,
        branch: t
            .view
            .context
            .as_ref()
            .and_then(|c| branch_label(&c.branch)),
        attention: t.attention,
        here,
        grouped,
    }
}

pub(super) fn selectable(r: &Row) -> bool {
    matches!(
        r,
        Row::Terminal { .. }
            | Row::Workspace { .. }
            | Row::ClosedHeader { .. }
            | Row::QuietHeader { .. }
            | Row::Closed { .. }
    )
}

/// The row `delta` selectable rows (terminals, workspaces, the Recently
/// closed and Quiet headers, closed sessions) from
/// `current`, stopping at the first and last; notices, groups, status headings
/// are skipped (the
/// headers are selectable so the keyboard can fold and open them). From no selection (or a row that is not
/// selectable) a positive `delta` starts at the next selectable row, a
/// negative one at the previous; `None` only when nothing is selectable.
/// `rows` are borrowed in order: a slice of them, or the list's entries'.
#[must_use]
pub fn select_next<'a>(
    rows: impl IntoIterator<Item = &'a Row>,
    current: Option<usize>,
    delta: isize,
) -> Option<usize> {
    let sel: Vec<usize> = rows
        .into_iter()
        .enumerate()
        .filter(|(_, r)| selectable(r))
        .map(|(i, _)| i)
        .collect();
    if sel.is_empty() {
        return None;
    }
    let last = sel.len() - 1;
    let pos = match current {
        None => {
            return Some(if delta >= 0 { sel[0] } else { sel[last] });
        }
        Some(c) => match sel.binary_search(&c) {
            Ok(p) => p,
            // Not selectable: step onto the neighbour in the direction of travel.
            Err(p) => {
                return Some(if delta >= 0 {
                    sel[p.min(last)]
                } else {
                    sel[p.saturating_sub(1)]
                });
            }
        },
    };
    let target = pos.saturating_add_signed(delta).min(last);
    Some(sel[target])
}
