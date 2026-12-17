//! The Menu shortcut keys row (`menus.chord_modifiers`), the one key with a
//! rule of its own: a value that would make shortcuts menu chords does not
//! reach the draft but asks first, under the row (Clear sets it and frees those
//! chords in one change, so the draft never holds a clash; Cancel changes
//! nothing). While `[keys]`, `[[profiles]]` or `[menus]` has an error the row
//! is read-only ([`RowCtx::locks`](super::controls::RowCtx::locks)). Its
//! question is the dialog's one open question, as a recorded chord's is.

use egui::Ui;
use witty_config::{Entry, SettingValue, Settings};

use super::SettingsDialog;
use super::recorder::question_line;
use super::row_look::{DOT_GAP, DOT_W};
use crate::chrome::ChromeColors;
use crate::settings_dialog::draft::Draft;
use crate::settings_dialog::shortcuts::{
    MENU_CHORD_MODIFIERS, ShortcutQuestion, clear_menu_chords, menu_chord_question, question_text,
};

/// The question's yes.
const CLEAR: &str = "Clear";

/// Whether `e` is the Menu shortcut keys row.
fn is_menu_keys(e: &Entry) -> bool {
    e.key == MENU_CHORD_MODIFIERS
}

/// Whether the pane shows the row: its page, or a search that finds it.
pub(super) fn shows_menu_keys(d: &mut SettingsDialog, searching: bool) -> bool {
    let Some(e) = witty_config::entry(MENU_CHORD_MODIFIERS) else {
        return false;
    };
    if searching {
        d.results()
            .iter()
            .any(|(_, es)| es.iter().any(|x| x.key == e.key))
    } else {
        d.category == e.category
    }
}

/// The row for one frame of the pane: its open question, and what the user
/// did on it.
#[derive(Debug, Default)]
pub(super) struct MenuKeys {
    /// The question open under the row.
    question: Option<ShortcutQuestion>,
    /// A tick that asks first: the question to open.
    asked: Option<ShortcutQuestion>,
    /// The open question's answer: `true` for Clear.
    answer: Option<bool>,
}

impl MenuKeys {
    /// The row with `question` open (another kind is not its).
    pub(super) fn new(question: Option<&ShortcutQuestion>) -> Self {
        let question = question
            .filter(|q| matches!(q, ShortcutQuestion::ClearMenuChords { .. }))
            .cloned();
        Self {
            question,
            ..Self::default()
        }
    }

    /// Whether `v`, picked on `e`, asks first instead of reaching `draft`:
    /// the row's value that would make shortcuts menu chords. The question
    /// opens after the pane is drawn ([`Self::carry_out`]).
    pub(super) fn asks_first(&mut self, e: &Entry, draft: &Draft, v: &SettingValue) -> bool {
        if !is_menu_keys(e) {
            return false;
        }
        self.asked = menu_chord_question(draft, v);
        self.asked.is_some()
    }

    /// Under `e`'s row, when it is the row with its question open: the
    /// question, holders named as in `base`, with Clear and Cancel.
    pub(super) fn question_under(
        &mut self,
        ui: &mut Ui,
        e: &Entry,
        base: &Settings,
        chrome: &ChromeColors,
    ) {
        let Some(q) = self.question.as_ref().filter(|_| is_menu_keys(e)) else {
            return;
        };
        let text = question_text(q, base);
        ui.add_space(4.0);
        ui.horizontal_top(|ui| {
            ui.add_space(DOT_W + DOT_GAP);
            if let Some(yes) = ui
                .vertical(|ui| question_line(ui, &text, CLEAR, chrome))
                .inner
            {
                self.answer = Some(yes);
            }
        });
    }

    /// Carries out what the user did on the row: a tick that asks opens its
    /// question; Clear sets the modifiers and frees the chords they take;
    /// Cancel closes the question. Whether the draft changed.
    pub(super) fn carry_out(self, d: &mut SettingsDialog) -> bool {
        if let Some(q) = self.asked {
            d.ask(q);
            return false;
        }
        let Some(yes) = self.answer else {
            return false;
        };
        match d.take_question() {
            Some(ShortcutQuestion::ClearMenuChords { modifiers, .. }) if yes => {
                clear_menu_chords(&mut d.draft, &modifiers);
                true
            }
            _ => false,
        }
    }
}
