//! A profile's Shortcut row: a [`chord_button`] with the owner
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
//! nothing moves on a key press: the tallest of the message area under the
//! other fields and every question the row can ask (the chord with the
//! longest text, held by each action and each other profile), each laid out
//! by the same [`question_line`] in an unseen `Ui` at the row's width. The
//! height is kept in egui's memory for the other profiles' names, the
//! profile's place, the width and the font, so the questions are laid out
//! again only when one of them changes or new fonts arrive.

use std::hash::{DefaultHasher, Hash, Hasher};

use egui::{Align, Id, Layout, Rect, TextStyle, Ui, UiBuilder, vec2};
use witty_config::{Action, Chord, Settings, ShortcutOwner, chord_spelling};

use super::super::SettingsDialog;
use super::super::editors::{field_message, message_h};
use super::super::page::ROW_PAD;
use super::super::recorder::offer;
use super::super::recorder::{ChordRecorder, REPLACE, chord_button, question_line};
use super::super::row_look::under_label;
use super::did::Did;
use super::rows::{line, row};
use super::{Page, SHORTCUT_HINT};
use crate::chrome::ChromeColors;
use crate::galley_cache::measured_once;
use crate::settings_dialog::recorder::RecordPress;
use crate::settings_dialog::shortcuts::{ShortcutQuestion, question_text};
use crate::settings_dialog::snapshot::DraftSnapshot;

/// What the Shortcut row of one profile draws, read before the page is.
pub(super) struct ShortcutRow<'a> {
    /// The profile's owner: its place in the list.
    owner: ShortcutOwner,
    /// What the chord button shows ([`DraftSnapshot::shortcuts`]).
    text: &'a str,
    /// The open question, when it is this row's.
    asked: Option<String>,
    /// Why the last press could not be the profile's, while it records.
    refusal: Option<String>,
    /// The settings the questions are asked of: the dialog's candidate.
    candidate: &'a Settings,
}

impl<'a> ShortcutRow<'a> {
    /// The row of the profile at `i` of `snapshot`, the snapshot of `d`'s
    /// draft as it is now. An open question asked of an older draft closes
    /// here.
    pub(super) fn of(d: &mut SettingsDialog, i: usize, snapshot: &'a DraftSnapshot) -> Self {
        let owner = ShortcutOwner::Profile(i);
        let candidate = &snapshot.candidate;
        let text = snapshot.shortcuts.get(i).map_or("", |(_, t)| t.as_str());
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
            candidate,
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
        sc: &ShortcutRow<'_>,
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
                    if chord_button(ui, recorder, sc.owner, sc.text, true).clicked() {
                        did.started = true;
                    }
                });
            },
        );
        did.answer = under(ui, sc, self.chrome);
    }
}

/// The space under the Shortcut row, in line with its label, as tall
/// whether it holds the refusal, the question or nothing; then the space
/// below the row. The question's answer (Replace: `true`).
fn under(ui: &mut Ui, sc: &ShortcutRow<'_>, chrome: &ChromeColors) -> Option<bool> {
    let answer = under_label(ui, |ui| {
        let size = vec2(ui.available_width(), 0.0);
        let size = vec2(size.x, reserved_h(ui, size.x, sc, chrome));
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
    });
    ui.add_space(ROW_PAD);
    answer
}

/// What the space's height is kept for: a hash of the other profiles'
/// names (the actions' never change), the profile's place, and the width,
/// body font height and pixels per point (as bits).
type SpaceKey = (u64, usize, u32, u32, u32);

/// The height the space under `sc`'s row keeps, `width` wide: the message
/// area's, or the tallest question the row can ask ([`questions`]) as
/// [`question_line`] lays it out (in a `Ui` that draws nothing and takes no
/// space), whichever is taller. Measured once for its [`SpaceKey`]
/// ([`measured_once`]).
///
/// The width is in the key as it is, so a dialog that narrows as its window
/// is resized measures again each frame (about 1 ms, in a release build). A
/// rounded width would not help, for a drag changes it by about a point a
/// frame, and rounded up it could keep too little: the row would then move on
/// a key press.
fn reserved_h(ui: &mut Ui, width: f32, sc: &ShortcutRow<'_>, chrome: &ChromeColors) -> f32 {
    let ShortcutOwner::Profile(i) = sc.owner else {
        return message_h(ui);
    };
    let mut names = DefaultHasher::new();
    for (j, p) in sc.candidate.profiles.iter().enumerate() {
        if j != i {
            p.name.hash(&mut names);
        }
    }
    let key: SpaceKey = (
        names.finish(),
        i,
        width.to_bits(),
        ui.text_style_height(&TextStyle::Body).to_bits(),
        ui.ctx().pixels_per_point().to_bits(),
    );
    let id = Id::unique("witty-profile-shortcut-space");
    let ctx = ui.ctx().clone();
    measured_once(&ctx, id, key, || {
        let at = Rect::from_min_size(ui.cursor().min, vec2(width, f32::MAX / 4.0));
        let mut h = message_h(ui);
        for (n, q) in questions(sc.candidate, i).enumerate() {
            let mut unseen = ui.new_child(
                UiBuilder::new()
                    .id_salt(("witty-profile-shortcut-space", n))
                    .max_rect(at)
                    .layout(Layout::top_down(Align::Min))
                    .invisible(),
            );
            question_line(&mut unseen, &q, REPLACE, chrome);
            h = h.max(unseen.min_rect().height());
        }
        h
    })
}

/// Every question the row of the profile at `i` can ask in `candidate`,
/// each with the chord with the longest text: held by each action, then by
/// each other profile.
fn questions(candidate: &Settings, i: usize) -> impl Iterator<Item = String> + '_ {
    let actions = Action::ALL.iter().map(|&a| ShortcutOwner::Action(a));
    let profiles = (0..candidate.profiles.len())
        .filter(move |&j| j != i)
        .map(ShortcutOwner::Profile);
    actions.chain(profiles).map(move |taken| {
        let q = ShortcutQuestion::Replace {
            owner: ShortcutOwner::Profile(i),
            chord: longest_chord(),
            taken,
        };
        question_text(&q, candidate)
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

/// Carries out the press `press` recorded for the profile at `i`
/// ([`offer::on_press`]): plain Backspace makes it Automatic. Whether the
/// draft changed.
pub(in crate::app::settings_dialog) fn on_press(
    d: &mut SettingsDialog,
    i: usize,
    press: RecordPress,
) -> bool {
    let owner = ShortcutOwner::Profile(i);
    offer::on_press(d, owner, press, &mut |d, chord, holders| {
        give(d, i, chord, holders)
    })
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

/// Replace, on the question `q`, for a profile's row ([`offer::replace`]).
fn replace(d: &mut SettingsDialog, q: &ShortcutQuestion) -> bool {
    let ShortcutQuestion::Replace {
        owner: ShortcutOwner::Profile(i),
        ..
    } = q
    else {
        return false;
    };
    let i = *i;
    offer::replace(d, q, &mut |d, chord, holders| give(d, i, chord, holders))
}
