//! The Shortcuts page, drawn by hand from [`Action::ALL`] and the menus: a
//! filter field, then per menu a heading and a row per action (the changed dot,
//! its palette name, its chord button and ↺, any note under it), then the
//! profiles' shortcuts, greyed and not editable. While `[keys]`, `[[profiles]]`
//! or `[menus]` has an error in the file, a line above the rows says so beside
//! an Open config.toml button, and the rows are disabled: nothing records and
//! no ↺ shows.
//!
//! A click on a chord records the next press ([`super::recorder`]): a free
//! chord is the row's, a chord another holds asks first under the row
//! (Replace gives it to the row and leaves the holder without it), and one
//! the loader refuses says why under the row and keeps recording. The
//! draft never holds a clash.

use egui::{Align, Button, Label, Layout, RichText, ScrollArea, TextEdit, Ui, vec2};
use witty_config::{Action, Category, Chord, Settings, ShortcutOwner, default_bindings};

use super::SettingsDialog;
use super::page::{PaneOutcome, SCROLL_GUTTER, SMALL_PT, page_title};
use super::prompt::read_only_notice;
use super::recorder::offer;
use super::recorder::{REPLACE, chord_button, question_line};
use super::row_look::{DOT_GAP, DOT_W, ROW_GAP, changed_dot, label_column, under_label};
use crate::chords::chord_text;
use crate::chrome::ChromeColors;
use crate::hover::Hover as _;
use crate::settings_dialog::draft::NoteRow;
use crate::settings_dialog::locked::LockedBy;
use crate::settings_dialog::recorder::RecordPress;
use crate::settings_dialog::shortcuts::{
    ShortcutQuestion, action_groups, default_chord, filter_matches, owner_name, position,
    question_text,
};
use crate::settings_dialog::snapshot::DraftSnapshot;
use crate::settings_state::SettingsFileError;

/// The space above and below each shortcut row, in points.
const ROW_PAD: f32 = 5.0;
/// The space above each group's heading, in points.
const GROUP_GAP: f32 = 14.0;
/// The widest a row's chord column gets, in points.
const CHORD_W: f32 = 200.0;
/// The space between a row's chord and ↺, in points.
const RESET_GAP: f32 = 6.0;
/// The reset button's text (Inter has the glyph).
const RESET: &str = "↺";
/// The profiles' group title.
const PROFILES: &str = "Profiles";
/// What a profile's row says: its shortcut is not edited here.
const SET_ON_PROFILES: &str = "set on the Profiles page";

/// The Shortcuts page: its title, the read-only line (with errors in `[keys]`,
/// `[[profiles]]` or `[menus]`) and the filter field, then the rows, scrolling
/// under them. What the user did.
pub(super) fn shortcuts_page(
    ui: &mut Ui,
    d: &mut SettingsDialog,
    errors: &[SettingsFileError],
    chrome: &ChromeColors,
) -> PaneOutcome {
    let mut out = PaneOutcome::default();
    page_title(ui, Category::Shortcuts, chrome);
    let read_only = LockedBy::of(errors).map(LockedBy::read_only_line);
    // A question asked before the draft changed, or before the page became
    // read-only, has lost its basis.
    if d.open_question().is_some() && read_only.is_some() {
        d.take_question();
    }
    if let Some(line) = read_only {
        out.open_config = read_only_notice(ui, line, chrome);
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(DOT_W + DOT_GAP);
        ui.add(
            TextEdit::singleline(&mut d.shortcut_filter)
                .id_salt("witty-settings-shortcut-filter")
                .hint_text("Filter shortcuts")
                .desired_width(f32::INFINITY),
        );
    });
    ui.add_space(4.0);
    let salt = ("witty-settings-pane", Category::Shortcuts, false);
    ScrollArea::vertical()
        .id_salt(salt)
        .auto_shrink(false)
        .show(ui, |ui| {
            // Clear of the scroll bar.
            ui.set_max_width((ui.available_width() - SCROLL_GUTTER).max(0.0));
            ui.add_enabled_ui(read_only.is_none(), |ui| {
                out.changed = rows(ui, d, read_only.is_none(), chrome);
            });
        });
    out
}

/// Carries out the press `press` recorded for `owner`'s row
/// ([`offer::on_press`]), giving an action its chord in the draft. Only an
/// action's row is edited here (a profile's shortcut is the Profiles
/// page's): a chord or Backspace for a profile's ends recording, and
/// changes nothing. Whether the draft changed.
pub(super) fn on_press(d: &mut SettingsDialog, owner: ShortcutOwner, press: RecordPress) -> bool {
    let ShortcutOwner::Action(a) = owner else {
        if matches!(press, RecordPress::Chord(_) | RecordPress::Clear) {
            d.take_question();
            d.recorder.cancel();
            return false;
        }
        return offer::on_press(d, owner, press, &mut |_, _, _| false);
    };
    offer::on_press(d, owner, press, &mut give_action(a))
}

