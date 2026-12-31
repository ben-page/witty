//! Validation of client messages: the rules a capped type does not carry. Each text and list field caps itself (the
//! capped types refuse an over-cap value while it decodes, and the reader reports it apart from a malformed frame),
//! so what is left here is numbers, dimensions, and content rules: no NUL in what becomes a program's argument,
//! variable, path, profile or agent id; an environment key that is not empty and holds no `=`; a session variable that
//! is not empty.

use super::limits::{CapError, MAX_ARG, check_dim};
use crate::{ClientEnv, ClientMsg, KeyCode, KeyEvent, KeyName, LaunchCwd, LaunchSpec};

/// Function keys the engine names, `F1` to `F35`.
const FUNCTION_KEYS: std::ops::RangeInclusive<u8> = 1..=35;

fn check_key(event: &KeyEvent) -> Result<(), CapError> {
    match event.key {
        KeyCode::Named(KeyName::F(n)) if !FUNCTION_KEYS.contains(&n) => Err(CapError::BadNumber {
            field: "function key",
        }),
        // Only a function key carries a number to check.
        KeyCode::Char(_) | KeyCode::Named(_) => Ok(()),
    }
}

/// A launch string free of NUL, which no OS accepts in an argument, variable or path.
fn check_launch_str(field: &'static str, s: &str) -> Result<(), CapError> {
    if s.contains('\0') {
        return Err(CapError::BadText { field });
    }
    Ok(())
}

/// Why a [`ClientEnv`] value is refused: `None` when it is acceptable. The one rule, for [`check_client_env`] and
/// [`valid_client_env_value`]; on the wire the value's cap is its type's.
fn client_env_fault(field: &'static str, value: &str) -> Option<CapError> {
    if value.len() > MAX_ARG {
        Some(CapError::TooLarge {
            field,
            limit: MAX_ARG,
            actual: value.len(),
        })
    } else if value.is_empty() || value.contains('\0') {
        Some(CapError::BadText { field })
    } else {
        None
    }
}

/// Whether `value` is acceptable as a session variable in [`ClientEnv`]: non-empty, at most [`MAX_ARG`] bytes and
/// free of NUL (a NUL would make the helper's spawn fail). Clients use it too before sending one.
#[must_use]
pub fn valid_client_env_value(value: &str) -> bool {
    client_env_fault("", value).is_none()
}

/// The launching client's session variables: each present value passes [`valid_client_env_value`].
fn check_client_env(env: &ClientEnv) -> Result<(), CapError> {
    for (field, value) in [
        ("display", &env.display),
        ("wayland_display", &env.wayland_display),
        ("ssh_auth_sock", &env.ssh_auth_sock),
        ("session_bus", &env.session_bus),
    ] {
        if let Some(fault) = value.as_deref().and_then(|v| client_env_fault(field, v)) {
            return Err(fault);
        }
    }
    Ok(())
}

/// The shared checks for `Launch.spec` and `Attach.launch`.
fn check_launch_spec(spec: &LaunchSpec) -> Result<(), CapError> {
    check_launch_str("profile", &spec.profile)?;
    for arg in &spec.command {
        check_launch_str("command arg", arg)?;
    }
    if let LaunchCwd::Path(path) = &spec.cwd {
        check_launch_str("cwd path", path)?;
    }
    for (key, value) in &spec.env {
        check_launch_str("env key", key)?;
        if key.is_empty() || key.contains('=') {
            return Err(CapError::BadText { field: "env key" });
        }
        check_launch_str("env value", value)?;
    }
    if let Some(agent) = &spec.agent {
        check_launch_str("agent", agent)?;
    }
    Ok(())
}

pub(super) fn check_git_folder(path: &str) -> Result<(), CapError> {
    if witty_core::git::valid_folder(path) {
        Ok(())
    } else {
        Err(CapError::BadText {
            field: "Git folder",
        })
    }
}

