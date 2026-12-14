//! The Shortcuts page, drawn by hand from [`Action::ALL`] and the menus:
//! a filter field, then per menu a heading and a row per action (the
//! changed dot, its palette name, its chord button and ↺, any note under
//! it), then the profiles' shortcuts, greyed and not editable. While
//! `[keys]` or `[[profiles]]` has an error in the file, a line above the
//! rows says so beside an Open config.toml button, and the rows are
//! disabled: nothing records and no ↺ shows.
//!
//! A click on a chord records the next press ([`super::recorder`]): a free
//! chord is the row's, a chord another holds asks first under the row
//! (Replace gives it to the row and leaves the holder without it), and one
//! the loader refuses says why under the row and keeps recording. The
//! draft never holds a clash.

use egui::{Align, Button, Label, Layout, RichText, ScrollArea, Sense, TextEdit, Ui, vec2};
use jetty_config::{
    Action, Category, Chord, ChordCheck, Settings, ShortcutOwner, check_chord, default_bindings,
    parse_chord, profile_bindings,
};

use super::SettingsDialog;
use super::page::{DOT_R, DOT_W, PaneOutcome, SMALL_PT, page_title};
use super::prompt::{error_colour, line_with_buttons};
use super::recorder::{chord_button, question_line};
use crate::chords::chord_text;
use crate::chrome::ChromeColors;
use crate::settings_dialog::draft::NoteRow;
use crate::settings_dialog::recorder::RecordPress;
use crate::settings_dialog::shortcuts::{
    ShortcutQuestion, action_groups, default_chord, filter_matches, owner_name, position,
    question_text,
};
use crate::settings_state::{SettingsFileError, has_error_in};

/// The space above and below each shortcut row, in points.
const ROW_PAD: f32 = 5.0;
/// The space above each group's heading, in points.
const GROUP_GAP: f32 = 14.0;
/// The widest a row's chord column gets, in points.
const CHORD_W: f32 = 200.0;
/// The space between a row's name and its chord, in points.
const ROW_GAP: f32 = 16.0;
/// The space between a row's chord and ↺, in points.
const RESET_GAP: f32 = 6.0;
/// The reset button's text (Inter has the glyph).
const RESET: &str = "↺";
/// What a row says under it for a key no chord can name.
const UNNAMED: &str = "That key can't be a shortcut.";
/// The clash question's yes.
const REPLACE: &str = "Replace";
/// The profiles' group title.
const PROFILES: &str = "Profiles";
/// What a profile's row says: its shortcut is not edited here.
const SET_ON_PROFILES: &str = "set on the Profiles page";

/// The line above the rows while `errors` has one in `[keys]`, in
/// `[[profiles]]` or in both; `None` while the page is editable.
fn read_only_line(errors: &[SettingsFileError]) -> Option<&'static str> {
    match (
        has_error_in(errors, "keys"),
        has_error_in(errors, "profiles"),
    ) {
        (false, false) => None,
        (true, false) => Some(
            "[keys] has an error in config.toml. Fix it there; this page is read-only until then.",
        ),
        (false, true) => Some(
            "[[profiles]] has an error in config.toml. Fix it there; this page is read-only until then.",
        ),
        (true, true) => Some(
            "[keys] and [[profiles]] have errors in config.toml. Fix them there; this page is read-only until then.",
        ),
    }
}

