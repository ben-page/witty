//! The rename and New Workspace dialogs' view: the open name dialog for one
//! frame, and what its confirmation does. `folder` browses and validates the optional directory.

mod folder;
pub(super) use folder::FolderPicker;

use egui::{Context, Id, Key, TextEdit, Ui};
use witty_protocol::{ClientMsg, WireName};

use super::Dialog;
use super::dialog_frame::{self, NARROW};
use crate::chrome::{ChromeColors, text_field};
use crate::workspaces::{cut_name, rename_message};

/// What a confirmed name dialog does.
pub(super) enum Named {
    /// Send this, if anything (an unchanged workspace name sends nothing).
    Send(Option<ClientMsg>),
    /// Start a new workspace with this name (`None`: a generated one).
    CreateWorkspace(Option<WireName>, Option<witty_protocol::WirePath>),
}

/// The open rename or New Workspace dialog for one frame: its answer once
/// confirmed; `None` while it is open or when it closed unanswered (`close`
/// set). Any other dialog: `None`.
pub(super) fn name_dialog(
    ctx: &Context,
    dialog: &mut Dialog,
    chrome: &ChromeColors,
    close: &mut bool,
    files: &std::sync::Arc<dyn witty_preview::FileReader>,
    home: Option<&str>,
) -> Option<Named> {
    match dialog {
        Dialog::Rename { tab, text } => {
            let title = rename_dialog(
                ctx,
                chrome,
                "Rename tab",
                Some("Leave empty to use the program’s title."),
                text,
                close,
            )?;
            Some(Named::Send(Some(ClientMsg::RenameTab {
                tab: *tab,
                title: (!title.is_empty()).then_some(title),
            })))
        }
        Dialog::RenameWorkspace {
            workspace,
            current,
            text,
        } => {
            let name = rename_dialog(ctx, chrome, "Rename workspace", None, text, close)?;
            Some(Named::Send(rename_message(*workspace, current, &name)))
        }
        Dialog::NewWorkspace { text, folder } => folder.show(ctx, chrome, text, close, files, home),
        _ => None,
    }
}

/// A name dialog for one frame: `prompt`, the text field (focused), then
/// the primary Rename button (or Enter in
/// the field), and Cancel (or Escape). Sets `close` when the user is done; returns the confirmed name,
/// cut by [`cut_name`] (empty when the field was left empty).
fn rename_dialog(
    ctx: &Context,
    chrome: &ChromeColors,
    prompt: &str,
    hint: Option<&str>,
    text: &mut String,
    close: &mut bool,
) -> Option<WireName> {
    let mut enter = false;
    let body = |ui: &mut Ui| {
        ui.heading(prompt);
        if let Some(hint) = hint {
            ui.weak(hint);
        }
        let edit = text_field(ui, chrome, TextEdit::singleline(text));
        // Once, when the dialog opens: Tab must be able to leave the field.
        let opening = super::dialog_slot::opening(ui.ctx());
        let focused = Id::unique("witty-rename-focused");
        if ui.data(|d| d.get_temp::<u64>(focused)) != Some(opening) {
            edit.request_focus();
            ui.data_mut(|d| d.insert_temp(focused, opening));
        }
        enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    };
    let (rename, cancel) = dialog_frame::dialog(ctx, NARROW, body, |ui| {
        let rename = dialog_frame::primary_button(ui, "Rename", chrome).clicked();
        (rename, ui.button("Cancel").clicked())
    });
    if rename || enter {
        *close = true;
        Some(cut_name(text))
    } else {
        *close |= cancel || dialog_frame::escape_pressed(ctx);
        None
    }
}