fn check_git_target(target: &crate::GitOpen) -> Result<(), CapError> {
    use crate::GitOpen;
    match target {
        GitOpen::Folder(path) | GitOpen::BrowserFolder(path) | GitOpen::Worktree { path, .. } => {
            check_git_folder(path)
        }
        GitOpen::Terminal(_) | GitOpen::Browser(_) | GitOpen::Picker => Ok(()),
    }
}

fn check_git_query(query: &crate::GitQuery) -> Result<(), CapError> {
    use crate::GitQuery;
    match query {
        GitQuery::Approve(path) => check_git_folder(path),
        GitQuery::File { .. }
        | GitQuery::Commit(_)
        | GitQuery::Reference(_)
        | GitQuery::Working { .. }
        | GitQuery::CheckWalk
        | GitQuery::Editor(_)
        | GitQuery::History(_)
        | GitQuery::Explore(_)
        | GitQuery::Compare(_)
        | GitQuery::Recall
        | GitQuery::Forget
        | GitQuery::Refresh => Ok(()),
    }
}

fn check_git_name(name: &str) -> Result<(), CapError> {
    if witty_core::git::manage::valid_name(name) {
        Ok(())
    } else {
        Err(CapError::BadText { field: "Git name" })
    }
}

fn check_remote(request: &crate::write::remote::Request) -> Result<(), CapError> {
    use crate::write::remote::{Mode, Request};
    let url = |value: &str| {
        if witty_core::git::remote::valid_url(value) {
            Ok(())
        } else {
            Err(CapError::BadText { field: "Git URL" })
        }
    };
    match request {
        Request::New {
            path,
            source,
            branch,
        } => {
            check_git_folder(path)?;
            if !branch.is_empty() {
                check_git_name(branch)?;
            }
            source.as_deref().map_or(Ok(()), url)
        }
        Request::Preferences(p) => {
            if p.valid() {
                Ok(())
            } else {
                Err(CapError::BadNumber {
                    field: "Git fetch interval",
                })
            }
        }
        Request::Inspect => Ok(()),
        Request::Add { name, url: value } | Request::Edit { name, url: value } => {
            check_git_name(name)?;
            url(value)
        }
        Request::Fetch { name, .. } | Request::Remove { name } => check_git_name(name),
        Request::Pull { name, branch, .. } => {
            check_git_name(name)?;
            check_git_name(branch)
        }
        Request::Push {
            name,
            source,
            destination,
            mode,
            ..
        } => {
            check_git_name(name)?;
            if *mode != Mode::Delete || !source.is_empty() {
                check_git_name(source)?;
            }
            check_git_name(destination)
        }
    }
}

fn check_git_prepare(request: &crate::write::Request) -> Result<(), CapError> {
    use crate::write::{
        Request,
        manage::{Request as Manage, Tree},
    };
    match request {
        Request::Rewrite(r) => r.valid().then_some(()).ok_or(CapError::BadText {
            field: "Git rewrite request",
        }),
        Request::Recovery(r) => r.valid().then_some(()).ok_or(CapError::BadText {
            field: "Git recovery request",
        }),
        Request::Extensions(r) => r.valid().then_some(()).ok_or(CapError::BadText {
            field: "Git extensions request",
        }),
        Request::Local(r) => r.valid().then_some(()).ok_or(CapError::BadText {
            field: "Git local request",
        }),
        Request::Remote(remote) => check_remote(remote),
        Request::Manage(action) => {
            if let Manage::Add { path, .. }
            | Manage::Tree {
                action: Tree::Move(path),
                ..
            } = action.as_ref()
            {
                check_git_folder(path)?;
            }
            Ok(())
        }
        // Selections and drafts are bound to their published data by the server.
        Request::Stage(_) | Request::Integration(_) => Ok(()),
    }
}

