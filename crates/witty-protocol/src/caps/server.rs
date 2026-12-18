//! Validation of server messages: the rules that span fields. Each text and list field caps itself
//! ([`crate::WireText`] and the other capped types refuse an over-cap value while it decodes), so what is left here
//! is what one field cannot know: a screen update's counts against its dimensions, the Overview's totals across its
//! lists, and one content rule no capped type carries (a profile name holds no NUL). An activation token's rule is
//! its type's ([`crate::WireToken`]).

use super::limits::{CapError, MAX_OVERVIEW_TERMINALS, check_dim, check_len};
use crate::{OverviewTerminal, OverviewView, SearchOutcome, ServerMsg, TermUpdate, TerminalView};

/// A terminal's profile name holds no NUL (the server leaves such a name out).
fn check_terminal_view(term: &TerminalView) -> Result<(), CapError> {
    match &term.profile {
        Some(profile) if profile.contains('\0') => Err(CapError::BadText { field: "profile" }),
        _ => Ok(()),
    }
}

/// The Overview's totals: at most [`MAX_OVERVIEW_TERMINALS`] tabs and terminals across every workspace.
fn check_overview(view: &OverviewView) -> Result<(), CapError> {
    let terminal = |term: &OverviewTerminal, terminals: &mut usize| {
        *terminals = terminals.saturating_add(1);
        check_len("overview terminals", *terminals, MAX_OVERVIEW_TERMINALS)?;
        check_terminal_view(&term.view)
    };
    let mut tabs = 0usize;
    let mut terminals = 0usize;
    for w in &view.workspaces {
        tabs = tabs.saturating_add(w.tabs.len());
        check_len("overview tabs", tabs, MAX_OVERVIEW_TERMINALS)?;
        for tab in &w.tabs {
            for term in &tab.terminals {
                terminal(term, &mut terminals)?;
            }
        }
        if let Some(scratch) = &w.scratch_terminal {
            terminal(scratch, &mut terminals)?;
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
    // `None`: unchanged since the last set, which the client keeps.
    if let Some(starts) = &u.row_starts
        && starts.len() != usize::from(u.rows)
    {
        return Err(CapError::CountMismatch {
            field: "row starts",
            expected: usize::from(u.rows),
            actual: starts.len(),
        });
    }
    Ok(())
}

/// Checks the rules a server message's fields cannot check alone, before the client allocates or indexes by them.
///
/// # Errors
/// Returns the first [`CapError`] found.
#[allow(clippy::too_many_lines)] // one arm per variant: the match names every message
pub fn validate_server_msg(msg: &ServerMsg) -> Result<(), CapError> {
    match msg {
        ServerMsg::TermUpdate(u) => check_update(u),
        ServerMsg::Workspace(w) => w.terminals.iter().try_for_each(check_terminal_view),
        ServerMsg::Overview(view) => check_overview(view),
        // Each field of these caps itself; no rule spans fields.
        ServerMsg::Raise { .. }
        | ServerMsg::Welcome { .. }
        | ServerMsg::Incompatible { .. }
        | ServerMsg::SelectedText { .. }
        | ServerMsg::ClosedSessions(_)
        | ServerMsg::ForegroundBusy { .. }
        | ServerMsg::Notice { .. }
        | ServerMsg::WindowClosed
        | ServerMsg::OpenWindow { .. }
        | ServerMsg::TabDropOffered { .. }
        | ServerMsg::Workspaces(_)
        | ServerMsg::RepoOffer { .. }
        | ServerMsg::Activity { .. }
        | ServerMsg::ActivityOutput { .. }
        | ServerMsg::ConsentRequest(_)
        | ServerMsg::TerminalNotification(_)
        | ServerMsg::OpenOverview { .. }
        | ServerMsg::OverviewRequest(_)
        | ServerMsg::Span { .. }
        | ServerMsg::SearchResult {
            outcome:
                SearchOutcome::Found(_)
                | SearchOutcome::NotFound
                | SearchOutcome::Gone
                | SearchOutcome::BadPattern(_),
            ..
        }
        | ServerMsg::NeedsYou { .. }
        | ServerMsg::WittyMode { .. }
        | ServerMsg::SearchMatches { .. }
        | ServerMsg::HandedOff
        | ServerMsg::Link { .. }
        | ServerMsg::Synced { .. }
        | ServerMsg::Upgrading
        | ServerMsg::Relaunch { .. }
        | ServerMsg::UpgradeAborted { .. }
        | ServerMsg::Exiting
        | ServerMsg::CloseAsks { .. }
        | ServerMsg::GitResult { .. }
        | ServerMsg::Placed { .. } => Ok(()),
    }
}
