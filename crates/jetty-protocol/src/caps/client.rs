//! Validation of client messages.

use super::limits::{
    CapError, MAX_AGENT_ID, MAX_ARG, MAX_ARGS, MAX_DESKTOP_HINT, MAX_ENV, MAX_INPUT, MAX_KEY_TEXT,
    MAX_PASTE, MAX_SEARCH_PATTERN, MAX_TITLE, MAX_WORD_CHARS, check_dim, check_len, check_name,
    check_token,
};
use crate::{AttachTo, ClientEnv, ClientMsg, KeyCode, KeyEvent, KeyName, LaunchCwd, LaunchSpec};

/// Function keys the engine names, `F1` to `F35`.
const FUNCTION_KEYS: std::ops::RangeInclusive<u8> = 1..=35;
/// Longest `client_version` string, in bytes.
const MAX_VERSION: usize = 64;

fn check_key(event: &KeyEvent) -> Result<(), CapError> {
    check_len("key text", event.text.len(), MAX_KEY_TEXT)?;
    match event.key {
        KeyCode::Named(KeyName::F(n)) if !FUNCTION_KEYS.contains(&n) => Err(CapError::BadNumber {
            field: "function key",
        }),
        // Only a function key carries a number to check.
        KeyCode::Char(_) | KeyCode::Named(_) => Ok(()),
    }
}

/// A launch string: within `limit` bytes and free of NUL, which no OS accepts
/// in an argument, variable or path.
fn check_launch_str(field: &'static str, s: &str, limit: usize) -> Result<(), CapError> {
    check_len(field, s.len(), limit)?;
    if s.contains('\0') {
        return Err(CapError::BadText { field });
    }
    Ok(())
}

/// Why a [`ClientEnv`] value is refused: `None` when it is acceptable. The one rule, for [`check_client_env`] and
/// [`valid_client_env_value`].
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

/// Where an attach or a switch goes: a new workspace's name is a workspace
/// name, a handoff's token a valid token.
fn check_attach_to(to: &AttachTo) -> Result<(), CapError> {
    match to {
        AttachTo::NewWorkspace {
            name: Some(name), ..
        } => check_name("workspace name", name),
        AttachTo::Handoff {
            activation_token, ..
        } => check_token(activation_token.as_ref()),
        AttachTo::Default
        | AttachTo::Workspace(_)
        | AttachTo::NewWorkspace { name: None, .. }
        | AttachTo::Overview
        | AttachTo::Tray => Ok(()),
    }
}

/// The shared checks for `Launch.spec` and `Attach.launch`.
fn check_launch_spec(spec: &LaunchSpec) -> Result<(), CapError> {
    check_len("profile", spec.profile.chars().count(), MAX_TITLE)?;
    if spec.profile.contains('\0') {
        return Err(CapError::BadText { field: "profile" });
    }
    check_len("command args", spec.command.len(), MAX_ARGS)?;
    for arg in &spec.command {
        check_launch_str("command arg", arg, MAX_ARG)?;
    }
    if let LaunchCwd::Path(path) = &spec.cwd {
        check_launch_str("cwd path", path, MAX_ARG)?;
    }
    check_len("env pairs", spec.env.len(), MAX_ENV)?;
    for (key, value) in &spec.env {
        check_launch_str("env key", key, MAX_ARG)?;
        if key.is_empty() || key.contains('=') {
            return Err(CapError::BadText { field: "env key" });
        }
        check_launch_str("env value", value, MAX_ARG)?;
    }
    if let Some(agent) = &spec.agent {
        check_launch_str("agent", agent, MAX_AGENT_ID)?;
    }
    Ok(())
}

