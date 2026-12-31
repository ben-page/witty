//! What a row offers and what choosing it does, as data. The Quit and End
//! Everything list's text is its child `quit_all`.

use witty_config::WindowMode;
use witty_protocol::{
    AttachTo, AttentionView, ClientMsg, ContextView, OverviewView, OverviewWorkspace, SessionId,
    TabId, TerminalId, WorkspaceId, WorkspaceSummary, WorkspaceTarget,
};

use super::row_types::{Place, Row};
use crate::command::CloseQuestion;
use crate::status::clears_on_sight;
use crate::window_target::WindowTarget;

mod quit_all;

pub use quit_all::quit_all_text;

/// One thing a row can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowAction {
    /// Show the terminal.
    Open,
    /// Open the worktree in this workspace.
    OpenGit,
    /// Move the terminal alone into a new workspace with a window of its own.
    MoveToNewWindow,
    /// Move the terminal into this workspace.
    MoveToWorkspace(WorkspaceId),
    /// Move the terminal into a workspace of its own.
    MoveToNewWorkspace,
    /// Move the terminal into its repository's workspace.
    MoveToRepoWorkspace(TerminalId),
    /// Rename the terminal's tab.
    Rename,
    /// Clear Done, Failed or New output.
    MarkSeen,
    /// Never notify for the terminal.
    Mute,
    /// Notify for the terminal by the rules again.
    Unmute,
    /// Notify on every status change of the terminal.
    Watch,
    /// Stop notifying on every change.
    Unwatch,
    /// Close the terminal, after asking while a program is running in it.
    End,
    /// Show a detached workspace.
    OpenWorkspace,
    /// End the workspace and every terminal in it, after asking.
    EndWorkspace,
    /// Reopen a recently closed session.
    Restore,
}

/// What the overlay does for a chosen action, in order.
///
/// `AttachHere` is the window with no workspace taking one in place; the app
/// sends `SwitchWorkspace { to, launch: None }` for it (the server attaches
/// an `AttachTo::Overview` connection instead of swapping a window's workspace).
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// Send this message.
    Send(ClientMsg),
    /// Send `Reveal` for this terminal with a fresh desktop activation token
    /// (the app asks the platform for one; it may have none).
    RevealWithToken(TerminalId),
    /// Send `RaiseWorkspace` for this workspace, with a token as for
    /// `RevealWithToken`: its window comes to the front unchanged.
    RaiseWithToken(WorkspaceId),
    /// Attach this window, which has no workspace, to this one.
    AttachHere(AttachTo),
    /// Open a window for this target.
    Launch(WindowTarget),
    /// Close this terminal unless a program is running in it; then ask first.
    CloseTerminal {
        /// The terminal.
        term: TerminalId,
        /// The question.
        question: CloseQuestion,
    },
    /// Ask first; send `then` on confirmation.
    Confirm {
        /// The question.
        text: String,
        /// Sent when the user agrees.
        then: ClientMsg,
    },
    /// Ask for this tab's new name.
    RenameDialog(TabId),
    /// Ask whether to run this session's last command again.
    RerunDialog(SessionId),
    /// Close the Overview, keeping the window.
    CloseOverlay,
    /// Close this window (it has no workspace and the Overview was its only content).
    CloseWindow,
}

fn workspace(view: &OverviewView, id: WorkspaceId) -> Option<&OverviewWorkspace> {
    view.workspaces.iter().find(|w| w.id == id)
}

/// Whether workspace `wk`'s tabs hold more than one terminal, so one of them
/// can move out (the scratch terminal does not count).
fn shares_workspace(wk: &OverviewWorkspace) -> bool {
    wk.tabs.iter().map(|t| t.terminals.len()).sum::<usize>() > 1
}

/// The terminal has a repository and its workspace `ws` is not that
/// repository's workspace (`homes` is the window's workspace list).
fn in_other_repo_workspace(
    term: TerminalId,
    ws: WorkspaceId,
    view: &OverviewView,
    homes: &[WorkspaceSummary],
) -> bool {
    let Some(repo) = repo_of(view, term).map(|c| &c.repo) else {
        return false;
    };
    !homes
        .iter()
        .any(|h| h.id == ws && h.repo.as_ref() == Some(repo))
}

/// The git context of terminal `term`, if it has one.
pub(super) fn repo_of(view: &OverviewView, term: TerminalId) -> Option<&ContextView> {
    view.workspaces
        .iter()
        .flat_map(|w| {
            w.tabs
                .iter()
                .flat_map(|t| &t.terminals)
                .chain(&w.scratch_terminal)
        })
        .find(|t| t.view.id == term)
        .and_then(|t| t.view.context.as_ref())
}

