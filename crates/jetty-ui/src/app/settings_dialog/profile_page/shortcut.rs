//! A profile's Shortcut row: plan 4's [`chord_button`] with the owner
//! [`ShortcutOwner::Profile`], recording as the Shortcuts page's rows do. A
//! free chord is the profile's (spelled as the file spells it), plain
//! Backspace makes it Automatic, and plain Escape ends the recording only.
//! A chord an action or another profile holds asks under the row, Replace
//! or Cancel; Replace asks the candidate again, then gives the chord here
//! and frees the holder (an action is left with none, a profile made
//! Automatic) in one draft change, so the draft never holds a clash. A
//! chord the loader refuses says why under the row and keeps recording.
//!
//! The question, a refusal or nothing take one space under the row, so
//! nothing moves on a key press: the taller of the message area under the
//! other fields and the longest question the row can ask (the chord with
//! the longest text, held by the owner with the longest name), laid out by
//! the same [`question_line`] in an unseen `Ui` at the row's width.

use std::sync::OnceLock;

use egui::{Align, Layout, Rect, Ui, UiBuilder, vec2};
use jetty_config::{
    Action, Chord, ChordCheck, Settings, ShortcutOwner, check_chord, chord_spelling,
};

use super::super::SettingsDialog;
use super::super::editors::{field_message, message_h};
use super::super::page::{DOT_W, ROW_PAD};
use super::super::recorder::{ChordRecorder, REPLACE, UNNAMED, chord_button, question_line};
use super::did::Did;
use super::rows::{line, row};
use super::{Page, SHORTCUT_HINT};
use crate::chrome::ChromeColors;
use crate::settings_dialog::profiles::shortcut_texts;
use crate::settings_dialog::recorder::RecordPress;
use crate::settings_dialog::shortcuts::{ShortcutQuestion, owner_name, question_text};

/// What the Shortcut row of one profile draws, read before the page is.
pub(super) struct ShortcutRow {
    /// The profile's owner: its place in the list.
    owner: ShortcutOwner,
    /// What the chord button shows ([`shortcut_texts`]).
    text: String,
    /// The open question, when it is this row's.
    asked: Option<String>,
    /// Why the last press could not be the profile's, while it records.
    refusal: Option<String>,
    /// The longest question the row can ask, which sizes the space under
    /// it.
    longest: String,
}

impl ShortcutRow {
    /// The row of the profile at `i` of `candidate`, the dialog's candidate
    /// settings, as `d` has it now. An open question asked of an older
    /// draft closes here.
    pub(super) fn of(d: &mut SettingsDialog, i: usize, candidate: &Settings) -> Self {
        let owner = ShortcutOwner::Profile(i);
        let text = shortcut_texts(candidate)
            .into_iter()
            .nth(i)
            .unwrap_or_default();
        let asked = d
            .open_question()
            .filter(|q| matches!(q, ShortcutQuestion::Replace { owner: o, .. } if *o == owner))
            .map(|q| question_text(q, candidate));
        let refusal = d
            .recorder
            .refusal()
            .filter(|_| d.recorder.recording() == Some(owner))
            .map(str::to_owned);
        Self {
            owner,
            text,
            asked,
            refusal,
            longest: longest_question(candidate, i),
        }
    }
}

impl Page<'_> {
    /// The Shortcut row: the changed dot, the label with its hint, the
    /// chord button, then the space under it with the refusal or the
    /// question in it. Records a recording started, and the question's
    /// answer, in `did`.
    pub(super) fn shortcut(
        &self,
        ui: &mut Ui,
        recorder: &mut ChordRecorder,
        sc: &ShortcutRow,
        did: &mut Did,
    ) {
        let dot = self.dot(|w| w.shortcut != self.p.shortcut);
        row(
            ui,
            "Shortcut",
            Some(SHORTCUT_HINT),
            dot,
            self.chrome,
            |ui| {
                line(ui, |ui| {
                    if chord_button(ui, recorder, sc.owner, &sc.text, true).clicked() {
                        did.started = true;
                    }
                });
            },
        );
        did.answer = under(ui, sc, self.chrome).or(did.answer);
    }
}

/// The space under the Shortcut row, in line with its label, as tall
/// whether it holds the refusal, the question or nothing; then the space
/// below the row. The question's answer (Replace: `true`).
fn under(ui: &mut Ui, sc: &ShortcutRow, chrome: &ChromeColors) -> Option<bool> {
    let answer = ui
        .horizontal_top(|ui| {
            ui.add_space(DOT_W + 6.0);
            let size = vec2(ui.available_width(), 0.0);
            let size = vec2(size.x, reserved_h(ui, size.x, &sc.longest, chrome));
            ui.allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
                ui.set_min_size(size);
                if let Some(why) = &sc.refusal {
                    field_message(ui, Some(why), chrome);
                    None
                } else if let Some(q) = &sc.asked {
                    question_line(ui, q, REPLACE, chrome)
                } else {
                    None
                }
            })
            .inner
        })
        .inner;
    ui.add_space(ROW_PAD);
    answer
}

/// The height the space under the row keeps, `width` wide: the message
/// area's, or the `longest` question's as [`question_line`] lays it out
/// (in a `Ui` that draws nothing and takes no space), whichever is taller.
fn reserved_h(ui: &mut Ui, width: f32, longest: &str, chrome: &ChromeColors) -> f32 {
    let at = Rect::from_min_size(ui.cursor().min, vec2(width, f32::MAX / 4.0));
    let mut unseen = ui.new_child(
        UiBuilder::new()
            .id_salt("jetty-profile-shortcut-space")
            .max_rect(at)
            .layout(Layout::top_down(Align::Min))
            .invisible(),
    );
    question_line(&mut unseen, longest, REPLACE, chrome);
    unseen.min_rect().height().max(message_h(ui))
}