fn check_git_action(command: &crate::write::Command) -> Result<(), CapError> {
    use crate::write::Command;
    match command {
        Command::Prepare(request) => check_git_prepare(request),
        Command::Cancel(0) | Command::Confirm(0) | Command::Reply { operation: 0, .. } => {
            Err(CapError::BadNumber {
                field: "Git operation",
            })
        }
        Command::Reply { challenge: 0, .. } => Err(CapError::BadNumber {
            field: "Git challenge",
        }),
        Command::Reply {
            answer: Some(text), ..
        } if text.is_empty() || text.contains(['\0', '\r', '\n']) => {
            Err(CapError::BadText { field: "Git reply" })
        }
        Command::Reply { .. } | Command::Cancel(_) | Command::Confirm(_) | Command::Recover => {
            Ok(())
        }
    }
}

fn check_hosting_account(account: &crate::hosting::AccountIdView) -> Result<(), CapError> {
    if account.host.is_empty()
        || account.host.chars().any(char::is_control)
        || account.login.is_empty()
        || account.login.chars().any(char::is_control)
    {
        return Err(CapError::BadText {
            field: "hosting account",
        });
    }
    Ok(())
}

fn check_hosting_page(page: u32, per_page: u8) -> Result<(), CapError> {
    if page == 0 || per_page == 0 || per_page > witty_core::hosting::MAX_PAGE_SIZE {
        return Err(CapError::BadNumber {
            field: "hosting page",
        });
    }
    Ok(())
}

#[allow(clippy::too_many_lines)] // Exhaustively validates every HostingQuery variant.
fn check_hosting_query(query: &crate::hosting::HostingQuery) -> Result<(), CapError> {
    use crate::hosting::HostingQuery as Q;
    match query {
        Q::ConfirmDeleteRepo { token: 0, .. } | Q::CancelDeleteRepo { token: 0 } => {
            Err(CapError::BadNumber {
                field: "hosting delete token",
            })
        }
        Q::Discover | Q::ConfirmDeleteRepo { .. } | Q::CancelDeleteRepo { .. } => Ok(()),
        Q::SelectAccount { account, .. } | Q::PrepareDeleteRepo { account, .. } => {
            check_hosting_account(account)
        }
        Q::ListRepos {
            account,
            page,
            per_page,
            ..
        }
        | Q::ListNotifications {
            account,
            page,
            per_page,
            ..
        } => {
            check_hosting_account(account)?;
            check_hosting_page(*page, *per_page)
        }
        Q::CreateRepo { account, name, .. } => {
            check_hosting_account(account)?;
            if name.trim().is_empty() || name.chars().any(char::is_control) {
                return Err(CapError::BadText {
                    field: "hosting repo name",
                });
            }
            Ok(())
        }
        Q::ListIssues {
            account,
            remote_name,
            page,
            per_page,
            ..
        }
        | Q::ListPullRequests {
            account,
            remote_name,
            page,
            per_page,
            ..
        } => {
            check_hosting_account(account)?;
            if remote_name.is_empty() {
                return Err(CapError::BadText {
                    field: "hosting remote",
                });
            }
            check_hosting_page(*page, *per_page)
        }
        Q::CreateIssue {
            account,
            remote_name,
            title,
            ..
        } => {
            check_hosting_account(account)?;
            if remote_name.is_empty() || title.trim().is_empty() {
                return Err(CapError::BadText {
                    field: "hosting issue",
                });
            }
            Ok(())
        }
        Q::CreatePullRequest {
            account,
            remote_name,
            title,
            head_branch,
            base_branch,
            ..
        } => {
            check_hosting_account(account)?;
            if remote_name.is_empty()
                || title.trim().is_empty()
                || head_branch.trim().is_empty()
                || base_branch.trim().is_empty()
            {
                return Err(CapError::BadText {
                    field: "hosting pull request",
                });
            }
            Ok(())
        }
        Q::CheckoutPullRequest {
            remote_name,
            number,
            branch,
            worktree_path,
        } => check_pr_checkout(remote_name, *number, branch, worktree_path.as_ref()),
        Q::MarkNotificationRead { account, thread_id } => {
            check_hosting_account(account)?;
            if thread_id.is_empty() || thread_id.chars().any(char::is_control) {
                return Err(CapError::BadText {
                    field: "notification thread id",
                });
            }
            Ok(())
        }
    }
}

