//! The modal dialogs' type ([`Dialog`], what [`Confirmed`] does, where a
//! paste came from) and their dispatcher: showing the open one (the command
//! palette, a confirmation, the Reopen dialog, renaming a tab or a workspace,
//! naming a new workspace, the paste dialog) and carrying out its choice. The
//! consent dialog is `consent`, the Reopen model is `crate::reopen`.
//!
//! This file stays past 400 lines: [`Dialog`]'s variants and the dispatcher's
//! one `match` over them belong together.

use egui::Ui;
use jetty_config::Action;
use jetty_protocol::{
    ClientMsg, LaunchSpec, MAX_PASTE, SessionId, TabId, TerminalId, WireText, WorkspaceId,
};

use super::consent::{ConsentDialog, show_consent};
use super::dialog_frame::{self, NARROW};
use super::held_dialog::held_dialog;
use super::name_dialog::{Named, name_dialog};
use super::paste_dialog::{PastePick, paste_question, show_paste};
use super::reopen::{HELD_BUTTONS, REOPEN_BUTTONS, ReopenPick, show_reopen};
use super::{ClientApp, help, settings_dialog};
use crate::consent::{self, ConsentPick};
use crate::palette::{self, Palette, PaletteOutcome, PaletteTarget};
use crate::paste_check::{self, PasteKind, PasteReason};
use crate::reopen::{missing_profile_notice, rerun_choice};

/// What a confirmation dialog does when the user confirms.
pub(super) enum Confirmed {
    /// Send these messages.
    Send(Vec<ClientMsg>),
    /// Quit and End Everything.
    QuitAll,
    /// Stop the older server and start this version's.
    RestartServer,
    /// Hand the older server's terminals to this version's (ADR-0037).
    Upgrade,
}

/// A modal dialog.
pub(super) enum Dialog {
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
    /// The command palette.
    Palette(Palette),
    /// The keyboard shortcuts, as (what, keys) rows built when it opened.
    Shortcuts(Vec<(String, crate::help::ShortcutKeys)>),
    /// The settings dialog (boxed: it is much larger than the rest).
    Settings(Box<settings_dialog::SettingsDialog>),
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
    /// Asks before Jetty adds hooks to an agent's global settings.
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
    /// The window: its own view of the terminal (off when it holds none).
    Window,
    /// The Overview's preview: the previewed screen (off when there is none).
    OverviewPreview,
}