/// The longest question the row of the profile at `i` can ask in
/// `candidate`: the chord with the longest text, held by whichever owner
/// has the longest name (an action's palette name, or another profile's
/// `New Tab: <name>`), by characters.
fn longest_question(candidate: &Settings, i: usize) -> String {
    let action = ShortcutOwner::Action(longest_named_action());
    let taken = (0..candidate.profiles.len())
        .filter(|&j| j != i)
        .map(ShortcutOwner::Profile)
        .chain([action])
        .max_by_key(|&o| owner_name(o, candidate).chars().count())
        .unwrap_or(action);
    let q = ShortcutQuestion::Replace {
        owner: ShortcutOwner::Profile(i),
        chord: longest_chord(),
        taken,
    };
    question_text(&q, candidate)
}

/// The action with the longest palette name, by characters; found once.
fn longest_named_action() -> Action {
    static LONGEST: OnceLock<Action> = OnceLock::new();
    *LONGEST.get_or_init(|| {
        let s = Settings::default();
        Action::ALL
            .iter()
            .copied()
            .max_by_key(|&a| owner_name(ShortcutOwner::Action(a), &s).chars().count())
            .unwrap_or(Action::NewTab)
    })
}

/// The chord with the longest text: every modifier, and the key with the
/// longest name (`Ctrl+Alt+Shift+Backspace`).
fn longest_chord() -> Chord {
    let mut c = Chord::default();
    c.ctrl = true;
    c.alt = true;
    c.shift = true;
    "backspace".clone_into(&mut c.key);
    c
}

/// Carries out the press `press` recorded for the profile at `i`: a chord
/// is offered to it ([`offer`]), plain Backspace makes it Automatic, plain
/// Escape ends recording with no change, and a key no chord names says so
/// under the row and keeps recording. Whether the draft changed.
pub(in crate::app::settings_dialog) fn on_press(
    d: &mut SettingsDialog,
    i: usize,
    press: RecordPress,
) -> bool {
    match press {
        RecordPress::Chord(chord) => offer(d, i, chord),
        RecordPress::Clear => {
            d.take_question();
            d.recorder.cancel();
            give(d, i, None, &[])
        }
        RecordPress::Cancel => {
            d.recorder.cancel();
            false
        }
        RecordPress::Unnamed => {
            d.recorder.refuse(UNNAMED.to_owned());
            false
        }
    }
}

/// Gives the profile at `i` `chord` as the loader would take it from the
/// draft's candidate: free, it is the profile's and recording ends; held
/// by another, recording ends and the row asks Replace; refused, the row
/// says the loader's reason and keeps recording. An open question closes
/// first. Whether the draft changed.
fn offer(d: &mut SettingsDialog, i: usize, chord: Chord) -> bool {
    d.take_question();
    let owner = ShortcutOwner::Profile(i);
    match check_chord(&d.draft.candidate(), owner, &chord) {
        ChordCheck::Free => {
            d.recorder.cancel();
            give(d, i, Some(&chord), &[])
        }
        ChordCheck::Taken(taken) => {
            d.recorder.cancel();
            d.ask(ShortcutQuestion::Replace {
                owner,
                chord,
                taken,
            });
            false
        }
        ChordCheck::Refused(why) => {
            d.recorder.refuse(why);
            false
        }
        // `ChordCheck` is `#[non_exhaustive]`: an answer added later
        // changes nothing until the row knows it.
        _ => false,
    }
}

/// Gives the profile at `i` `chord` (`None`: Automatic) and frees
/// `holders`' chords, in one draft change. Whether the draft changed.
fn give(
    d: &mut SettingsDialog,
    i: usize,
    chord: Option<&Chord>,
    holders: &[ShortcutOwner],
) -> bool {
    let profiles = d.draft.profiles();
    let (Some(id), Some(p)) = (profiles.id_at(i), profiles.list().get(i)) else {
        return false;
    };
    let mut p = p.clone();
    p.shortcut = chord.map(chord_spelling);
    d.draft.set_profile_freeing(id, p, holders)
}

/// What the user did on the row in a frame, once the page is drawn: a
/// recording started closes the open question; an answer closes it, and
/// Replace carries it out. Whether the draft changed.
pub(super) fn carry_out(d: &mut SettingsDialog, did: &Did) -> bool {
    if did.started {
        d.take_question();
    }
    let Some(yes) = did.answer else {
        return false;
    };
    let q = d.take_question();
    yes && q.is_some_and(|q| replace(d, &q))
}

/// Replace, on the question `q`: its profile gets the chord, and whatever
/// holds it in the draft now gives it up, in one change. Asked again of the
/// candidate, since a reload may have moved the chord since. Whether the
/// draft changed.
fn replace(d: &mut SettingsDialog, q: &ShortcutQuestion) -> bool {
    let ShortcutQuestion::Replace {
        owner: owner @ ShortcutOwner::Profile(i),
        chord,
        ..
    } = q
    else {
        return false;
    };
    let holder = match check_chord(&d.draft.candidate(), *owner, chord) {
        ChordCheck::Free => None,
        ChordCheck::Taken(holder) => Some(holder),
        // Refused now (a reload's `[menus]`): nothing to give.
        _ => return false,
    };
    give(d, *i, Some(chord), holder.as_slice())
}
