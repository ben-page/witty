//! The Shortcuts page, drawn by hand from [`Action::ALL`] and the menus:
//! a filter field, then per menu a heading and a row per action (the
//! changed dot, its palette name, its chord, any note under it), then the
//! profiles' shortcuts, greyed and not editable. While `[keys]` or
//! `[[profiles]]` has an error in the file, a line above the rows says so
//! beside an Open config.toml button, and the rows are disabled.

use egui::{Align, Label, Layout, RichText, ScrollArea, Sense, TextEdit, Ui, vec2};
use jetty_config::{
    Action, Category, Chord, Settings, ShortcutOwner, parse_chord, profile_bindings,
};

use super::SettingsDialog;
use super::page::{DOT_R, DOT_W, PaneOutcome, SMALL_PT, page_title};
use super::prompt::error_colour;
use crate::chords::chord_text;
use crate::chrome::ChromeColors;
use crate::settings_dialog::draft::NoteRow;
use crate::settings_dialog::shortcuts::{action_groups, filter_matches, owner_name, position};
use crate::settings_state::{SettingsFileError, has_error_in};

/// The space above and below each shortcut row, in points.
const ROW_PAD: f32 = 5.0;
/// The space above each group's heading, in points.
const GROUP_GAP: f32 = 14.0;
/// The widest a row's chord column gets, in points.
const CHORD_W: f32 = 200.0;
/// The space between a row's name and its chord, in points.
const ROW_GAP: f32 = 16.0;
/// The space between the read-only line and its button, in points.
const BUTTON_GAP: f32 = 12.0;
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
            ui.add_enabled_ui(read_only.is_none(), |ui| rows(ui, d, chrome));
        });
    out
}

/// The read-only line, wrapped, in line with the title, with an Open
/// config.toml button beside it. The button is laid out first, at the
/// right, so the line wraps in the width it leaves at any font size.
/// Whether the button was clicked.
fn read_only_notice(ui: &mut Ui, line: &str, chrome: &ChromeColors) -> bool {
    ui.horizontal_top(|ui| {
        ui.add_space(DOT_W + 6.0);
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            let clicked = ui.button("Open config.toml").clicked();
            let text_w = (ui.available_width() - BUTTON_GAP).max(0.0);
            ui.add_space(BUTTON_GAP);
            ui.allocate_ui_with_layout(vec2(text_w, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(text_w);
                ui.add(Label::new(RichText::new(line).color(error_colour(chrome.dark))).wrap());
            });
            clicked
        })
        .inner
    })
    .inner
}

/// The groups' rows the filter shows, then the profiles'; `No shortcuts
/// match.` when it shows none.
fn rows(ui: &mut Ui, d: &SettingsDialog, chrome: &ChromeColors) {
    let base = d.draft.base();
    let shortcuts = d.draft.shortcuts();
    let chords = shortcuts.chords(base);
    let query = d.shortcut_filter.as_str();
    let mut any = false;
    for g in action_groups() {
        let shown: Vec<(Action, String, String)> = g
            .actions
            .iter()
            .filter_map(|&a| {
                let chord = position(a)
                    .and_then(|i| chords.get(i))
                    .and_then(Option::as_ref);
                let text = chord.map_or_else(|| "None".to_owned(), chord_text);
                let name = owner_name(ShortcutOwner::Action(a), base);
                filter_matches(query, &name, chord, &text).then_some((a, name, text))
            })
            .collect();
        if shown.is_empty() {
            continue;
        }
        any = true;
        heading(ui, g.title, chrome);
        for (a, name, chord) in &shown {
            let row = Row {
                name,
                chord,
                changed: shortcuts.is_changed(*a),
                note: d.draft.note(NoteRow::Action(*a)),
                greyed: false,
            };
            shortcut_row(ui, &row, chrome);
        }
    }
    let actions: Vec<(Chord, Action)> = Action::ALL
        .iter()
        .zip(chords)
        .filter_map(|(&a, chord)| Some((chord?, a)))
        .collect();
    any |= profile_rows(ui, &d.draft.candidate(), &actions, query, chrome);
    if !any {
        ui.add_space(GROUP_GAP);
        ui.horizontal(|ui| {
            ui.add_space(DOT_W + 6.0);
            ui.label(RichText::new("No shortcuts match.").color(chrome.dim));
        });
    }
}

/// The Profiles group: each profile of `candidate` the filter shows, with
/// its shortcut (its own, or the one its place gives it beside `actions`),
/// greyed. Whether it drew any.
fn profile_rows(
    ui: &mut Ui,
    candidate: &Settings,
    actions: &[(Chord, Action)],
    query: &str,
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
            chord: text,
            changed: false,
            note: Some(SET_ON_PROFILES),
            greyed: true,
        };
        shortcut_row(ui, &row, chrome);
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

/// What one row shows.
struct Row<'a> {
    /// The action's palette name, or the profile's name.
    name: &'a str,
    /// The chord as the page shows it.
    chord: &'a str,
    /// Whether the draft changes it from the file (the dot).
    changed: bool,
    /// The line under the name: a reload's note, or a profile's
    /// `set on the Profiles page`.
    note: Option<&'a str>,
    /// A profile's row: dim, and its line under the name is too.
    greyed: bool,
}

/// One row: the changed dot, the name with the note under it, and the
/// chord at the right, in a column as tall as a control so nothing moves
/// when a control takes its place.
fn shortcut_row(ui: &mut Ui, row: &Row<'_>, chrome: &ChromeColors) {
    let width = ui.available_width();
    let chord_w = CHORD_W.min(width * 0.4);
    let name_w = (width - chord_w - ROW_GAP - DOT_W - 6.0).max(0.0);
    let line = ui.text_style_height(&egui::TextStyle::Body);
    let (name_colour, chord_colour) = if row.greyed {
        (chrome.dim, chrome.dim)
    } else {
        (chrome.strong, chrome.text)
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
            ui.label(RichText::new(row.chord).color(chord_colour));
        });
    });
    ui.add_space(ROW_PAD);
}
