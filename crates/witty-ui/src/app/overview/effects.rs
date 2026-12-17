//! The Overview overlay's effects carried out: what it asks the window for, its layout kept
//! for the next window, and its dialog shown as one of the window's own.

use witty_protocol::CloseTarget;

use super::super::{ClientApp, Confirmed, Dialog, PasteFrom, WindowTarget};
use crate::command::Command;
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
