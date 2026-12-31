//! The Overview overlay's effects carried out: what it asks the window for, its layout kept
//! for the next window, and its dialog shown as one of the window's own.

use witty_protocol::{
    ClientMsg, CloseTarget, KeyCode, KeyEvent, KeyName, OverviewRequest, TerminalId,
};

use super::super::{ClientApp, Confirmed, Dialog, PasteFrom, WindowTarget};
use crate::command::Command;
use crate::overview::GroupBy;
use crate::overview::dialogs::OverviewDialog;
use crate::overview::overlay::{Effect, OverviewState};
use crate::paste_check::PasteKind;
use crate::raise::Bring;

impl ClientApp {
    /// Saves the open overlay's layout when the user changed it (the
    /// grouping or a Quiet or Recently closed fold), so the next window opens
    /// with it.
    fn remember_overview_layout(&mut self) {
        let Some(layout) = self.overview.as_ref().map(OverviewState::layout) else {
            return;
        };
        self.keep_overview_layout(layout);
    }

    /// Carries out the overlay's effects, then shows its dialog when no
    /// other dialog is open.
    pub(super) fn overview_effects(&mut self) {
        self.remember_overview_layout();
        let effects = self
            .overview
            .as_mut()
            .map_or_else(Vec::new, OverviewState::take_effects);
        // `AttachHere` then `Close`: the overlay waits for the new view.
        let mut attached = false;
        for e in effects {
            match e {
                Effect::Send(m) => self.send(m),
                Effect::FinishPreview(term, releases) => self.finish_preview(term, releases),
                Effect::CloseTerminal { term, question } => {
                    self.close_unless_running(CloseTarget::Terminal(term), question);
                }
                Effect::Close => self.close_overlay(attached),
                Effect::RunAction(a) => self.run_action(a),
                Effect::RequestPaste => self
                    .ctx
                    .send_viewport_cmd(egui::ViewportCommand::RequestPaste),
                Effect::Paste { term, text } => {
                    self.paste_from(term, &text, PasteKind::Plain, PasteFrom::OverviewPreview);
                }
                Effect::Typing(term) => self.start_typing_in_preview(term),
                Effect::Notice(text) => self.show_notice(text),
                Effect::Reveal(term) => self.reveal_with_token(Bring::Terminal(term)),
                Effect::RaiseWorkspace(ws) => self.reveal_with_token(Bring::Workspace(ws)),
                Effect::AttachHere(to) => {
                    attached = true;
                    self.attach_here(to);
                }
                Effect::Launch(target) => {
                    // Single window mode shows a detached workspace here
                    // instead: the Overview closes, as for this window's own.
                    let here = self.single_window() && matches!(target, WindowTarget::Workspace(_));
                    self.queue_launch(target);
                    if here {
                        self.close_overlay(attached);
                    }
                }
                Effect::CloseWindow => self.close_after_reveal(),
                Effect::StreamStopped(t) => self.mirror.stop_preview(t),
            }
        }
        self.show_overview_dialog();
    }

    /// Window close can bypass the Overview's own close action.
    pub(in crate::app) fn finish_preview_on_exit(&mut self) {
        if let Some((term, releases)) = self
            .overview
            .as_mut()
            .and_then(OverviewState::take_preview_input)
        {
            self.finish_preview(term, releases);
        }
    }

    /// Key-ups can be lost while the upgrade overlay takes all input. End
    /// only the presses sent before the pause. Focus is still the frame's.
    pub(in crate::app) fn release_paused_preview(&mut self) {
        if let Some((term, releases)) = self
            .overview
            .as_mut()
            .and_then(OverviewState::take_preview_input)
        {
            self.release_preview_keys(term, releases);
        }
    }

