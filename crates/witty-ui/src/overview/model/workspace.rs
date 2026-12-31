//! The list by workspace: each workspace's section with its terminals,
//! sub-grouped by worktree, and the repo line of a workspace's header
//! (Recently closed is in the status view). A child of `model`, so it
//! reaches the row builders there.

use std::collections::{HashMap, HashSet};

use witty_protocol::{ContextView, OverviewTerminal, OverviewWorkspace, WindowId};

use super::{Entry, SCRATCH_TITLE, terminal_matches, terminal_row, terminal_title};
use crate::context::{RepoLabels, WorktreeLabels, branch_label, worktree_key};
use crate::overview::row_types::{Collapsed, Keep, ListOptions, Place, Row, StateFilter};
use crate::status::listed_status;

/// What every section of one list shares.
struct Sections<'a> {
    /// A workspace with no terminal shown is left out.
    hide_empty: bool,
    /// Folded workspaces are listed open.
    open_all: bool,
    collapsed: &'a Collapsed,
    /// The window drawing the list.
    here: Option<WindowId>,
    labels: RepoLabels<'a>,
}

pub(super) fn workspace_view(
    order: &[&OverviewWorkspace],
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
    let sections = Sections {
        hide_empty: filter != StateFilter::All || searching,
        open_all: searching,
        collapsed,
        here,
        // Every terminal's, shown or not: hiding a clone must not rename the other.
        labels: RepoLabels::of(order.iter().flat_map(|ws| {
            tab_contexts(ws).chain(
                ws.scratch_terminal
                    .iter()
                    .filter_map(|t| t.view.context.as_ref()),
            )
        })),
    };
    for ws in order {
        let shown = |t: &OverviewTerminal, title: &str| {
            (filter.shows(listed_status(&t.view)) || kept == Some(t.view.id))
                && terminal_matches(query, ws, title, t)
        };
        workspace_rows(ws, &sections, &shown, out);
    }
}

/// The git contexts of the terminals in `ws`'s tabs, in tab then pane order.
fn tab_contexts(ws: &OverviewWorkspace) -> impl Iterator<Item = &ContextView> {
    ws.tabs
        .iter()
        .flat_map(|tab| &tab.terminals)
        .filter_map(|t| t.view.context.as_ref())
}

fn workspace_rows(
    ws: &OverviewWorkspace,
    sections: &Sections<'_>,
    shown: &dyn Fn(&OverviewTerminal, &str) -> bool,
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
    if sections.hide_empty && entries.is_empty() && scratch.is_none() {
        return;
    }

    let contexts: Vec<&ContextView> = tab_contexts(ws).collect();
    let here = sections.here.is_some() && ws.window == sections.here;
    let folded = sections.collapsed.workspace(ws.id) && !sections.open_all;
    out.push(Row::Workspace {
        id: ws.id,
        name: ws.name.to_string(),
        repo_line: if entries.is_empty() && ws.tabs.iter().all(|tab| tab.terminals.is_empty()) {
            ws.tabs
                .first()
                .map_or_else(String::new, |tab| tab.title.to_string())
        } else {
            repo_line(&ws.name, &contexts, &sections.labels)
        },
        place: ws.window.map_or(Place::Detached, Place::Window),
        here,
        collapsed: folded,
    });
    if folded {
        return;
    }

    // Sub-groups only when the workspace spans worktrees; in one, the
    // header already names it.
    if spans_worktrees(&contexts) {
        worktree_groups(ws, &contexts, &entries, here, out);
    } else {
        for e in &entries {
            out.push(terminal_row(ws, e.tab, &e.title, e.term, here, false));
        }
    }
    if let Some(t) = scratch {
        out.push(terminal_row(ws, None, SCRATCH_TITLE, t, here, false));
    }
}

/// `entries` under a [`Row::Group`] per worktree, in order of first
/// appearance, then those without context, ungrouped. The headings are told
/// apart among all of the workspace's `contexts`, shown or not.
fn worktree_groups(
    ws: &OverviewWorkspace,
    contexts: &[&ContextView],
    entries: &[Entry<'_>],
    here: bool,
    out: &mut Vec<Row>,
) {
    let labels = WorktreeLabels::of(contexts.iter().copied());
    let mut groups: Vec<(&ContextView, Vec<&Entry<'_>>)> = Vec::new();
    let mut group_of: HashMap<&str, usize> = HashMap::new();
    for e in entries {
        if let Some(c) = &e.term.view.context {
            let at = *group_of.entry(worktree_key(c)).or_insert(groups.len());
            match groups.get_mut(at) {
                Some((_, members)) => members.push(e),
                None => groups.push((c, vec![e])),
            }
        }
    }
    for (c, members) in groups {
        out.push(Row::Group {
            label: labels.get(c).to_owned(),
            git: members
                .first()
                .filter(|_| here)
                .map(|e| (ws.id, e.term.view.id)),
        });
        for e in members {
            out.push(terminal_row(ws, e.tab, &e.title, e.term, here, true));
        }
    }
    for e in entries.iter().filter(|e| e.term.view.context.is_none()) {
        out.push(terminal_row(ws, e.tab, &e.title, e.term, here, false));
    }
}

/// Whether `contexts` are in more than one worktree.
fn spans_worktrees(contexts: &[&ContextView]) -> bool {
    contexts
        .first()
        .is_some_and(|f| contexts.iter().any(|c| worktree_key(c) != worktree_key(f)))
}

/// What a workspace's header shows of its terminals' git `contexts`, each
/// repo by its label in `labels`:
/// - none: nothing;
/// - one repo in one worktree: `repo · branch`, the branch the most of them
///   report (a tie goes to the first reported; left out when none is known);
///   `repo` is left out when its label is the workspace's own name
///   (`ws_name`), leaving `· branch`;
/// - one repo in several worktrees: the repo, or nothing when its label is
///   the workspace's own name;
/// - several repos: a label each, in order of first appearance, joined by
///   `, `.
pub(in crate::overview) fn repo_line(
    ws_name: &str,
    contexts: &[&ContextView],
    labels: &RepoLabels<'_>,
) -> String {
    let Some(first) = contexts.first() else {
        return String::new();
    };
    if contexts.iter().any(|c| c.repo != first.repo) {
        let mut seen: HashSet<&str> = HashSet::new();
        let repos: Vec<&str> = contexts
            .iter()
            .filter(|c| seen.insert(&c.repo))
            .map(|c| labels.get(c))
            .collect();
        return repos.join(", ");
    }
    let label = labels.get(first);
    let repo = if label == ws_name { "" } else { label };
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
