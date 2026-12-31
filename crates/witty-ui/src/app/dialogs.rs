//! The modal dialogs' dispatcher (the type is `crate::app::dialog`): showing the open one (the command
//! palette, a confirmation, the Reopen dialog, renaming a tab or a workspace,
//! naming a new workspace, the paste dialog) and carrying out its choice. The
//! consent dialog is `consent`, the Reopen model is `crate::reopen`.

use egui::Ui;
use witty_config::Action;
use witty_protocol::ClientMsg;

use super::consent::{ConsentDialog, show_consent};
use super::dialog::{Confirmed, Dialog};
use super::dialog_frame::{self, NARROW};
use super::held_dialog::held_dialog;
use super::name_dialog::{Named, name_dialog};
use super::paste_dialog::{PastePick, paste_question, show_paste};
use super::reopen::{HELD_BUTTONS, REOPEN_BUTTONS, ReopenPick, show_reopen};
use super::{ClientApp, help, tab_markers};
use crate::consent::{self, ConsentPick};
use crate::palette::{self, PaletteOutcome, PaletteTarget};
use crate::paste_check::{self, PasteKind};
use crate::reopen::{missing_profile_notice, rerun_choice};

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
        let outcome = palette::show(&self.ctx, &mut p, &self.window_facts(), chord, &self.chrome);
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
        self.send_paste(term, kind, text, from);
        self.close_answered_dialog();
    }

    /// Opens a dialog that waited for none to be open: a consent request, else a held command's question. Called
    /// before the frame's input-method output, so the first frame with the dialog already ends a composition.
    pub(super) fn open_waiting_dialog(&mut self) {
        self.open_waiting_consent();
        self.open_held_dialog();
    }

    /// Shows the open dialog if it draws its own frame and carries out its own outcome (the palette, the settings
    /// dialog, a held command's question, paste and clipboard questions). Returns `false` for any other.
    fn show_own_frame_dialog(&mut self, armed: bool, focus_safe: bool) -> bool {
        match self.dialog.as_ref() {
            Some(Dialog::WorkspaceManager(_)) => self.show_workspace_manager(),
            Some(Dialog::Messages(_)) => self.show_messages(),
            Some(Dialog::Stack(..)) => self.show_stack(focus_safe),
            Some(Dialog::Layout(_)) => self.show_layout(focus_safe),
            Some(Dialog::Broadcast(_)) => self.show_broadcast(focus_safe),
            Some(Dialog::Palette(_)) => self.show_palette(),
            Some(Dialog::Settings(_)) => self.show_settings_dialog(),
            Some(Dialog::Held { .. }) => self.show_held_dialog(armed, focus_safe),
            Some(Dialog::Clipboard(_)) => self.show_clipboard(armed, focus_safe),
            Some(Dialog::Paste { .. }) => self.show_paste_dialog(focus_safe),
            _ => return false,
        }
        true
    }

    /// Shows the open dialog, if any.
    pub(super) fn dialogs(&mut self) {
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
        // Some confirmations resume an action once the dialog is closed.
        let mut step = None;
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
                    if let Confirmed::Send(msgs) = then {
                        send.append(msgs);
                    } else {
                        step = Some(std::mem::replace(then, Confirmed::Send(Vec::new())));
                    }
                    answered = true;
                } else if cancel || dialog_frame::escape_pressed(&ctx) {
                    close = true;
                }
            }
            // Shown above.
            Dialog::Stack(..)
            | Dialog::Layout(_)
            | Dialog::Broadcast(_)
            | Dialog::Palette(_)
            | Dialog::WorkspaceManager(_)
            | Dialog::Messages(_)
            | Dialog::Settings(_)
            | Dialog::Held { .. }
            | Dialog::Clipboard(_)
            | Dialog::Paste { .. } => {}
            Dialog::Shortcuts(rows) => close = help::show_shortcuts(&ctx, rows),
            Dialog::TabMarkers => close = tab_markers::show_for(self),
            Dialog::About => close = help::show_about(&ctx, &mut self.about_icon),
            Dialog::Consent(c) => {
                let p = show_consent(&ctx, c, armed, focus_safe);
                send.extend(consent::reply(&c.view, p));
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
                self.show_name_dialog();
                return;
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
        self.finish_confirmation(step);
    }

    fn finish_confirmation(&mut self, step: Option<Confirmed>) {
        match step {
            Some(Confirmed::CheckClose(target, question)) => self.close_reviewed(target, question),
            Some(Confirmed::CloseWindow) => self.close_window_now(),
            Some(Confirmed::DismissWindow) => self.close_empty_window(),
            Some(Confirmed::Reconnect) => self.restart(),
            Some(Confirmed::QuitAll) => self.quit_all(),
            Some(Confirmed::RestartServer) => self.restart_server(),
            Some(Confirmed::Upgrade) => self.start_upgrade(),
            Some(Confirmed::Send(_)) | None => {}
        }
    }

    fn show_name_dialog(&mut self) {
        let Some(dialog) = self.dialog.as_mut() else {
            return;
        };
        let mut close = false;
        let outcome = name_dialog(
            &self.ctx,
            dialog,
            &self.chrome,
            &mut close,
            &self.files,
            self.profiles.home.as_deref(),
        );
        if let Some(answer) = outcome {
            self.close_answered_dialog();
            match answer {
                Named::Send(Some(msg)) => self.send(msg),
                Named::Send(None) => {}
                Named::CreateWorkspace(name, Some(path)) => self.create_in_folder(name, path),
                Named::CreateWorkspace(name, None) => self.start_new_workspace(name),
            }
        } else if close {
            self.close_dialog();
        }
    }
}

#[cfg(test)]
pub(super) mod tests;
