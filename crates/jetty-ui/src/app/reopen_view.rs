//! The Reopen dialog's view, which the held-command dialog shares: the
//! question, the whole command in a scrollable box, and the buttons.

use egui::{Context, Ui};

use super::dialog_frame::{self, TEXT_HEIGHT, WIDE};

/// What the user did in the re-run dialog this frame.
pub(super) enum ReopenPick {
    /// Nothing yet.
    Open,
    /// Cancel or Escape.
    Cancel,
    /// The run button (`run`) or the other one ("Just Reopen", "Don't Run").
    Reopen {
        /// Run the last command again.
        run: bool,
    },
}

/// The re-run dialog's buttons besides Cancel: the one that runs, the other
/// one, and which of them all is safe (takes the first Tab).
#[derive(Clone, Copy)]
pub(super) struct ReopenButtons {
    run: &'static str,
    other: &'static str,
    safe: SafeButton,
}

/// The re-run dialog's safe button.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SafeButton {
    /// The other one: it runs nothing.
    Other,
    /// Cancel: the other one changes something too.
    Cancel,
}

/// The re-run dialog's buttons for Reopen: run, then reopen without running
/// (safe: it runs nothing).
pub(super) const REOPEN_BUTTONS: ReopenButtons = ReopenButtons {
    run: "Reopen and Run",
    other: "Just Reopen",
    safe: SafeButton::Other,
};
/// The re-run dialog's buttons for a restored terminal's held command: run it, or drop it (Cancel, which leaves it
/// held, is safe).
pub(super) const HELD_BUTTONS: ReopenButtons = ReopenButtons {
    run: "Run",
    other: "Don't Run",
    safe: SafeButton::Cancel,
};

/// Shows the re-run dialog: the question, the whole command in a
/// monospace, wrapped, scrollable box, and its buttons, `run` and `other`
/// then Cancel (Escape is Cancel). Until it is `armed` (a dialog the user did
/// not open, see `dialog_slot`) its buttons are disabled and Escape counts for
/// nothing. The safe button takes the focus when `focus_safe`.
pub(super) fn show_reopen(
    ctx: &Context,
    command: &str,
    label: &str,
    buttons: ReopenButtons,
    armed: bool,
    focus_safe: bool,
) -> ReopenPick {
    let body = |ui: &mut Ui| question_and_text(ui, label, command);
    let (run, reopen, cancel) = dialog_frame::dialog(ctx, WIDE, body, |ui| {
        if !armed {
            ui.disable();
        }
        let run = ui.button(buttons.run).clicked();
        let other_safe = focus_safe && buttons.safe == SafeButton::Other;
        let reopen = dialog_frame::safe_button(ui, buttons.other, other_safe).clicked();
        let cancel_safe = focus_safe && buttons.safe == SafeButton::Cancel;
        (
            run,
            reopen,
            dialog_frame::safe_button(ui, "Cancel", cancel_safe).clicked(),
        )
    });
    if !armed {
        ReopenPick::Open
    } else if run || reopen {
        ReopenPick::Reopen { run }
    } else if cancel || dialog_frame::escape_pressed(ctx) {
        ReopenPick::Cancel
    } else {
        ReopenPick::Open
    }
}

/// The re-run dialog's body, which the paste dialog shares: the question
/// `label`, then `text` in a monospace, wrapped box that scrolls past
/// [`TEXT_HEIGHT`].
pub(super) fn question_and_text(ui: &mut Ui, label: &str, text: &str) {
    ui.label(label);
    ui.add_space(6.0);
    egui::Frame::group(ui.style()).show(ui, |ui| {
        egui::ScrollArea::vertical()
            .max_height(TEXT_HEIGHT)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.add(egui::Label::new(egui::RichText::new(text).monospace()).wrap());
            });
    });
}
