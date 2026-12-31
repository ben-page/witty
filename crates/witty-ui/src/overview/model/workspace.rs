//! The list by workspace: each workspace's section with its terminals,
//! sub-grouped by worktree, host or database, and the repo line of a workspace's header
//! (Recently closed is in the status view). A child of `model`, so it
//! reaches the row builders there.

use std::collections::{HashMap, HashSet};

use witty_protocol::{ContextView, OverviewTerminal, OverviewWorkspace, TerminalView, WindowId};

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
                    .filter_map(|t| t.view.local_context()),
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

/// The terminals in `ws`'s tabs, in tab then pane order.
fn tab_terminals(ws: &OverviewWorkspace) -> impl Iterator<Item = &TerminalView> {
    ws.tabs
        .iter()
        .flat_map(|tab| &tab.terminals)
        .map(|t| &t.view)
}

/// The git contexts of the terminals in `ws`'s tabs that work on this machine.
fn tab_contexts(ws: &OverviewWorkspace) -> impl Iterator<Item = &ContextView> {
    tab_terminals(ws).filter_map(TerminalView::local_context)
}

/// What a terminal is listed under when its workspace's terminals are in more than one place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum GroupKey<'a> {
    /// The heading of an ssh host or a database.
    Remote(&'a str),
    /// A worktree on this machine (see [`worktree_key`]).
    Worktree(&'a str),
}

impl<'a> GroupKey<'a> {
    /// `None` for a terminal on this machine that is in no repository.
    fn of(t: &'a TerminalView) -> Option<Self> {
        match &t.place {
            Some(remote) => Some(Self::Remote(&remote.heading)),
            None => t.local_context().map(|c| Self::Worktree(worktree_key(c))),
        }
    }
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

    // Sub-groups only when the workspace spans several places; in one, the
    // header or the terminals' titles already name it.
    if differ(tab_terminals(ws).filter_map(GroupKey::of)) {
        groups(ws, &contexts, &entries, here, out);
    } else {
        for e in &entries {
            out.push(terminal_row(ws, e.tab, &e.title, e.term, here, false));
        }
    }
    if let Some(t) = scratch {
        out.push(terminal_row(ws, None, SCRATCH_TITLE, t, here, false));
    }
}

/// `entries` under a [`Row::Group`] per host, database or worktree, in order of
/// first appearance, then those in none, ungrouped. The worktrees' headings are
/// told apart among all of the workspace's `contexts`, shown or not.
fn groups(
    ws: &OverviewWorkspace,
    contexts: &[&ContextView],
    entries: &[Entry<'_>],
    here: bool,
    out: &mut Vec<Row>,
) {
    let labels = WorktreeLabels::of(contexts.iter().copied());
    let mut groups: Vec<(GroupKey<'_>, Vec<&Entry<'_>>)> = Vec::new();
    let mut group_of: HashMap<GroupKey<'_>, usize> = HashMap::new();
    let mut ungrouped = Vec::new();
    for e in entries {
        let Some(key) = GroupKey::of(&e.term.view) else {
            ungrouped.push(e);
            continue;
        };
        let at = *group_of.entry(key).or_insert(groups.len());
        match groups.get_mut(at) {
            Some((_, members)) => members.push(e),
            None => groups.push((key, vec![e])),
        }
    }
    for (key, members) in groups {
        out.push(match key {
            GroupKey::Remote(heading) => Row::Group {
                label: heading.to_owned(),
                git: None,
            },
            GroupKey::Worktree(root) => Row::Group {
                label: labels.get(root).to_owned(),
                git: members
                    .first()
                    .filter(|_| here)
                    .map(|e| (ws.id, e.term.view.id)),
            },
        });
        for e in members {
            out.push(terminal_row(ws, e.tab, &e.title, e.term, here, true));
        }
    }
    for e in ungrouped {
        out.push(terminal_row(ws, e.tab, &e.title, e.term, here, false));
    }
}

/// Whether `keys` has two different ones.
fn differ<K: PartialEq>(mut keys: impl Iterator<Item = K>) -> bool {
    keys.next().is_some_and(|first| keys.any(|k| k != first))
}

/// What a workspace's header shows of its local terminals' git `contexts`, each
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
    if differ(contexts.iter().map(|c| worktree_key(c))) {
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