/// The actions `row` offers, in menu order. Headers, groups and notices
/// offer none. A terminal that shares
/// its workspace may move: Move to New Window in every window mode (`mode`)
/// but single, and Move to New Workspace except in window mode, where a new
/// workspace opens a window anyway and the two would be the same.
#[must_use]
pub fn row_actions(
    row: &Row,
    view: &OverviewView,
    homes: &[WorkspaceSummary],
    mode: WindowMode,
) -> Vec<RowAction> {
    match row {
        Row::Terminal {
            ws,
            tab,
            status,
            attention,
            id,
            ..
        } => {
            let mut out = vec![RowAction::Open];
            if matches!(
                row,
                Row::Terminal {
                    here: true,
                    branch: Some(_),
                    ..
                }
            ) {
                out.push(RowAction::OpenGit);
            }
            let Some(wk) = workspace(view, *ws) else {
                return out;
            };
            if tab.is_some() {
                // The server leaves a workspace's only terminal where it is.
                if shares_workspace(wk) {
                    if crate::command::opens_windows(mode) {
                        out.push(RowAction::MoveToNewWindow);
                    }
                    out.extend(
                        view.workspaces
                            .iter()
                            .filter(|w| w.id != *ws)
                            .map(|w| RowAction::MoveToWorkspace(w.id)),
                    );
                    if mode != WindowMode::Window {
                        out.push(RowAction::MoveToNewWorkspace);
                    }
                    if in_other_repo_workspace(*id, *ws, view, homes) {
                        out.push(RowAction::MoveToRepoWorkspace(*id));
                    }
                }
                out.push(RowAction::Rename);
            }
            if clears_on_sight(*status) {
                out.push(RowAction::MarkSeen);
            }
            out.push(if *attention == AttentionView::Muted {
                RowAction::Unmute
            } else {
                RowAction::Mute
            });
            out.push(if *attention == AttentionView::Watched {
                RowAction::Unwatch
            } else {
                RowAction::Watch
            });
            if tab.is_some() {
                out.push(RowAction::End);
            }
            out
        }
        Row::Workspace {
            place: Place::Detached,
            ..
        } => vec![RowAction::OpenWorkspace, RowAction::EndWorkspace],
        Row::Workspace {
            place: Place::Window(_),
            here: false,
            ..
        } => vec![RowAction::Open, RowAction::EndWorkspace],
        Row::Workspace { .. } => vec![RowAction::EndWorkspace],
        Row::Closed { .. } => vec![RowAction::Restore],
        Row::Group { git: Some(_), .. } => vec![RowAction::OpenGit],
        Row::Group { .. }
        | Row::Notice { .. }
        | Row::StatusHeader { .. }
        | Row::QuietHeader { .. }
        | Row::ClosedHeader { .. } => Vec::new(),
    }
}

/// Hold the chosen names for a delayed reply, even if the row disappears.
fn end_terminal(row: &Row) -> Vec<Outcome> {
    let Row::Terminal {
        id,
        tab: Some(_),
        title,
        here,
        ws_name,
        ..
    } = row
    else {
        return Vec::new();
    };
    vec![Outcome::CloseTerminal {
        term: *id,
        question: CloseQuestion::Overview {
            title: title.clone(),
            other_workspace: (!here).then(|| ws_name.clone()),
        },
    }]
}

/// What choosing `action` on `row` does. `has_workspace` is false in a
/// window that shows only the Overview; `mode` is the window mode. An action
/// the row does not offer does nothing (empty).
#[must_use]
pub fn outcome(
    action: RowAction,
    row: &Row,
    view: &OverviewView,
    has_workspace: bool,
    mode: WindowMode,
) -> Vec<Outcome> {
    match (action, row) {
        (
            RowAction::OpenGit | RowAction::Open,
            Row::Group {
                git: Some((ws, id)),
                ..
            },
        )
        | (
            RowAction::OpenGit,
            Row::Terminal {
                ws, id, here: true, ..
            },
        ) if has_workspace => {
            vec![
                Outcome::Send(ClientMsg::OpenGit {
                    workspace: *ws,
                    target: witty_protocol::GitOpen::Terminal(*id),
                    another: false,
                }),
                Outcome::CloseOverlay,
            ]
        }
        (RowAction::Open, Row::Terminal { id, ws, here, .. }) => {
            reveal_terminal(*id, *ws, *here, view, has_workspace, mode)
        }
        (
            RowAction::Open | RowAction::OpenWorkspace,
            Row::Workspace {
                id, place, here, ..
            },
        ) => open_workspace(*id, *place, *here, has_workspace),
        (RowAction::EndWorkspace, Row::Workspace { id, .. }) => workspace(view, *id)
            .map(|w| Outcome::Confirm {
                text: crate::end_workspace::overview_question(w),
                then: ClientMsg::EndWorkspace { workspace: *id },
            })
            .into_iter()
            .collect(),
        // Alone in its workspace (or the scratch terminal) it has nowhere
        // to go: it opens, so Shift+Enter always does something.
        (RowAction::MoveToNewWindow, Row::Terminal { id, ws, tab, .. }) => {
            if tab.is_some() && workspace(view, *ws).is_some_and(shares_workspace) {
                vec![Outcome::Send(ClientMsg::MoveTerminalToNewWindow {
                    term: *id,
                })]
            } else {
                outcome(RowAction::Open, row, view, has_workspace, mode)
            }
        }
        // The server moves the terminal's tab with it when it is alone there.
        (RowAction::MoveToWorkspace(to), Row::Terminal { id, .. }) => {
            move_to(*id, WorkspaceTarget::Existing(to))
        }
        (RowAction::MoveToNewWorkspace, Row::Terminal { id, .. }) => {
            move_to(*id, WorkspaceTarget::New)
        }
        (RowAction::MoveToRepoWorkspace(_), Row::Terminal { id, .. }) => {
            move_to(*id, WorkspaceTarget::Repo)
        }
        (RowAction::Rename, Row::Terminal { tab: Some(tab), .. }) => {
            vec![Outcome::RenameDialog(*tab)]
        }
        (RowAction::MarkSeen, Row::Terminal { id, .. }) => {
            vec![Outcome::Send(ClientMsg::MarkSeen { term: *id })]
        }
        (RowAction::Mute, Row::Terminal { id, .. }) => attention(*id, AttentionView::Muted),
        (RowAction::Watch, Row::Terminal { id, .. }) => attention(*id, AttentionView::Watched),
        (RowAction::Unmute | RowAction::Unwatch, Row::Terminal { id, .. }) => {
            attention(*id, AttentionView::Normal)
        }
        (RowAction::End, _) => end_terminal(row),
        (
            RowAction::Restore | RowAction::Open,
            Row::Closed {
                session,
                has_command,
                ..
            },
        ) => {
            // The server reopens into this window's workspace, or into a new
            // detached one attached in place when the window has none.
            if *has_command {
                vec![Outcome::RerunDialog(*session)]
            } else {
                vec![Outcome::Send(ClientMsg::ReopenClosed {
                    session: *session,
                    rerun: false,
                    launch: None,
                })]
            }
        }
        _ => Vec::new(),
    }
}