fn check_pr_checkout(
    remote_name: &crate::WireName,
    number: u64,
    branch: &crate::WireName,
    worktree_path: Option<&crate::WirePath>,
) -> Result<(), CapError> {
    if number == 0 {
        return Err(CapError::BadNumber {
            field: "pull request number",
        });
    }
    if remote_name.is_empty() || branch.trim().is_empty() {
        return Err(CapError::BadText {
            field: "pull request checkout",
        });
    }
    if let Some(path) = worktree_path
        && !witty_core::git::valid_folder(path.as_str())
    {
        return Err(CapError::BadText {
            field: "worktree destination",
        });
    }
    Ok(())
}

/// Checks the rules a client message's types do not carry: numbers, dimensions, and the content rules in this
/// module's doc.
///
/// # Errors
/// Returns the first [`CapError`] found.
#[allow(clippy::too_many_lines)] // Exhaustively lists the protocol variants and their cap checks.
pub fn validate_client_msg(msg: &ClientMsg) -> Result<(), CapError> {
    match msg {
        ClientMsg::OpenGit { target, .. } => check_git_target(target),
        ClientMsg::GitRead { query, .. } => check_git_query(query),
        ClientMsg::GitAction { command, .. } => check_git_action(command),
        ClientMsg::Hosting { query, .. } => check_hosting_query(query),
        ClientMsg::Pace { refresh_hz } => {
            if refresh_hz.is_finite() && *refresh_hz > 0.0 {
                Ok(())
            } else {
                Err(CapError::BadNumber {
                    field: "refresh_hz",
                })
            }
        }
        ClientMsg::FrameDone { draw_ms, .. } => {
            if draw_ms.is_finite() {
                Ok(())
            } else {
                Err(CapError::BadNumber { field: "draw_ms" })
            }
        }
        ClientMsg::Key { event, .. } => check_key(event),
        ClientMsg::OpenLayout { nodes, .. } => {
            if !witty_core::valid_template_shape(nodes.iter().map(|node| match node {
                crate::LayoutLaunch::Pane { .. } => None,
                crate::LayoutLaunch::Split { ratio, .. } => Some(*ratio),
            })) {
                return Err(CapError::BadNumber {
                    field: "layout shape",
                });
            }
            for node in nodes {
                if let crate::LayoutLaunch::Pane { spec, .. } = node {
                    check_launch_spec(spec)?;
                    match &spec.cwd {
                        LaunchCwd::Default => {}
                        LaunchCwd::Path(path)
                            if std::path::Path::new(path.as_str()).is_absolute() => {}
                        LaunchCwd::Path(_) | LaunchCwd::FromTerminal(_) => {
                            return Err(CapError::BadText {
                                field: "layout folder",
                            });
                        }
                    }
                }
            }
            Ok(())
        }
        ClientMsg::Broadcast { input, .. } => match input {
            crate::BroadcastInput::Key(event) => check_key(event),
            crate::BroadcastInput::Text(_)
            | crate::BroadcastInput::Paste(_)
            | crate::BroadcastInput::PasteRaw(_) => Ok(()),
        },
        ClientMsg::Resize {
            cols,
            rows,
            cell_px,
            ..
        } => {
            check_dim("cols", *cols)?;
            check_dim("rows", *rows)?;
            if matches!(cell_px, Some((0, _) | (_, 0))) {
                return Err(CapError::BadNumber { field: "cell_px" });
            }
            Ok(())
        }
        ClientMsg::SetRatio { ratio, .. } => {
            if ratio.is_finite() {
                Ok(())
            } else {
                Err(CapError::BadNumber { field: "ratio" })
            }
        }
        // The attach target holds ids, a name and a token, whose rules are their types'.
        ClientMsg::Attach { launch, env, .. } => {
            check_client_env(env)?;
            launch.as_ref().map_or(Ok(()), check_launch_spec)
        }
        ClientMsg::Launch { spec, .. }
        | ClientMsg::CreateWorkspaceIn {
            launch: Some(spec), ..
        }
        | ClientMsg::SwitchWorkspace {
            launch: Some(spec), ..
        }
        | ClientMsg::ReopenClosed {
            launch: Some(spec), ..
        } => check_launch_spec(spec),
        ClientMsg::Consent { adapter, .. } | ClientMsg::SetAgentMessages { adapter, .. } => {
            check_launch_str("adapter", adapter)
        }
        // Each text and list field caps itself, and no number or content rule applies: ids, positions, flags,
        // enums, and capped values only.
        ClientMsg::Hello { .. }
        | ClientMsg::Paste { .. }
        | ClientMsg::PasteRaw { .. }
        | ClientMsg::DropPaths { .. }
        | ClientMsg::Text { .. }
        | ClientMsg::Span { .. }
        | ClientMsg::Search { .. }
        | ClientMsg::SearchVisible { .. }
        | ClientMsg::RenameTab { .. }
        | ClientMsg::RenameWorkspace { .. }
        | ClientMsg::Reveal { .. }
        | ClientMsg::RaiseWorkspace { .. }
        | ClientMsg::ShowOverview { .. }
        | ClientMsg::DesktopServices { .. }
        | ClientMsg::Scroll { .. }
        | ClientMsg::ScrollToBottom { .. }
        | ClientMsg::Mouse { .. }
        | ClientMsg::NewTab { .. }
        | ClientMsg::Split { .. }
        | ClientMsg::CloseTerminal { .. }
        | ClientMsg::CloseTab { .. }
        | ClientMsg::Focus { .. }
        | ClientMsg::SelectTab { .. }
        | ClientMsg::GitPage { .. }
        | ClientMsg::MoveTab { .. }
        | ClientMsg::ReopenClosed { launch: None, .. }
        | ClientMsg::QuitAll
        | ClientMsg::Detach
        | ClientMsg::MoveTabToNewWindow { .. }
        | ClientMsg::DropTabOutside { .. }
        | ClientMsg::ClaimDroppedTab { .. }
        | ClientMsg::ToggleScratch
        | ClientMsg::PromoteScratch
        | ClientMsg::SetPrefs(_)
        | ClientMsg::DesktopTheme { .. }
        | ClientMsg::ClipboardAnswer { .. }
        | ClientMsg::RescanInstalled
        | ClientMsg::SetWittyMode { .. }
        | ClientMsg::CreateWorkspaceIn { launch: None, .. }
        | ClientMsg::MoveWorkspace { .. }
        | ClientMsg::SwitchWorkspace { launch: None, .. }
        | ClientMsg::MoveTabToWorkspace { .. }
        | ClientMsg::MoveTerminalToWorkspace { .. }
        | ClientMsg::MarkSeen { .. }
        | ClientMsg::ActivityOutput { .. }
        | ClientMsg::SubscribeOverview { .. }
        | ClientMsg::Preview { .. }
        | ClientMsg::SetAttention { .. }
        | ClientMsg::WindowFocused { .. }
        | ClientMsg::FocusReport { .. }
        | ClientMsg::SelectRange { .. }
        | ClientMsg::ScrollTo { .. }
        | ClientMsg::ScrollToOffset { .. }
        | ClientMsg::ScrollToTop { .. }
        | ClientMsg::MarkAllSeen
        | ClientMsg::Sync { .. }
        | ClientMsg::ArrangePane { .. }
        | ClientMsg::SwapPanes { .. }
        | ClientMsg::PromotePane { .. }
        | ClientMsg::EndWorkspace { .. }
        | ClientMsg::AnswerHeld { .. }
        | ClientMsg::MoveTerminalToNewWindow { .. }
        | ClientMsg::QuickSelect { .. }
        | ClientMsg::LinkAt { .. }
        | ClientMsg::SubscribeMessages { .. }
        | ClientMsg::SetPairStopped { .. }
        | ClientMsg::DiscardMessage { .. }
        | ClientMsg::SetTerminalMessages { .. }
        | ClientMsg::CloseUnlessRunning(_) => Ok(()),
    }
}