/// Replace, on the question `q`, for an action's row.
fn replace(d: &mut SettingsDialog, q: &ShortcutQuestion) -> bool {
    let ShortcutQuestion::Replace {
        owner: ShortcutOwner::Action(a),
        ..
    } = q
    else {
        return false;
    };
    offer::replace(d, q, &mut give_action(*a))
}

/// How the Shortcuts page gives the action `a` a chord and frees its
/// holders.
fn give_action(
    a: Action,
) -> impl FnMut(&mut SettingsDialog, Option<&Chord>, &[ShortcutOwner]) -> bool {
    move |d, chord, holders| {
        d.draft.set_shortcut_freeing(a, chord.cloned(), holders);
        true
    }
}

/// The groups' rows the filter shows, then the profiles'; `No shortcuts
/// match.` when it shows none. `editable`: the chords record and ↺ shows.
/// Whether the draft changed.
fn rows(ui: &mut Ui, d: &mut SettingsDialog, editable: bool, chrome: &ChromeColors) -> bool {
    let snapshot = d.snapshot();
    let SettingsDialog {
        draft,
        recorder,
        question,
        shortcut_filter,
        ..
    } = d;
    let base = draft.base();
    let shortcuts = draft.shortcuts();
    let chords = shortcuts.chords(base);
    let defaults = default_bindings();
    let slot = reset_w(ui);
    let query = shortcut_filter.as_str();
    let mut any = false;
    let mut did = RowsDid::default();
    for g in action_groups() {
        let shown = shown_actions(&g.actions, &chords, base, query);
        if shown.is_empty() {
            continue;
        }
        any = true;
        heading(ui, g.title, chrome);
        for &(a, ref name, chord, ref text) in &shown {
            let owner = ShortcutOwner::Action(a);
            let default = defaults.iter().find(|(_, x)| *x == a).map(|(c, _)| c);
            let row = Row {
                name,
                changed: shortcuts.is_changed(a),
                note: draft.note(NoteRow::Action(a)),
                greyed: false,
            };
            let asked = question
                .as_ref()
                .filter(|q| matches!(q, ShortcutQuestion::Replace { owner: o, .. } if *o == owner));
            let refusal = recorder
                .refusal()
                .filter(|_| recorder.recording() == Some(owner))
                .map(str::to_owned);
            let chord_column = |ui: &mut Ui| {
                if reset_slot(ui, slot, editable && chord != default) {
                    did.reset = Some(a);
                }
                if chord_button(ui, recorder, owner, text, editable).clicked() {
                    did.started = true;
                }
            };
            let has_line = refusal.is_some() || asked.is_some();
            let under = |ui: &mut Ui| {
                if let Some(why) = &refusal {
                    let colour = chrome.error_text;
                    ui.add(Label::new(RichText::new(why).size(SMALL_PT).color(colour)).wrap());
                } else if let Some(q) = asked {
                    let text = question_text(q, base);
                    did.answer = question_line(ui, &text, REPLACE, chrome).or(did.answer);
                }
            };
            shortcut_row(ui, &row, chrome, chord_column, has_line.then_some(under));
        }
    }
    any |= profile_rows(ui, &snapshot, query, slot, chrome);
    if !any {
        ui.add_space(GROUP_GAP);
        ui.horizontal(|ui| {
            ui.add_space(DOT_W + DOT_GAP);
            ui.label(RichText::new("No shortcuts match.").color(chrome.dim));
        });
    }
    carry_out(d, &did)
}

/// What the user did on the action rows in a frame, carried out once they
/// are drawn ([`carry_out`]).
#[derive(Default)]
struct RowsDid {
    /// ↺ on this action's row.
    reset: Option<Action>,
    /// The open question's answer (Replace: `true`).
    answer: Option<bool>,
    /// A recording started.
    started: bool,
}

/// The rows of `actions` the filter `query` shows, each with its name, its
/// chord in the draft (`chords`, in [`Action::ALL`] order, over `base`)
/// and the chord's text.
fn shown_actions<'c>(
    actions: &[Action],
    chords: &'c [Option<Chord>],
    base: &Settings,
    query: &str,
) -> Vec<(Action, String, Option<&'c Chord>, String)> {
    actions
        .iter()
        .filter_map(|&a| {
            let chord = position(a)
                .and_then(|i| chords.get(i))
                .and_then(Option::as_ref);
            let text = chord.map_or_else(|| "None".to_owned(), chord_text);
            let name = owner_name(ShortcutOwner::Action(a), base);
            filter_matches(query, &name, chord, &text).then_some((a, name, chord, text))
        })
        .collect()
}

/// Carries out `did`: a recording started closes the open question; ↺
/// offers the action its default; an answer closes the question, and
/// Replace carries it out. Whether the draft changed.
fn carry_out(d: &mut SettingsDialog, did: &RowsDid) -> bool {
    if did.started {
        d.take_question();
    }
    if let Some(a) = did.reset {
        let press = default_chord(a).map_or(RecordPress::Clear, RecordPress::Chord);
        on_press(d, ShortcutOwner::Action(a), press)
    } else if let Some(yes) = did.answer {
        let q = d.take_question();
        yes && q.is_some_and(|q| replace(d, &q))
    } else {
        false
    }
}

