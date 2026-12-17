//! What a recorded press does to a shortcut row, for every owner: the one
//! path the Shortcuts page's rows and a profile's Shortcut row both take. A
//! page says how it gives its row a chord ([`Give`]); the rest (the open
//! question closing, recording ending, a free chord given, a held one asked
//! about, a refused one said) is the same for both.

use witty_config::{Chord, ChordCheck, ShortcutOwner, check_chord};

use super::UNNAMED;
use crate::app::settings_dialog::SettingsDialog;
use crate::settings_dialog::recorder::RecordPress;
use crate::settings_dialog::shortcuts::ShortcutQuestion;

/// How a page gives its row `chord` (`None`: unbound) and frees `holders`'
/// chords, in one draft change. Whether the draft changed.
pub(in crate::app::settings_dialog) type Give<'a> =
    &'a mut dyn FnMut(&mut SettingsDialog, Option<&Chord>, &[ShortcutOwner]) -> bool;

/// Carries out the press `press` recorded for `owner`'s row: a chord is
/// offered to the row, plain Backspace unbinds it, plain Escape ends
/// recording with no change, and a key no chord names says so under the row
/// and keeps recording. A chord is taken as the loader would take it from
/// the draft's candidate: free, it is the row's and recording ends; held by
/// another, recording ends and the row asks Replace; refused, the row says
/// the loader's reason and keeps recording. An open question closes first.
/// Whether the draft changed.
pub(in crate::app::settings_dialog) fn on_press(
    d: &mut SettingsDialog,
    owner: ShortcutOwner,
    press: RecordPress,
    give: Give<'_>,
) -> bool {
    match press {
        RecordPress::Chord(chord) => offer(d, owner, chord, give),
        RecordPress::Clear => {
            d.take_question();
            d.recorder.cancel();
            give(d, None, &[])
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

/// Offers `owner`'s row `chord`, as [`on_press`] says.
fn offer(d: &mut SettingsDialog, owner: ShortcutOwner, chord: Chord, give: Give<'_>) -> bool {
    d.take_question();
    match check_chord(&d.draft.candidate(), owner, &chord) {
        ChordCheck::Free => {
            d.recorder.cancel();
            give(d, Some(&chord), &[])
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

/// Replace, on the question `q`: its owner gets its chord, and whatever
/// holds the chord in the draft now gives it up, in one change. Asked again
/// of the candidate, since a reload may have moved the chord since. Whether
/// the draft changed.
pub(in crate::app::settings_dialog) fn replace(
    d: &mut SettingsDialog,
    q: &ShortcutQuestion,
    give: Give<'_>,
) -> bool {
    let ShortcutQuestion::Replace { owner, chord, .. } = q else {
        return false;
    };
    let holder = match check_chord(&d.draft.candidate(), *owner, chord) {
        ChordCheck::Free => None,
        ChordCheck::Taken(holder) => Some(holder),
        // Refused now (a reload's `[menus]`): nothing to give.
        _ => return false,
    };
    give(d, Some(chord), holder.as_slice())
}