/// The Shortcuts page: its title, the read-only line (with errors in
/// `[keys]` or `[[profiles]]`) and the filter field, then the rows,
/// scrolling under them. What the user did.
pub(super) fn shortcuts_page(
    ui: &mut Ui,
    d: &mut SettingsDialog,
    errors: &[SettingsFileError],
    chrome: &ChromeColors,
) -> PaneOutcome {
    let mut out = PaneOutcome::default();
    page_title(ui, Category::Shortcuts, chrome);
    let read_only = read_only_line(errors);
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
        ui.add_space(DOT_W + 6.0);
        ui.add(
            TextEdit::singleline(&mut d.shortcut_filter)
                .id_salt("jetty-settings-shortcut-filter")
                .hint_text("Filter shortcuts")
                .desired_width(f32::INFINITY),
        );
    });
    ui.add_space(4.0);
    let salt = ("jetty-settings-pane", Category::Shortcuts, false);
    ScrollArea::vertical()
        .id_salt(salt)
        .auto_shrink(false)
        .show(ui, |ui| {
            // Clear of the scroll bar.
            ui.set_max_width((ui.available_width() - 12.0).max(0.0));
            ui.add_enabled_ui(read_only.is_none(), |ui| {
                out.changed = rows(ui, d, read_only.is_none(), chrome);
            });
        });
    out
}

