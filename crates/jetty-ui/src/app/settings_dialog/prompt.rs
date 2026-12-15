//! What the settings dialog says besides its settings: the error banner above
//! the pages, the "Discard changes?" question that replaces them, the line
//! above a page read-only while the file has an error, and the layout of a
//! line of text with buttons at its right.

use egui::{Align, Color32, Label, Layout, RichText, Ui, vec2};

use super::draw::TITLE_PT;
use super::row_look::{DOT_GAP, DOT_W};
use crate::chrome::ChromeColors;
use crate::settings_state::SettingsFileError;

/// The read-only line, wrapped, in line with a page's title, in the error
/// colour, with an Open config.toml button beside it. The button is laid
/// out first, at the right, so the line wraps in the width it leaves at any
/// font size. Whether the button was clicked.
pub(super) fn read_only_notice(ui: &mut Ui, line: &str, chrome: &ChromeColors) -> bool {
    ui.horizontal_top(|ui| {
        ui.add_space(DOT_W + DOT_GAP);
        let text = RichText::new(line).color(error_colour(chrome.dark));
        line_with_buttons(ui, text, |ui| ui.button("Open config.toml").clicked())
    })
    .inner
}

/// Error text on a dark chrome.
pub(super) const ERROR_ON_DARK: Color32 = Color32::from_rgb(0xf0, 0x6b, 0x6b);
/// Error text on a light chrome: darker, so it reads.
pub(super) const ERROR_ON_LIGHT: Color32 = Color32::from_rgb(0xb0, 0x1e, 0x1e);
/// The space under the notices, in points.
const GAP: f32 = 8.0;
/// The space between a line's text and the buttons at its right, in points.
const BUTTON_GAP: f32 = 12.0;
/// Most config errors the banner lists; the rest are counted in one line, so
/// a broken table does not push the pages out of view.
const MAX_BANNER_ERRORS: usize = 10;

/// `text`, wrapped, with `buttons` at its right, spaced as the dialog's
/// footer spaces its own (the pane draws with none). The buttons are laid
/// out first, right to left, so the text wraps in the width they leave at
/// any font size. What `buttons` returned.
pub(super) fn line_with_buttons<R>(
    ui: &mut Ui,
    text: RichText,
    buttons: impl FnOnce(&mut Ui) -> R,
) -> R {
    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
        let footer = ui.ctx().global_style().spacing.item_spacing.x;
        let did = ui
            .scope(|ui| {
                ui.spacing_mut().item_spacing.x = footer;
                buttons(ui)
            })
            .inner;
        let text_w = (ui.available_width() - BUTTON_GAP).max(0.0);
        ui.add_space(BUTTON_GAP);
        ui.allocate_ui_with_layout(vec2(text_w, 0.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(text_w);
            ui.add(Label::new(text).wrap());
        });
        did
    })
    .inner
}

/// The error banner (every error in the config file at the last load) and
/// the last Save's error, each a line of framing over its text, above the
/// pages. Draws nothing when there are none.
pub(super) fn notices(
    ui: &mut Ui,
    reload_errors: &[SettingsFileError],
    save_error: Option<&str>,
    chrome: &ChromeColors,
) {
    let color = error_colour(chrome.dark);
    if !reload_errors.is_empty() {
        let frame = match reload_errors.len() {
            1 => "config.toml has an error; a change elsewhere in the file still saves, a change to a table or setting listed here is refused:".to_owned(),
            n => format!("config.toml has {n} errors; a change elsewhere in the file still saves, a change to a table or setting listed here is refused:"),
        };
        ui.label(RichText::new(frame).color(color));
        for error in reload_errors.iter().take(MAX_BANNER_ERRORS) {
            ui.label(RichText::new(error.text()).color(color));
        }
        if let Some(more) = reload_errors.len().checked_sub(MAX_BANNER_ERRORS)
            && more > 0
        {
            ui.label(RichText::new(format!("and {more} more")).color(color));
        }
        ui.add_space(GAP);
    }
    // Every refused Save says why, even with the same text as a banner line:
    // the banner says the rest of the file still saves, so it does not explain a refusal.
    if let Some(text) = save_error {
        notice(ui, "Not saved:", text, color);
    }
}

/// The colour errors are drawn in, on a dark chrome or a light one.
pub(super) fn error_colour(dark: bool) -> Color32 {
    if dark { ERROR_ON_DARK } else { ERROR_ON_LIGHT }
}

/// A line saying what the error is, over the error.
fn notice(ui: &mut Ui, frame: &str, error: &str, color: Color32) {
    ui.label(RichText::new(frame).color(color));
    ui.label(RichText::new(error).color(color));
    ui.add_space(GAP);
}

/// The question that replaces the pages once Cancel finds edits.
pub(super) fn discard_question(ui: &mut Ui, chrome: &ChromeColors) {
    ui.add_space(GAP);
    ui.label(
        RichText::new("Discard changes?")
            .size(TITLE_PT)
            .color(chrome.strong),
    );
    ui.add_space(4.0);
    ui.label(RichText::new("Your edits to the settings will be lost.").color(chrome.dim));
}
