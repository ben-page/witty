//! What Reopen does with a recently closed session, as a pure model: ask
//! first when the session has a last command (the Reopen dialog, its text
//! built here), else send the reopen at once; the message for the dialog's
//! choice; the notice for a profile that no longer exists.

use witty_protocol::{ClientMsg, LaunchSpec, SessionId, SessionView};

use crate::menus::session_label;
use crate::paste_check::visible_controls;

/// What Reopen does with a recently closed session.
#[derive(Debug, PartialEq)]
pub(crate) enum Reopen {
    /// The session has a last command: ask whether to run it again.
    Ask {
        /// The command, as the server reported it.
        command: String,
        /// The session's profile resolved, for starting it again.
        launch: Option<LaunchSpec>,
        /// The profile that no longer exists, if so: the notice waits until
        /// the reopen is sent.
        missing: Option<String>,
    },
    /// Reopen at once with this message.
    Send {
        /// The reopen message.
        msg: ClientMsg,
        /// The profile that no longer exists, if so.
        missing: Option<String>,
    },
}

/// The notice for a reopen whose profile `name` no longer exists.
pub(crate) fn missing_profile_notice(name: &str) -> String {
    format!("Profile \"{name}\" no longer exists; reopened a shell instead.")
}

/// What reopening `s` does with its resolved profile `launch`: ask first
/// when it has a last command, else reopen it without running anything.
pub(crate) fn reopen_request(
    s: &SessionView,
    launch: Option<LaunchSpec>,
    missing: Option<String>,
) -> Reopen {
    match s.last_command.as_deref() {
        Some(command) if !command.is_empty() => Reopen::Ask {
            command: command.to_owned(),
            launch,
            missing,
        },
        _ => Reopen::Send {
            msg: rerun_choice(s.id, false, launch),
            missing,
        },
    }
}

/// The message for the re-run dialog's choice: "Reopen and Run" (`run`) or
/// "Just Reopen", starting `launch` (the session's profile) when given.
pub(crate) fn rerun_choice(session: SessionId, run: bool, launch: Option<LaunchSpec>) -> ClientMsg {
    ClientMsg::ReopenClosed {
        session,
        rerun: run,
        launch,
    }
}

/// What the Reopen dialog shows and answers with, for one session.
#[derive(Debug, PartialEq)]
pub(crate) struct ReopenQuestion {
    /// The session to reopen.
    pub(crate) session: SessionId,
    /// The command as shown: in full, control characters made visible.
    pub(crate) command: String,
    /// The question, naming the session.
    pub(crate) label: String,
    /// The session's profile resolved, for starting it again.
    pub(crate) launch: Option<LaunchSpec>,
    /// A profile that no longer exists: its notice shows on reopening.
    pub(crate) missing: Option<String>,
}

/// The Reopen dialog's question for `s`, showing `command` in full: never
/// cut, with control characters other than newline and tab in caret notation
/// (ESC as `^[`, CR as `^M`), so nothing in it hides what follows.
pub(crate) fn rerun_dialog(
    s: &SessionView,
    command: &str,
    launch: Option<LaunchSpec>,
    missing: Option<String>,
    home: Option<&str>,
) -> ReopenQuestion {
    ReopenQuestion {
        launch,
        missing,
        session: s.id,
        command: visible_controls(command),
        label: format!("Reopen “{}”? Its last command was:", session_label(s, home)),
    }
}