/// Carries out the press `press` recorded for `owner`'s row: a chord is
/// offered to the row ([`offer`]), plain Backspace unbinds it, plain Escape
/// ends recording with no change, and a key no chord names says so under
/// the row and keeps recording. Whether the draft changed.
pub(super) fn on_press(d: &mut SettingsDialog, owner: ShortcutOwner, press: RecordPress) -> bool {
    match press {
        RecordPress::Chord(chord) => offer(d, owner, Some(chord)),
        RecordPress::Clear => offer(d, owner, None),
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

/// Gives `owner` `chord` (`None`: unbound) as the loader would take it from
/// the draft's candidate: free, it is the row's and recording ends; held by
/// another, recording ends and the row asks Replace; refused, the row says
/// the loader's message and keeps recording. An open question closes
/// first. Only an action's row is edited here (a profile's shortcut is the
/// Profiles page's). Whether the draft changed.
fn offer(d: &mut SettingsDialog, owner: ShortcutOwner, chord: Option<Chord>) -> bool {
    d.take_question();
    let ShortcutOwner::Action(a) = owner else {
        d.recorder.cancel();
        return false;
    };
    let Some(chord) = chord else {
        d.recorder.cancel();
        let base = d.draft.base().clone();
        d.draft.shortcuts_mut().set(&base, a, None);
        return true;
    };
    match check_chord(&d.draft.candidate(), owner, &chord) {
        ChordCheck::Free => {
            d.recorder.cancel();
            let base = d.draft.base().clone();
            d.draft.shortcuts_mut().set(&base, a, Some(chord));
            true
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
        // changes nothing until the page knows it.
        _ => false,
    }
}

/// Replace, on the question `q`: its owner gets its chord, and whatever
/// holds the chord in the draft now gives it up (an action is left
/// unbound, a profile made Automatic), both in one step so the draft never
/// holds a clash. Asked again of the candidate, since a reload may have
/// moved the chord since. Whether the draft changed.
fn replace(d: &mut SettingsDialog, q: &ShortcutQuestion) -> bool {
    let ShortcutQuestion::Replace {
        owner: owner @ ShortcutOwner::Action(a),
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
    let base = d.draft.base().clone();
    let shortcuts = d.draft.shortcuts_mut();
    match holder {
        Some(ShortcutOwner::Action(b)) => shortcuts.set(&base, b, None),
        Some(ShortcutOwner::Profile(i)) => shortcuts.make_automatic(&base, i),
        _ => {}
    }
    shortcuts.set(&base, *a, Some(chord.clone()));
    true
}

/// The read-only line, wrapped, in line with the title, with an Open
/// config.toml button beside it. The button is laid out first, at the
/// right, so the line wraps in the width it leaves at any font size.
/// Whether the button was clicked.
fn read_only_notice(ui: &mut Ui, line: &str, chrome: &ChromeColors) -> bool {
    ui.horizontal_top(|ui| {
        ui.add_space(DOT_W + 6.0);
        let text = RichText::new(line).color(error_colour(chrome.dark));
        line_with_buttons(ui, text, |ui| ui.button("Open config.toml").clicked())
    })
    .inner
}

/// The groups' rows the filter shows, then the profiles'; `No shortcuts
/// match.` when it shows none. `editable`: the chords record and ↺ shows.
/// Whether the draft changed.
fn rows(ui: &mut Ui, d: &mut SettingsDialog, editable: bool, chrome: &ChromeColors) -> bool {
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
                    let colour = error_colour(chrome.dark);
                    ui.add(Label::new(RichText::new(why).size(SMALL_PT).color(colour)).wrap());
                } else if let Some(q) = asked {
                    let text = question_text(q, base);
                    did.answer = question_line(ui, &text, REPLACE, chrome).or(did.answer);
                }
            };
            shortcut_row(ui, &row, chrome, chord_column, has_line.then_some(under));
        }
    }
    let actions: Vec<(Chord, Action)> = Action::ALL
        .iter()
        .zip(chords)
        .filter_map(|(&a, chord)| Some((chord?, a)))
        .collect();
    any |= profile_rows(ui, &draft.candidate(), &actions, query, slot, chrome);
    if !any {
        ui.add_space(GROUP_GAP);
        ui.horizontal(|ui| {
            ui.add_space(DOT_W + 6.0);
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
        offer(d, ShortcutOwner::Action(a), default_chord(a))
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
                    .on_hover_text("Reset to default")
                    .clicked()
        })
        .inner;
    ui.add_space(RESET_GAP);
    clicked
}

/// The Profiles group: each profile of `candidate` the filter shows, with
/// its shortcut (its own, or the one its place gives it beside `actions`),
/// greyed, its chord left of an empty ↺ slot `slot` wide. Whether it drew
/// any.
fn profile_rows(
    ui: &mut Ui,
    candidate: &Settings,
    actions: &[(Chord, Action)],
    query: &str,
    slot: f32,
    chrome: &ChromeColors,
) -> bool {
    // A profile list that does not resolve has an error the page shows;
    // its own shortcuts still read.
    let placed = profile_bindings(&candidate.profiles, actions).unwrap_or_default();
    // Each profile's name and what its row shows.
    let shown: Vec<(&str, String)> = candidate
        .profiles
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let own = p.shortcut.as_ref().map(|s| (s, parse_chord(s).ok()));
            let placed = placed.iter().find(|(_, j)| *j == i).map(|(c, _)| c);
            let (chord, text) = match (own, placed) {
                (Some((_, Some(c))), _) => {
                    let text = chord_text(&c);
                    (Some(c), text)
                }
                // Unreadable: the file's error says so; show it as written.
                (Some((s, None)), _) => (None, s.clone()),
                (None, Some(c)) => (Some(c.clone()), format!("Automatic ({})", chord_text(c))),
                (None, None) => (None, "Automatic (none free)".to_owned()),
            };
            filter_matches(query, &p.name, chord.as_ref(), &text).then_some((p.name.as_str(), text))
        })
        .collect();
    if shown.is_empty() {
        return false;
    }
    heading(ui, PROFILES, chrome);
    for (name, text) in &shown {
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
        ui.add_space(DOT_W + 6.0);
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
    let name_w = (width - chord_w - ROW_GAP - DOT_W - 6.0).max(0.0);
    let line = ui.text_style_height(&egui::TextStyle::Body);
    let name_colour = if row.greyed {
        chrome.dim
    } else {
        chrome.strong
    };
    ui.add_space(ROW_PAD);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (dot, _) = ui.allocate_exact_size(vec2(DOT_W, line), Sense::hover());
        if row.changed {
            ui.painter()
                .circle_filled(dot.center(), DOT_R, chrome.strong);
        }
        ui.allocate_ui_with_layout(vec2(name_w, 0.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(name_w);
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(RichText::new(row.name).color(name_colour));
            if let Some(note) = row.note {
                let colour = if row.greyed {
                    chrome.dim
                } else {
                    error_colour(chrome.dark)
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
        ui.horizontal_top(|ui| {
            ui.add_space(DOT_W + 6.0);
            ui.vertical(under);
        });
    }
    ui.add_space(ROW_PAD);
}