    fn release_preview_keys(&mut self, term: TerminalId, releases: Vec<KeyEvent>) {
        if releases.is_empty() {
            return;
        }
        // A new view can change the selection before this frame's key pass.
        // Read the tap's current modifiers without draining its records.
        let platform = if crate::app::window_has_focus(&self.ctx) {
            self.raise.key_tap(self.other_key_tap.as_mut()).mods_now()
        } else {
            None
        };
        let mods = self.ctx.input(|i| crate::input::egui_mod_bits(i.modifiers))
            | crate::input::platform_mod_bits(platform);
        for mut event in releases {
            // Keypad multiply has no egui event. All its modifiers are the tap's.
            event.mods = if event.key == KeyCode::Named(KeyName::KpMultiply) {
                platform.map_or(0, witty_platform::KeyMods::bits)
            } else {
                mods
            };
            self.send(ClientMsg::Key { term, event });
        }
    }

    /// The server accepts these messages only while the window owns or
    /// previews this terminal. Send them before telling it about the change.
    pub(super) fn finish_preview(&mut self, term: TerminalId, releases: Vec<KeyEvent>) {
        self.release_preview_keys(term, releases);
        self.leave_preview_focus(term);
    }

    /// Closes a page that takes the whole sheet, and the Overview with it.
    pub(in crate::app) fn close_sheet(&mut self) {
        self.close_dialog();
        self.close_overlay(false);
    }

    /// From a page that takes the whole sheet to the list grouped by `group`.
    pub(in crate::app) fn sheet_to_list(&mut self, group: GroupBy) {
        self.close_answered_dialog();
        if self.overview.is_none() {
            self.open_overview(OverviewRequest::Show);
        }
        if let Some(ov) = &mut self.overview {
            ov.select_tab(group);
        }
        self.refresh_overview();
        self.ctx.request_repaint();
    }

    /// Whether the keyboard is on the tabs of the open Overview.
    pub(in crate::app) fn on_overview_tabs(&self) -> bool {
        let ov = self.overview.as_ref();
        ov.is_some_and(OverviewState::keyboard_on_tabs)
    }

    /// From another page that takes the whole sheet to the messages. `on_tabs`: the tabs have the keyboard there.
    pub(in crate::app) fn sheet_to_messages(&mut self, on_tabs: bool) {
        self.close_answered_dialog();
        self.open_messages(on_tabs);
    }

    /// From another page that takes the whole sheet to Manage. `on_tabs`: the tabs have the keyboard there.
    pub(in crate::app) fn sheet_to_manage(&mut self, on_tabs: bool) {
        self.close_answered_dialog();
        self.open_workspace_manager(on_tabs);
    }

    /// From a page that takes the whole sheet to terminal `term`: as Open on its row in the
    /// list, and the Overview closes also where it would stay (the terminal is shown elsewhere).
    pub(in crate::app) fn sheet_to_terminal(&mut self, term: TerminalId) {
        self.close_answered_dialog();
        let mine = self.mirror.workspace().map(|w| w.id);
        let mode = self.settings.get().workspaces.window_mode;
        let opened = self
            .overview
            .as_mut()
            .is_some_and(|ov| ov.open_terminal(term, mine, mode));
        if opened {
            self.overview_effects();
        } else {
            // The server knows where it is.
            self.reveal_with_token(Bring::Terminal(term));
            if !self.has_workspace() {
                self.close_after_reveal();
            }
        }
        if self.has_workspace() && self.overview.is_some() {
            self.close_overlay(false);
        }
        self.ctx.request_repaint();
    }

    /// Shows the overlay's dialog as one of the window's own (so the rename,
    /// confirmation and re-run dialogs are the existing ones). Taken from
    /// the overlay either way: refused while a dialog is open, it is
    /// dropped, never shown later out of context.
    pub(in crate::app) fn show_overview_dialog(&mut self) {
        let Some(d) = self.overview.as_mut().and_then(OverviewState::take_dialog) else {
            return;
        };
        let d = match d {
            OverviewDialog::ConfirmEnd { text, then } => Dialog::Confirm {
                text,
                ok: crate::end_workspace::OK,
                then: Confirmed::Send(vec![then]),
            },
            OverviewDialog::Rename { tab, title } => Dialog::Rename { tab, text: title },
            OverviewDialog::QuitAll { text } => Dialog::Confirm {
                text,
                ok: "Quit and End Everything",
                then: Confirmed::QuitAll,
            },
            OverviewDialog::Reopen(session) => {
                self.run(Command::ReopenClosed(session));
                return;
            }
        };
        self.open_dialog(d);
    }
}
