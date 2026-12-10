//! Validation of server messages.

use super::limits::{
    CapError, MAX_ACTIVITY_ENTRIES, MAX_ACTIVITY_OUTPUT, MAX_AGENT_ID, MAX_COMMAND,
    MAX_CONSENT_TEXT, MAX_LAYOUT_NODES, MAX_LINK_BYTES, MAX_LINK_RANGES, MAX_NOTIFY_BODY,
    MAX_NOTIFY_TITLE, MAX_OVERVIEW_TERMINALS, MAX_SEARCH_ERROR, MAX_STATUS_MSG, MAX_TITLE,
    MAX_VISIBLE_MATCHES, MAX_WORKSPACES, check_dim, check_len, check_name, check_path, check_token,
};
use crate::{
    BranchView, ContextView, LinkTargetView, LinkView, OverviewTerminal, SearchOutcome, ServerMsg,
    TermUpdate, TerminalView,
};

/// The per-terminal caps shared by the workspace and the Overview.
fn check_terminal_view(term: &TerminalView) -> Result<(), CapError> {
    if let Some(ctx) = &term.context {
        check_context(ctx)?;
    }
    if let Some(msg) = &term.status_msg {
        check_len("status message", msg.len(), MAX_STATUS_MSG)?;
    }
    if let Some(agent) = &term.agent {
        check_len("agent adapter", agent.adapter.len(), MAX_AGENT_ID)?;
    }
    if let Some(profile) = &term.profile {
        check_len("profile", profile.chars().count(), MAX_TITLE)?;
        if profile.contains('\0') {
            return Err(CapError::BadText { field: "profile" });
        }
    }
    if let Some(cmd) = &term.held_command {
        check_len("held command", cmd.len(), MAX_COMMAND)?;
    }
    Ok(())
}

fn check_overview_terminal(term: &OverviewTerminal) -> Result<(), CapError> {
    check_terminal_view(&term.view)?;
    check_name("terminal title", &term.title)?;
    if let Some(cwd) = &term.cwd {
        check_path("cwd", cwd)?;
    }
    Ok(())
}

fn check_context(ctx: &ContextView) -> Result<(), CapError> {
    check_path("repo", &ctx.repo)?;
    check_name("repo name", &ctx.repo_name)?;
    if let Some(worktree) = &ctx.worktree {
        check_path("worktree", worktree)?;
    }
    match &ctx.branch {
        BranchView::Named(b) | BranchView::Detached(b) => check_name("branch", b),
        BranchView::Unknown => Ok(()),
    }
}

/// The caps on an Overview: counts across the whole view, then each field.
fn check_overview(view: &crate::OverviewView) -> Result<(), CapError> {
    check_len("overview workspaces", view.workspaces.len(), MAX_WORKSPACES)?;
    let mut tabs = 0usize;
    let mut terminals = 0usize;
    for w in &view.workspaces {
        check_name("workspace name", &w.name)?;
        tabs = tabs.saturating_add(w.tabs.len());
        check_len("overview tabs", tabs, MAX_OVERVIEW_TERMINALS)?;
        for tab in &w.tabs {
            check_name("tab title", &tab.title)?;
            terminals = terminals.saturating_add(tab.terminals.len());
            check_len("overview terminals", terminals, MAX_OVERVIEW_TERMINALS)?;
            for term in &tab.terminals {
                check_overview_terminal(term)?;
            }
        }
        if let Some(scratch) = &w.scratch_terminal {
            terminals = terminals.saturating_add(1);
            check_len("overview terminals", terminals, MAX_OVERVIEW_TERMINALS)?;
            check_overview_terminal(scratch)?;
        }
    }
    Ok(())
}

/// A screen update's dimensions and counts agree with each other.
fn check_update(u: &TermUpdate) -> Result<(), CapError> {
    check_dim("cols", u.cols)?;
    check_dim("rows", u.rows)?;
    check_len("changed rows", u.changed.len(), usize::from(u.rows))?;
    for row in &u.changed {
        if row.index >= u.rows {
            return Err(CapError::TooLarge {
                field: "row index",
                limit: usize::from(u.rows) - 1,
                actual: usize::from(row.index),
            });
        }
    }
    if u.row_starts.len() != usize::from(u.rows) {
        return Err(CapError::CountMismatch {
            field: "row starts",
            expected: usize::from(u.rows),
            actual: u.row_starts.len(),
        });
    }
    Ok(())
}