/// Checks every peer-supplied size in `msg` against the caps.
///
/// # Errors
/// Returns the first [`CapError`] found.
#[allow(clippy::too_many_lines)] // one arm per variant: the match names every message
pub fn validate_client_msg(msg: &ClientMsg) -> Result<(), CapError> {
    match msg {
        ClientMsg::Hello { client_version, .. } => {
            check_len("client_version", client_version.len(), MAX_VERSION)
        }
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
        ClientMsg::Input { bytes, .. } => check_len("input", bytes.len(), MAX_INPUT),
        ClientMsg::Paste { text, .. } => check_len("paste", text.len(), MAX_PASTE),
        ClientMsg::Key { event, .. } => check_key(event),
        ClientMsg::Text { text, .. } => check_len("text", text.len(), MAX_INPUT),
        ClientMsg::Span { word_chars, .. } => {
            check_len("word chars", word_chars.len(), MAX_WORD_CHARS)
        }
        ClientMsg::Search { query, .. } | ClientMsg::SearchVisible { query, .. } => {
            check_len("search pattern", query.pattern.len(), MAX_SEARCH_PATTERN)
        }
        ClientMsg::Resize { cols, rows, .. } => {
            check_dim("cols", *cols)?;
            check_dim("rows", *rows)
        }
        ClientMsg::RenameTab {
            title: Some(title), ..
        } => check_len("title", title.chars().count(), MAX_TITLE),
        ClientMsg::SetRatio { ratio, .. } => {
            if ratio.is_finite() {
                Ok(())
            } else {
                Err(CapError::BadNumber { field: "ratio" })
            }
        }
        ClientMsg::Attach { to, launch, env } => {
            check_client_env(env)?;
            if let Some(spec) = launch {
                check_launch_spec(spec)?;
            }
            check_attach_to(to)
        }
        ClientMsg::SwitchWorkspace { to, launch } => {
            if let Some(spec) = launch {
                check_launch_spec(spec)?;
            }
            check_attach_to(to)
        }
        ClientMsg::Launch { spec, .. }
        | ClientMsg::ReopenClosed {
            launch: Some(spec), ..
        } => check_launch_spec(spec),
        ClientMsg::RenameWorkspace { name, .. } => check_name("workspace name", name),
        ClientMsg::Reveal {
            activation_token, ..
        }
        | ClientMsg::RaiseWorkspace {
            activation_token, ..
        }
        | ClientMsg::ShowOverview {
            activation_token, ..
        } => check_token(activation_token.as_ref()),
        ClientMsg::DesktopServices {
            hint: Some(hint), ..
        } => check_len("desktop hint", hint.len(), MAX_DESKTOP_HINT),
        ClientMsg::Consent { adapter, .. } => check_launch_str("adapter", adapter, MAX_AGENT_ID),
        // Nothing peer-sized to check: ids, positions, flags and enums only.
        ClientMsg::Scroll { .. }
        | ClientMsg::ScrollToBottom { .. }
        | ClientMsg::Mouse { .. }
        | ClientMsg::SelectText { .. }
        | ClientMsg::NewTab { .. }
        | ClientMsg::Split { .. }
        | ClientMsg::CloseTerminal { .. }
        | ClientMsg::CloseTab { .. }
        | ClientMsg::Focus { .. }
        | ClientMsg::SelectTab { .. }
        | ClientMsg::MoveTab { .. }
        | ClientMsg::RenameTab { title: None, .. }
        | ClientMsg::ReopenClosed { launch: None, .. }
        | ClientMsg::QuitAll
        | ClientMsg::Detach
        | ClientMsg::MoveTabToNewWindow { .. }
        | ClientMsg::DropTabOutside { .. }
        | ClientMsg::ClaimDroppedTab { .. }
        | ClientMsg::ToggleScratch
        | ClientMsg::PromoteScratch
        | ClientMsg::SelectTextAbs { .. }
        | ClientMsg::SetPrefs(_)
        | ClientMsg::MoveTabToWorkspace { .. }
        | ClientMsg::MoveTerminalToWorkspace { .. }
        | ClientMsg::MarkSeen { .. }
        | ClientMsg::ActivityOutput { .. }
        | ClientMsg::SubscribeOverview { .. }
        | ClientMsg::Preview { .. }
        | ClientMsg::SetAttention { .. }
        | ClientMsg::WindowFocused { .. }
        | ClientMsg::DesktopServices { hint: None, .. }
        | ClientMsg::FocusReport { .. }
        | ClientMsg::SelectRange { .. }
        | ClientMsg::ScrollTo { .. }
        | ClientMsg::ScrollToOffset { .. }
        | ClientMsg::MarkAllSeen
        | ClientMsg::PromotePane { .. }
        | ClientMsg::EndWorkspace { .. }
        | ClientMsg::ReleasePreviewSize { .. }
        | ClientMsg::AnswerHeld { .. }
        | ClientMsg::MoveTerminalToNewWindow { .. }
        | ClientMsg::LinkAt { .. } => Ok(()),
    }
}