/// What Open does for terminal `id`, in the list or not: `None` where `view`
/// does not have it. `mine` is this window's workspace.
pub(super) fn open_terminal(
    id: TerminalId,
    mine: Option<WorkspaceId>,
    view: &OverviewView,
    mode: WindowMode,
) -> Option<Vec<Outcome>> {
    let ws = view.workspaces.iter().find(|w| {
        let tabs = w.tabs.iter().flat_map(|t| &t.terminals);
        tabs.chain(&w.scratch_terminal).any(|t| t.view.id == id)
    })?;
    let here = mine == Some(ws.id);
    let outcomes = reveal_terminal(id, ws.id, here, view, mine.is_some(), mode);
    Some(outcomes)
}

fn reveal_terminal(
    id: TerminalId,
    ws: WorkspaceId,
    here: bool,
    view: &OverviewView,
    has_workspace: bool,
    mode: WindowMode,
) -> Vec<Outcome> {
    let reveal = ClientMsg::Reveal {
        term: id,
        activation_token: None,
    };
    if here {
        return vec![Outcome::Send(reveal), Outcome::CloseOverlay];
    }
    match workspace(view, ws).map(|w| w.window.is_some()) {
        Some(true) if has_workspace => vec![Outcome::RevealWithToken(id)],
        Some(true) => vec![Outcome::RevealWithToken(id), Outcome::CloseWindow],
        // The server opens a window for it in window mode, and
        // shows it here in a window that switches.
        Some(false) if has_workspace && mode.switches() => {
            vec![Outcome::Send(reveal), Outcome::CloseOverlay]
        }
        Some(false) if has_workspace => vec![Outcome::Send(reveal)],
        Some(false) => vec![
            Outcome::AttachHere(AttachTo::Workspace(ws)),
            Outcome::Send(reveal),
            Outcome::CloseOverlay,
        ],
        None => Vec::new(),
    }
}

/// Opening a workspace row: raise its window as it is (no terminal is
/// revealed, so its tab and focused pane stay), or show it (detached) here
/// or in a new window.
fn open_workspace(id: WorkspaceId, place: Place, here: bool, has_workspace: bool) -> Vec<Outcome> {
    match place {
        Place::Window(_) if here => vec![Outcome::CloseOverlay],
        Place::Window(_) if has_workspace => vec![Outcome::RaiseWithToken(id)],
        Place::Window(_) => vec![Outcome::RaiseWithToken(id), Outcome::CloseWindow],
        Place::Detached if has_workspace => vec![Outcome::Launch(WindowTarget::Workspace(id))],
        Place::Detached => vec![
            Outcome::AttachHere(AttachTo::Workspace(id)),
            Outcome::CloseOverlay,
        ],
    }
}

fn move_to(term: TerminalId, to: WorkspaceTarget) -> Vec<Outcome> {
    vec![Outcome::Send(ClientMsg::MoveTerminalToWorkspace {
        term,
        to,
    })]
}

fn attention(term: TerminalId, attention: AttentionView) -> Vec<Outcome> {
    vec![Outcome::Send(ClientMsg::SetAttention { term, attention })]
}
