//! The glue of an upgrade (ADR-0037; the model and what it does is `crate::upgrade`): `new_window` holds the new
//! build's window's steps (the keeper's answer, the run, its outcomes and their banners), `old_window` an older
//! server's window's (`Upgrading`'s overlay, `Relaunch`, `UpgradeAborted`'s warnings), and this file the text a
//! window carries across a relaunch: what it last put on the clipboard, and what the window it replaced handed it,
//! set in its first drawn frame. `tests` (in tests only) runs both sides through the window.

mod new_window;
mod old_window;

use super::ClientApp;
use crate::selection::CopyTarget;

impl ClientApp {
    /// Puts `text` on the clipboard (remembering it, to carry across a relaunch) or offers it as the primary
    /// selection.
    pub(in crate::app) fn set_clipboard(&mut self, target: CopyTarget, text: String) {
        match target {
            CopyTarget::Clipboard => {
                self.upgrade.remember(&text);
                self.ctx.copy_text(text);
            }
            CopyTarget::Primary => {
                self.ctx
                    .send_cmd(egui::OutputCommand::TextSelectionSettled(text));
            }
        }
    }

    /// From the end of a drawn frame: remembers a text put on the clipboard without [`Self::set_clipboard`] (a text
    /// field's copy, a Git view's "Copy"), to carry it across a relaunch too.
    pub(in crate::app) fn note_copies(&mut self) {
        let copied = self.ctx.output(|o| {
            o.commands.iter().rev().find_map(|c| match c {
                egui::OutputCommand::CopyText(text) => Some(text.clone()),
                _ => None,
            })
        });
        if let Some(text) = copied {
            self.upgrade.remember(&text);
        }
    }

    /// From the first drawn frame: sets what the replaced window handed over.
    pub(in crate::app) fn set_handed_text(&mut self) {
        let Some(handed) = self.upgrade.take_handed() else {
            return;
        };
        if let Some(text) = handed.text.clipboard {
            if handed.clipboard_set {
                self.upgrade.remember(&text);
            } else {
                self.set_clipboard(CopyTarget::Clipboard, text);
            }
        }
        if let Some(text) = handed.text.primary {
            self.set_clipboard(CopyTarget::Primary, text);
        }
    }
}

#[cfg(test)]
mod tests;
