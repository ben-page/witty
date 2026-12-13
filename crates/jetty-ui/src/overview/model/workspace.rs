//! The list by workspace: each workspace's section with its terminals,
//! sub-grouped by worktree, then Recently closed, and the repo line of a
//! workspace's header. A child of `model`, so it reaches the row builders
//! there.

use jetty_protocol::{ContextView, OverviewTerminal, OverviewWorkspace, SessionView, WindowId};

use super::{Entry, SCRATCH_TITLE, terminal_matches, terminal_row, terminal_title};
use crate::context::branch_label;
use crate::overview::row_types::{Collapsed, Keep, ListOptions, Place, Row, StateFilter};

#[allow(clippy::too_many_arguments)] // the row builder's inputs are separate borrows of the view and the UI state
pub(super) fn workspace_view(
    order: &[&OverviewWorkspace],
    closed: &[SessionView],
    opts: &ListOptions,
    query: &str,
    collapsed: &Collapsed,
    here: Option<WindowId>,
    keep: Option<Keep>,
    out: &mut Vec<Row>,
) {
    let filter = opts.filter;
    let kept = keep.map(|k| k.term);
    let searching = !query.is_empty();
    for ws in order {
        let shown = |t: &OverviewTerminal, title: &str| {
            (filter.shows(t.view.status) || kept == Some(t.view.id))
                && terminal_matches(query, ws, title, t)
        };
        workspace_rows(
            ws,
            filter != StateFilter::All || searching,
            searching,
            &shown,
            collapsed,
            here,
            out,
        );
    }

    if filter != StateFilter::All {
        return;
    }
    let lower = |s: &SessionView| s.title.to_lowercase().contains(query);
    let sessions: Vec<&SessionView> = closed.iter().filter(|s| !searching || lower(s)).collect();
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

fn workspace_rows(
    ws: &OverviewWorkspace,
    hide_empty: bool,
    open_all: bool,
    shown: &dyn Fn(&OverviewTerminal, &str) -> bool,
    collapsed: &Collapsed,
    here: Option<WindowId>,
    out: &mut Vec<Row>,
) {
    let entries: Vec<Entry<'_>> = ws
        .tabs
        .iter()
        .flat_map(|tab| {
            tab.terminals.iter().map(|t| Entry {
                term: t,
                tab: Some(tab.id),
                title: terminal_title(t, &tab.title),
            })
        })
        .filter(|e| shown(e.term, &e.title))
        .collect();
    let scratch = ws
        .scratch_terminal
        .as_ref()
        .filter(|t| shown(t, SCRATCH_TITLE));
    if hide_empty && entries.is_empty() && scratch.is_none() {
        return;
    }

    let contexts: Vec<&ContextView> = ws
        .tabs
        .iter()
        .flat_map(|tab| &tab.terminals)
        .filter_map(|t| t.view.context.as_ref())
        .collect();
    let folded = collapsed.workspace(ws.id) && !open_all;
    out.push(Row::Workspace {
        id: ws.id,
        name: ws.name.to_string(),
        repo_line: repo_line(&ws.name, &contexts),
        place: ws.window.map_or(Place::Detached, Place::Window),
        here: here.is_some() && ws.window == here,
        collapsed: folded,
    });
    if folded {
        return;
    }
    let is_here = here.is_some() && ws.window == here;

    // Sub-groups only when the workspace spans worktrees; in one, the
    // header already names it.
    if spans_worktrees(&contexts) {
        worktree_groups(ws, &entries, is_here, out);
    } else {
        for e in &entries {
            out.push(terminal_row(ws, e.tab, &e.title, e.term, is_here, false));
        }
    }
    if let Some(t) = scratch {
        out.push(terminal_row(ws, None, SCRATCH_TITLE, t, is_here, false));
    }
}

/// `entries` under a [`Row::Group`] per worktree, in order of first
/// appearance, then those without context, ungrouped.
fn worktree_groups(
    ws: &OverviewWorkspace,
    entries: &[Entry<'_>],
    is_here: bool,
    out: &mut Vec<Row>,
) {
    let mut keys: Vec<(&str, String)> = Vec::new();
    for e in entries {
        if let Some(c) = &e.term.view.context {
            let key = worktree_key(c);
            if !keys.iter().any(|(k, _)| *k == key) {
                let label = c.worktree.as_deref().map_or_else(
                    || c.repo_name.to_string(),
                    |w| {
                        w.trim_end_matches('/')
                            .rsplit('/')
                            .next()
                            .unwrap_or(w)
                            .to_owned()
                    },
                );
                keys.push((key, label));
            }
        }
    }
    for (key, label) in keys {
        out.push(Row::Group { label });
        for e in entries {
            let in_group = e
                .term
                .view
                .context
                .as_ref()
                .is_some_and(|c| worktree_key(c) == key);
            if in_group {
                out.push(terminal_row(ws, e.tab, &e.title, e.term, is_here, true));
            }
        }
    }
    for e in entries.iter().filter(|e| e.term.view.context.is_none()) {
        out.push(terminal_row(ws, e.tab, &e.title, e.term, is_here, false));
    }
}

/// The worktree a context is in: its root, or the repository for a bare one.
fn worktree_key(c: &ContextView) -> &str {
    c.worktree.as_deref().unwrap_or(&c.repo)
}

/// Whether `contexts` are in more than one worktree.
fn spans_worktrees(contexts: &[&ContextView]) -> bool {
    contexts
        .first()
        .is_some_and(|f| contexts.iter().any(|c| worktree_key(c) != worktree_key(f)))
}

/// What a workspace's header shows of its terminals' git `contexts`:
/// - none: nothing;
/// - one repo in one worktree: `repo · branch`, the branch the most of them
///   report (a tie goes to the first reported; left out when none is known);
///   `repo` is left out when it is the workspace's own name (`ws_name`),
///   leaving `· branch`;
/// - one repo in several worktrees: the repo, or nothing when it is the
///   workspace's own name;
/// - several repos: their names in order of first appearance, joined by `, `.
pub(in crate::overview) fn repo_line(ws_name: &str, contexts: &[&ContextView]) -> String {
    let Some(first) = contexts.first() else {
        return String::new();
    };
    if contexts.iter().any(|c| c.repo != first.repo) {
        let mut names: Vec<&str> = Vec::new();
        for c in contexts {
            if !names.contains(&c.repo_name.as_str()) {
                names.push(&c.repo_name);
            }
        }
        return names.join(", ");
    }
    let repo = if first.repo_name == ws_name {
        ""
    } else {
        first.repo_name.as_str()
    };
    if spans_worktrees(contexts) {
        return repo.to_owned();
    }
    match most_reported_branch(contexts) {
        Some(b) if repo.is_empty() => format!("\u{b7} {b}"),
        Some(b) => format!("{repo} \u{b7} {b}"),
        None => repo.to_owned(),
    }
}

/// The branch label the most of `contexts` report (known branches only); a
/// tie goes to the one reported first.
fn most_reported_branch(contexts: &[&ContextView]) -> Option<String> {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for label in contexts.iter().filter_map(|c| branch_label(&c.branch)) {
        match counts.iter_mut().find(|(l, _)| *l == label) {
            Some((_, n)) => *n += 1,
            None => counts.push((label, 1)),
        }
    }
    let mut best: Option<(String, usize)> = None;
    for (label, n) in counts {
        if best.as_ref().is_none_or(|(_, m)| n > *m) {
            best = Some((label, n));
        }
    }
    best.map(|(label, _)| label)
}
