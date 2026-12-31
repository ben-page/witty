//! The modal dialogs' type: [`Dialog`] and what [`Confirmed`] does, where a paste came from ([`PasteFrom`]), and the
//! confirmation Quit and End Everything always shows. Plain data: `dialogs` shows the open one and carries out its
//! choice.

use witty_protocol::{
    ClientMsg, CloseTarget, LaunchSpec, MAX_PASTE, SessionId, TabId, TerminalId, WireText,
    WorkspaceId,
};

use super::consent::ConsentDialog;
use super::settings_dialog;
use crate::palette::Palette;
use crate::paste_check::{PasteKind, PasteReason};

/// What a confirmation dialog does when the user confirms.
pub(super) enum Confirmed {
    /// Send these messages.
    Send(Vec<ClientMsg>),
    /// Check for running programs after the local Git warning.
    CheckClose(CloseTarget, crate::command::CloseQuestion),
    /// Detach from the live server and close.
    CloseWindow,
    /// Close a window the server never attached.
    DismissWindow,
    /// Retry connecting from the banner.
    Reconnect,
    /// Quit and End Everything.
    QuitAll,
    /// Stop the older server and start this version's.
    RestartServer,
    /// Hand the older server's terminals to this version's (ADR-0037).
    Upgrade,
}

/// A modal dialog.
pub(super) enum Dialog {
    /// Approval requested by the focused terminal for one OSC 52 write.
    Clipboard(super::clipboard_request::Question),
    /// Asks before doing something that ends programs.
    Confirm {
        /// The question.
        text: String,
        /// The confirming button's label.
        ok: &'static str,
        /// Done if the user confirms.
        then: Confirmed,
    },
    /// Renames a tab.
    Rename {
        /// The tab.
        tab: TabId,
        /// The text being edited.
        text: String,
    },
    /// Choose a tab member for stacking or direct focus.
    Stack(TabId, TerminalId),
    /// Saving or opening a reusable workspace layout.
    Layout(Box<super::layouts::Picker>),
    /// The current tab's reviewed recipients.
    Broadcast(super::broadcast::Review),
    /// The command palette.
    Palette(Palette),
    /// The keyboard shortcuts, as (what, keys) rows built when it opened.
    Shortcuts(Vec<(String, crate::help::ShortcutKeys)>),
    /// The settings dialog (boxed: it is much larger than the rest).
    Settings(Box<settings_dialog::SettingsDialog>),
    /// Global list of saved and running workspaces.
    WorkspaceManager(Box<super::workspace_manager::Manager>),
    /// Every conversation between agents.
    Messages(Box<super::messages::page::MessagesPage>),
    /// What the tab markers mean.
    TabMarkers,
    /// Version and license.
    About,
    /// Asks before reopening a session and running its last command again.
    Reopen {
        /// The session to reopen.
        session: SessionId,
        /// The command as shown: in full, control characters made visible.
        command: String,
        /// The question, naming the session.
        label: String,
        /// The session's profile resolved, for starting it again.
        launch: Option<LaunchSpec>,
        /// A profile that no longer exists: its notice shows on reopening.
        missing: Option<String>,
    },
    /// Asks before running the command a restored terminal holds (ADR-0034): the re-run dialog with Run and
    /// Don't Run.
    Held {
        /// The restored terminal.
        term: TerminalId,
        /// The command as shown: in full, control characters made visible.
        command: String,
        /// The question, naming the tab.
        label: String,
    },
    /// Names a new workspace before it is created (New Workspace).
    NewWorkspace {
        /// Optional starting folder, including any pending lookup.
        folder: Box<super::name_dialog::FolderPicker>,
        /// The text being edited.
        text: String,
    },
    /// Renames a workspace.
    RenameWorkspace {
        /// The workspace.
        workspace: WorkspaceId,
        /// Its name when the dialog opened.
        current: String,
        /// The text being edited.
        text: String,
    },
    /// Asks before Witty adds hooks to an agent's global settings.
    Consent(ConsentDialog),
    /// Asks before a paste that could run lines, is large, or (Paste Raw) holds control characters: the re-run
    /// dialog's frame with Paste (or Paste Raw) and Cancel.
    Paste {
        /// The terminal that was the target when the paste was asked for.
        term: TerminalId,
        /// Which paste: it names the confirming button and the message sent.
        kind: PasteKind,
        /// Where the paste came from: where Paste looks up the terminal's paste mode again.
        from: PasteFrom,
        /// The text sent on Paste (trimmed, for an ordinary paste).
        text: WireText<MAX_PASTE>,
        /// The reasons the question shows.
        reasons: Vec<PasteReason>,
        /// The question: a first line, then one line per reason.
        question: String,
        /// The text as the dialog shows it, built once when it opened (`paste_check::preview`).
        preview: String,
    },
}

impl From<crate::reopen::ReopenQuestion> for Dialog {
    fn from(q: crate::reopen::ReopenQuestion) -> Self {
        Self::Reopen {
            session: q.session,
            command: q.command,
            label: q.label,
            launch: q.launch,
            missing: q.missing,
        }
    }
}

/// Where a paste came from, which says where its terminal's paste mode is looked up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PasteFrom {
    /// A local path drop. The server checks the current foreground at send time.
    Drop,
    /// The window: its own view of the terminal (off when it holds none).
    Window,
    /// The Overview's preview: the previewed screen (off when there is none).
    OverviewPreview,
}

/// The confirmation Quit and End Everything always shows.
pub(super) fn quit_all_dialog() -> Dialog {
    Dialog::Confirm {
        text: "This ends every terminal in every workspace, including detached ones.".to_owned(),
        ok: "Quit and End Everything",
        then: Confirmed::QuitAll,
    }
}