/// The width of the ↺ button at `ui`'s font: its glyph and the button's
/// padding. Each row keeps a slot this wide, shown or not.
fn reset_w(ui: &Ui) -> f32 {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let glyph = ui
        .painter()
        .layout_no_wrap(RESET.to_owned(), font, egui::Color32::PLACEHOLDER)
        .size()
        .x;
    glyph + 2.0 * ui.spacing().button_padding.x
}

/// The slot `width` wide at a row's right ([`reset_w`]) that holds ↺
/// (`Reset to default` on hover) when `shown`; kept empty otherwise, so the
/// chord never moves. Whether ↺ was clicked.
fn reset_slot(ui: &mut Ui, width: f32, shown: bool) -> bool {
    let size = vec2(width, ui.spacing().interact_size.y);
    let clicked = ui
        .allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
            ui.set_min_size(size);
            shown
                && ui
                    .add(Button::new(RESET))
                    .hover_text("Reset to default")
                    .clicked()
        })
        .inner;
    ui.add_space(RESET_GAP);
    clicked
}

/// The Profiles group: each profile of `snapshot` the filter shows, with
/// its shortcut ([`DraftSnapshot::shortcuts`]: its own, or the one its place
/// gives it), greyed, its chord left of an empty ↺ slot `slot` wide. Whether
/// it drew any.
fn profile_rows(
    ui: &mut Ui,
    snapshot: &DraftSnapshot,
    query: &str,
    slot: f32,
    chrome: &ChromeColors,
) -> bool {
    // Each profile's name and what its row shows. A profile list that does
    // not resolve has an error the page shows; its own shortcuts still read.
    let shown: Vec<(&str, &str)> = snapshot
        .candidate
        .profiles
        .iter()
        .zip(&snapshot.shortcuts)
        .filter_map(|(p, (chord, text))| {
            filter_matches(query, &p.name, chord.as_ref(), text)
                .then_some((p.name.as_str(), text.as_str()))
        })
        .collect();
    if shown.is_empty() {
        return false;
    }
    heading(ui, PROFILES, chrome);
    for &(name, text) in &shown {
        let row = Row {
            name,
            changed: false,
            note: Some(SET_ON_PROFILES),
            greyed: true,
        };
        let chord_column = |ui: &mut Ui| {
            reset_slot(ui, slot, false);
            ui.label(RichText::new(text).color(chrome.dim));
        };
        shortcut_row(ui, &row, chrome, chord_column, None::<fn(&mut Ui)>);
    }
    true
}

/// A group's heading, in line with the rows' names.
fn heading(ui: &mut Ui, title: &str, chrome: &ChromeColors) {
    ui.add_space(GROUP_GAP);
    ui.horizontal(|ui| {
        ui.add_space(DOT_W + DOT_GAP);
        ui.label(RichText::new(title).size(SMALL_PT).color(chrome.dim));
    });
}

/// What one row shows left of its chord.
struct Row<'a> {
    /// The action's palette name, or the profile's name.
    name: &'a str,
    /// Whether the draft changes it from the file (the dot).
    changed: bool,
    /// The line under the name: a reload's note, or a profile's
    /// `set on the Profiles page`.
    note: Option<&'a str>,
    /// A profile's row: dim, and its line under the name is too.
    greyed: bool,
}

/// One row: the changed dot, the name with the note under it, and at the
/// right the chord column, drawn by `chord` right to left in a strip as
/// tall as a control, so nothing moves when a control takes a label's
/// place; then any `under`, a line under the whole row (a refusal or a
/// question), which moves only the rows below it.
fn shortcut_row(
    ui: &mut Ui,
    row: &Row<'_>,
    chrome: &ChromeColors,
    chord: impl FnOnce(&mut Ui),
    under: Option<impl FnOnce(&mut Ui)>,
) {
    let width = ui.available_width();
    let chord_w = CHORD_W.min(width * 0.4);
    let name_w = (width - chord_w - ROW_GAP - DOT_W - DOT_GAP).max(0.0);
    let line = ui.text_style_height(&egui::TextStyle::Body);
    let name_colour = if row.greyed {
        chrome.dim
    } else {
        chrome.strong
    };
    ui.add_space(ROW_PAD);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = DOT_GAP;
        changed_dot(ui, line, row.changed, chrome);
        label_column(ui, name_w, |ui| {
            ui.label(RichText::new(row.name).color(name_colour));
            if let Some(note) = row.note {
                let colour = if row.greyed {
                    chrome.dim
                } else {
                    chrome.error_text
                };
                ui.add(Label::new(RichText::new(note).size(SMALL_PT).color(colour)).wrap());
            }
        });
        let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            chord(ui);
        });
    });
    if let Some(under) = under {
        ui.add_space(4.0);
        under_label(ui, |ui| ui.vertical(under));
    }
    ui.add_space(ROW_PAD);
}