impl ClientApp {
    /// Quit and End Everything, once confirmed.
    fn quit_all(&mut self) {
        if matches!(self.conn_state(), Some(crate::ConnState::Ready)) {
            self.life.quit();
            self.send(ClientMsg::QuitAll);
        } else {
            self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// Carries out the palette entry the user chose: a row resolves now,
    /// against the window as it is (a built-in as its chord would, a profile,
    /// split or move row as the menus would).
    fn run_palette_target(&mut self, target: &PaletteTarget) {
        let command = target.resolve(&self.window_facts());
        match (command, target) {
            (Some(c), _) => self.run(c),
            // A built-in that cannot act may say why.
            (None, PaletteTarget::Builtin(id)) => self.run_builtin(*id),
            (None, _) => {}
        }
    }

    /// Shows the open command palette and carries out its outcome.
    fn show_palette(&mut self) {
        let Some(Dialog::Palette(slot)) = self.dialog.as_mut() else {
            return;
        };
        // Out of the slot while it is drawn: the facts borrow the whole app.
        let mut p = std::mem::take(slot);
        let chord = self
            .bindings
            .iter()
            .find(|(_, a)| *a == Action::CommandPalette)
            .map(|(c, _)| c);
        let outcome = palette::show(&self.ctx, &mut p, &self.window_facts(), chord);
        if let Some(Dialog::Palette(slot)) = self.dialog.as_mut() {
            *slot = p;
        }
        match outcome {
            PaletteOutcome::Open => {}
            PaletteOutcome::Close => self.close_dialog(),
            PaletteOutcome::Run(target) => {
                // Closed first, so a target that opens a dialog shows it.
                self.close_answered_dialog();
                self.run_palette_target(&target);
            }
        }
    }

    /// Opens the consent request that waited for the open dialog to close.
    fn open_waiting_consent(&mut self) {
        if let Some(v) = self.consent_queue.next(!self.dialog.is_open()) {
            self.open_dialog(Dialog::Consent(ConsentDialog::new(v)));
        }
    }

    /// With no dialog open, asks about the next held command of this window's workspace (see [`held_dialog`]),
    /// once per terminal.
    fn open_held_dialog(&mut self) {
        if self.dialog.is_open() {
            return;
        }
        let busy = |t| self.is_busy(t);
        let Some(d) = self
            .mirror
            .workspace()
            .and_then(|ws| held_dialog(ws, self.mirror.focused(), &self.held_asked, &busy))
        else {
            return;
        };
        if let Dialog::Held { term, .. } = &d {
            self.held_asked.insert(*term);
        }
        self.open_dialog(d);
    }

    /// Shows the open held-command dialog and sends its answer: Run or Don't Run; Cancel leaves the command held. After
    /// Run the terminal may be asked about again: the server keeps the command when a program started meanwhile, and
    /// the prompt comes back once the terminal is idle.
    fn show_held_dialog(&mut self, armed: bool, focus_safe: bool) {
        let Some(Dialog::Held {
            term,
            command,
            label,
        }) = self.dialog.as_ref()
        else {
            return;
        };
        let term = *term;
        match show_reopen(&self.ctx, command, label, HELD_BUTTONS, armed, focus_safe) {
            ReopenPick::Open => {}
            ReopenPick::Cancel => self.close_dialog(),
            ReopenPick::Reopen { run } => {
                if run {
                    self.held_asked.remove(&term);
                }
                self.send(ClientMsg::AnswerHeld { term, run });
                self.close_answered_dialog();
            }
        }
    }

    /// Shows the open paste dialog: Paste (or Paste Raw) confirms ([`Self::confirm_paste`]); Cancel and Escape send
    /// nothing. The user opened it, so it is armed at once.
    fn show_paste_dialog(&mut self, focus_safe: bool) {
        let Some(Dialog::Paste {
            kind,
            question,
            preview,
            ..
        }) = self.dialog.as_ref()
        else {
            return;
        };
        let ok = match kind {
            PasteKind::Plain => "Paste",
            PasteKind::Raw => "Paste Raw",
        };
        match show_paste(&self.ctx, question, preview, ok, focus_safe) {
            PastePick::Open => {}
            PastePick::Cancel => self.close_dialog(),
            PastePick::Paste => self.confirm_paste(),
        }
    }

    /// Paste in the open paste dialog. The held text is checked again (not trimmed again) with its terminal's paste
    /// mode and `[paste]` as they are now, since the program may have changed while the dialog was open. A reason the
    /// question did not show rebuilds the question in place and sends nothing; otherwise the text goes to its
    /// terminal, which returns to its live screen.
    fn confirm_paste(&mut self) {
        let Some(&Dialog::Paste {
            term, kind, from, ..
        }) = self.dialog.as_ref()
        else {
            return;
        };
        let bracketed = self.paste_mode(term, from);
        let Some(Dialog::Paste {
            text,
            reasons,
            question,
            ..
        }) = self.dialog.as_mut()
        else {
            return;
        };
        let now = paste_check::reasons(text.as_str(), kind, bracketed, &self.settings.get().paste);
        if now.iter().any(|r| !reasons.contains(r)) {
            *question = paste_question(kind, &now);
            *reasons = now;
            return;
        }
        let text = text.clone();
        self.send_paste(term, kind, text);
        self.close_answered_dialog();
    }

    /// Opens a dialog that waited for none to be open: a consent request, else a held command's question.
    fn open_waiting_dialog(&mut self) {
        self.open_waiting_consent();
        self.open_held_dialog();
    }

    /// Shows the open dialog if it draws its own frame and carries out its own outcome (the palette, the settings
    /// dialog, a held command's question, the paste dialog); `false` for any other.
    fn show_own_frame_dialog(&mut self, armed: bool, focus_safe: bool) -> bool {
        match self.dialog.as_ref() {
            Some(Dialog::Palette(_)) => self.show_palette(),
            Some(Dialog::Settings(_)) => self.show_settings_dialog(),
            Some(Dialog::Held { .. }) => self.show_held_dialog(armed, focus_safe),
            Some(Dialog::Paste { .. }) => self.show_paste_dialog(focus_safe),
            _ => return false,
        }
        true
    }

    /// Shows the open dialog, if any.
    pub(super) fn dialogs(&mut self) {
        self.open_waiting_dialog();
        // False only for a dialog the user did not open, inside its arming.
        let armed = self.arm_dialog();
        // The first Tab goes to the safe button.
        let focus_safe = self.dialog.is_open() && self.dialog_keyboard_start(armed);
        if self.show_own_frame_dialog(armed, focus_safe) {
            return;
        }
        let Some(dialog) = self.dialog.as_mut() else {
            return;
        };
        let mut close = false;
        // Closed by its own answer (`close` need not be set too): the
        // unanswered duty must not run.
        let mut answered = false;
        let mut send = Vec::new();
        let mut notice = None;
        // A confirmation's own step (Quit and End Everything, Restart server, Upgrade), run once it is closed.
        let mut step = None;
        // New Workspace's Create: the name (`None`: a generated one).
        let mut create_workspace = None;
        let ctx = self.ctx.clone();
        match dialog {
            Dialog::Confirm { text, ok, then } => {
                // A long question (the Overview's Quit and End Everything
                // list) scrolls in the frame, keeping the buttons on screen.
                let body = |ui: &mut Ui| {
                    ui.label(text.as_str());
                };
                let (confirmed, cancel) = dialog_frame::dialog(&ctx, NARROW, body, |ui| {
                    let confirmed = ui.button(*ok).clicked();
                    (
                        confirmed,
                        dialog_frame::safe_button(ui, "Cancel", focus_safe).clicked(),
                    )
                });
                if confirmed {
                    match then {
                        Confirmed::Send(msgs) => send.append(msgs),
                        Confirmed::QuitAll | Confirmed::RestartServer | Confirmed::Upgrade => {
                            step = Some(std::mem::replace(then, Confirmed::Send(Vec::new())));
                        }
                    }
                    answered = true;
                } else if cancel || dialog_frame::escape_pressed(&ctx) {
                    close = true;
                }
            }
            // Shown above.
            Dialog::Palette(_)
            | Dialog::Settings(_)
            | Dialog::Held { .. }
            | Dialog::Paste { .. } => {}
            Dialog::Shortcuts(rows) => close = help::show_shortcuts(&ctx, rows),
            Dialog::About => {
                close = help::show_about(&ctx, &mut self.about_icon);
            }
            Dialog::Consent(c) => {
                let p = show_consent(&ctx, c, armed, focus_safe);
                send.extend(consent::reply(&c.view.adapter, p));
                answered = p != ConsentPick::Open;
            }
            Dialog::Reopen {
                session,
                command,
                label,
                launch,
                missing,
            } => match show_reopen(&ctx, command, label, REOPEN_BUTTONS, true, focus_safe) {
                ReopenPick::Open => {}
                ReopenPick::Cancel => close = true,
                ReopenPick::Reopen { run } => {
                    send.push(rerun_choice(*session, run, launch.clone()));
                    notice = missing.as_deref().map(missing_profile_notice);
                    answered = true;
                }
            },
            Dialog::Rename { .. }
            | Dialog::RenameWorkspace { .. }
            | Dialog::NewWorkspace { .. } => {
                if let Some(named) = name_dialog(&ctx, dialog, &mut close) {
                    match named {
                        Named::Send(msg) => send.extend(msg),
                        Named::CreateWorkspace(name) => create_workspace = Some(name),
                    }
                    answered = true;
                }
            }
        }
        for m in send {
            self.send(m);
        }
        if let Some(text) = notice {
            self.show_notice(text);
        }
        if answered {
            self.close_answered_dialog();
        } else if close {
            self.close_dialog();
        }
        match step {
            Some(Confirmed::QuitAll) => self.quit_all(),
            Some(Confirmed::RestartServer) => self.restart_server(),
            Some(Confirmed::Upgrade) => self.start_upgrade(),
            Some(Confirmed::Send(_)) | None => {}
        }
        if let Some(name) = create_workspace {
            self.start_new_workspace(name);
        }
    }
}

/// The confirmation Quit and End Everything always shows.
pub(super) fn quit_all_dialog() -> Dialog {
    Dialog::Confirm {
        text: "This ends every terminal in every workspace, including detached ones.".to_owned(),
        ok: "Quit and End Everything",
        then: Confirmed::QuitAll,
    }
}

#[cfg(test)]
mod tests;
