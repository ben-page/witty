//! The paste dialog's view and builder: the question, the preview and the
//! Paste and Cancel buttons.

use egui::{Context, Ui};
use jetty_protocol::{MAX_PASTE, TerminalId, WireText};

use super::dialog_frame::{self, WIDE};
use super::reopen_view::question_and_text;
use super::{Dialog, PasteFrom};
use crate::paste_check::{self, PasteKind, PasteReason};

/// What the user did in the paste dialog this frame.
pub(super) enum PastePick {
    /// Nothing yet.
    Open,
    /// Paste (or Paste Raw).
    Paste,
    /// Cancel or Escape.
    Cancel,
}

/// Shows the paste dialog in the re-run dialog's frame: the `question`, the
/// `preview` in its scroll box, then `ok` (Paste or Paste Raw) and Cancel.
/// Enter presses only a focused button; the first Tab focuses Cancel
/// (`focus_safe`); Escape is Cancel.
pub(super) fn show_paste(
    ctx: &Context,
    question: &str,
    preview: &str,
    ok: &str,
    focus_safe: bool,
) -> PastePick {
    let body = |ui: &mut Ui| question_and_text(ui, question, preview);
    let (paste, cancel) = dialog_frame::dialog(ctx, WIDE, body, |ui| {
        let paste = ui.button(ok).clicked();
        (
            paste,
            dialog_frame::safe_button(ui, "Cancel", focus_safe).clicked(),
        )
    });
    if paste {
        PastePick::Paste
    } else if cancel || dialog_frame::escape_pressed(ctx) {
        PastePick::Cancel
    } else {
        PastePick::Open
    }
}

/// The paste dialog for `text` bound for `term`: the question (`Paste this
/// text?`, or for Paste Raw `Paste this text with its control characters?`,
/// then one line per reason) and the preview, built once here.
pub(super) fn paste_dialog(
    term: TerminalId,
    kind: PasteKind,
    from: PasteFrom,
    text: WireText<MAX_PASTE>,
    reasons: Vec<PasteReason>,
) -> Dialog {
    let question = paste_question(kind, &reasons);
    let preview = paste_check::preview(text.as_str());
    Dialog::Paste {
        term,
        kind,
        from,
        text,
        reasons,
        question,
        preview,
    }
}

/// The paste dialog's question for a `kind` paste asked about for `reasons`.
pub(super) fn paste_question(kind: PasteKind, reasons: &[PasteReason]) -> String {
    let mut question = match kind {
        PasteKind::Plain => "Paste this text?",
        PasteKind::Raw => "Paste this text with its control characters?",
    }
    .to_owned();
    for r in reasons {
        question.push('\n');
        question.push_str(&paste_check::reason_line(r));
    }
    question
}