/// A link: at most [`MAX_LINK_RANGES`] ranges, and every string of its target at most [`MAX_LINK_BYTES`] bytes.
fn check_link(link: &LinkView) -> Result<(), CapError> {
    check_len("link ranges", link.ranges.len(), MAX_LINK_RANGES)?;
    let text = match &link.target {
        LinkTargetView::Url(s)
        | LinkTargetView::File { path: s, .. }
        | LinkTargetView::RefusedScheme(s)
        | LinkTargetView::RefusedHost(s) => s,
    };
    check_len("link target", text.len(), MAX_LINK_BYTES)
}

/// Checks the sizes in a server message before the client allocates or indexes by them.
///
/// # Errors
/// Returns the first [`CapError`] found.
#[allow(clippy::too_many_lines)] // one arm per variant: the match names every message
pub fn validate_server_msg(msg: &ServerMsg) -> Result<(), CapError> {
    match msg {
        ServerMsg::TermUpdate(u) => check_update(u),
        ServerMsg::SearchResult {
            outcome: SearchOutcome::BadPattern(message),
            ..
        } => check_len("search error", message.len(), MAX_SEARCH_ERROR),
        ServerMsg::SearchMatches { matches, .. } => {
            check_len("search matches", matches.len(), MAX_VISIBLE_MATCHES)
        }
        ServerMsg::Link {
            link: Some(link), ..
        } => check_link(link),
        ServerMsg::Workspace(w) => {
            for tab in &w.tabs {
                check_len("layout nodes", tab.layout.nodes.len(), MAX_LAYOUT_NODES)?;
            }
            check_len(
                "terminals",
                w.terminals.len(),
                jetty_core::MAX_WORKSPACE_TERMINALS,
            )?;
            for term in &w.terminals {
                check_terminal_view(term)?;
            }
            if let Some(repo) = &w.repo {
                check_path("repo", repo)?;
            }
            check_name("workspace name", &w.name)
        }
        ServerMsg::Workspaces(list) => {
            check_len("workspaces", list.len(), MAX_WORKSPACES)?;
            for w in list {
                check_name("workspace name", &w.name)?;
                if let Some(repo) = &w.repo {
                    check_path("repo", repo)?;
                }
            }
            Ok(())
        }
        ServerMsg::RepoOffer {
            repo, repo_name, ..
        } => {
            check_path("repo", repo)?;
            check_name("repo name", repo_name)
        }
        ServerMsg::Activity { entries, .. } => {
            check_len("activity entries", entries.len(), MAX_ACTIVITY_ENTRIES)?;
            for e in entries {
                check_len("command", e.command.len(), MAX_COMMAND)?;
            }
            Ok(())
        }
        ServerMsg::ActivityOutput { text, .. } => {
            check_len("activity output", text.len(), MAX_ACTIVITY_OUTPUT)
        }
        ServerMsg::ConsentRequest(c) => {
            check_len("consent adapter", c.adapter.len(), MAX_AGENT_ID)?;
            check_len("consent path", c.path.len(), MAX_CONSENT_TEXT)?;
            check_len("consent addition", c.addition.len(), MAX_CONSENT_TEXT)
        }
        ServerMsg::TerminalNotification(n) => {
            if let Some(title) = &n.title {
                check_len(
                    "notification title",
                    title.chars().count(),
                    MAX_NOTIFY_TITLE,
                )?;
            }
            check_len("notification body", n.body.chars().count(), MAX_NOTIFY_BODY)
        }
        ServerMsg::Overview(view) => check_overview(view),
        ServerMsg::Raise { activation_token } => check_token(activation_token.as_ref()),
        ServerMsg::ClosedSessions(sessions) => {
            for s in sessions {
                if let Some(cmd) = &s.last_command {
                    check_len("last command", cmd.len(), MAX_COMMAND)?;
                }
                if let Some(profile) = &s.profile {
                    check_len("profile", profile.chars().count(), MAX_TITLE)?;
                }
            }
            Ok(())
        }
        // No cap applies to these: ids, flags and positions, or text bounded only by the frame.
        ServerMsg::Welcome { .. }
        | ServerMsg::Incompatible { .. }
        | ServerMsg::SelectedText { .. }
        | ServerMsg::ForegroundBusy { .. }
        | ServerMsg::Notice { .. }
        | ServerMsg::WindowClosed
        | ServerMsg::OpenWindow { .. }
        | ServerMsg::TabDropOffered { .. }
        | ServerMsg::OpenOverview { .. }
        | ServerMsg::OverviewRequest(_)
        | ServerMsg::Span { .. }
        | ServerMsg::SearchResult {
            outcome: SearchOutcome::Found(_) | SearchOutcome::NotFound | SearchOutcome::Gone,
            ..
        }
        | ServerMsg::NeedsYou { .. }
        | ServerMsg::SizeReleased { .. }
        | ServerMsg::HandedOff
        | ServerMsg::Link { link: None, .. } => Ok(()),
    }
}
