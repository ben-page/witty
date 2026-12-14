//! The settings dialog's right-hand page: the selected category's rows, or the
//! search's matches under their category headings, each row a label, hint and
//! scope pill beside its control ([`super::controls`]), any note a reload
//! left under its hint, and the Menu shortcut keys row's question under it
//! ([`super::menu_keys`]); and the read-only Profiles page. The Shortcuts
//! page is [`super::shortcuts_page`]; a page the search finds only by its
//! terms shows a link to it.

use egui::{Align, Frame, Label, Layout, Margin, RichText, ScrollArea, Sense, Ui, vec2};
use jetty_config::{Applies, Category, Entry, Kind, Profile, entries, parse_chord};

use super::SettingsDialog;
use super::controls::{RowCtx, control};
use super::draw::TITLE_PT;
use super::editors::field_message;
use super::menu_keys::{MenuKeys, shows_menu_keys};
use super::prompt::error_colour;
use super::shortcuts_page::shortcuts_page;
use crate::chords::chord_text;
use crate::chrome::ChromeColors;
use crate::settings_dialog::draft::NoteRow;
use crate::settings_dialog::field_text::has_field_text;
use crate::settings_dialog::shortcuts::ShortcutQuestion;
use crate::settings_state::{SettingsFileError, has_error_in};

/// The space above and below each row, in points.
const ROW_PAD: f32 = 9.0;
/// The widest a row's control column gets, in points.
const CONTROL_W: f32 = 230.0;
/// The space between a row's label column and its control, in points.
const ROW_GAP: f32 = 16.0;
/// The width kept before each label for the changed dot, in points.
pub(super) const DOT_W: f32 = 8.0;
/// The changed dot's radius, in points.
pub(super) const DOT_R: f32 = 3.0;
/// Hint, heading and note text size, in points.
pub(super) const SMALL_PT: f32 = 12.0;
/// The scope pill's text size, in points.
const PILL_PT: f32 = 11.0;

/// What the user did in the right pane this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct PaneOutcome {
    /// An edit to the draft.
    pub(super) changed: bool,
    /// A page's own Open config.toml, which does what the footer's does.
    pub(super) open_config: bool,
}

/// The right pane, scrolling: the selected category's page, or the search's
/// matches under their category headings. `errors` are the config file's
/// at the last load, which make the Shortcuts page and the Menu shortcut
/// keys row read-only while one is in `[keys]` or `[[profiles]]`. A question
/// whose row the pane does not show closes. What the user did.
pub(super) fn pane(
    ui: &mut Ui,
    d: &mut SettingsDialog,
    profiles: &[Profile],
    chrome: &ChromeColors,
    errors: &[SettingsFileError],
) -> PaneOutcome {
    let searching = !d.query.trim().is_empty();
    let shortcuts = !searching && d.category == Category::Shortcuts;
    let locked = has_error_in(errors, "keys") || has_error_in(errors, "profiles");
    close_unshown_question(d, searching, locked);
    if shortcuts {
        return shortcuts_page(ui, d, errors, chrome);
    }
    let mut menu_keys = MenuKeys::new(d.question.as_ref(), locked);
    // Each page keeps its own scroll position.
    let salt = ("jetty-settings-pane", d.category, searching);
    let mut changed = false;
    let mut open_page = None;
    ScrollArea::vertical()
        .id_salt(salt)
        .auto_shrink(false)
        .show(ui, |ui| {
            // The chrome's scroll style keeps the rows clear of the bar.
            if searching {
                d.results();
                let SettingsDialog {
                    results,
                    draft,
                    fields,
                    fonts,
                    login_shell,
                    ..
                } = d;
                let mut cx = RowCtx {
                    draft,
                    fields,
                    fonts,
                    profiles,
                    login_shell: login_shell.as_deref(),
                    chrome,
                    menu_keys: &mut menu_keys,
                };
                if results.is_empty() {
                    ui.label(RichText::new("No settings match.").color(chrome.dim));
                }
                for (i, (c, es)) in results.iter().enumerate() {
                    if i > 0 {
                        ui.add_space(ROW_PAD);
                    }
                    ui.label(RichText::new(c.label()).size(SMALL_PT).color(chrome.dim));
                    // Found by its terms only: a page drawn by hand.
                    if es.is_empty() && page_link(ui, *c) {
                        open_page = Some(*c);
                    }
                    for e in es {
                        changed |= row(ui, e, &mut cx);
                    }
                }
            } else {
                let c = d.category;
                page_title(ui, c, chrome);
                if c == Category::Profiles {
                    profiles_page(ui, profiles, chrome);
                }
                let mut cx = RowCtx {
                    draft: &mut d.draft,
                    fields: &mut d.fields,
                    fonts: &d.fonts,
                    profiles,
                    login_shell: d.login_shell.as_deref(),
                    chrome,
                    menu_keys: &mut menu_keys,
                };
                for e in entries().iter().filter(|e| e.category == c) {
                    changed |= row(ui, e, &mut cx);
                }
                if let Some(note) = page_note(c) {
                    ui.add_space(ROW_PAD);
                    ui.label(RichText::new(note).size(SMALL_PT).color(chrome.dim));
                }
            }
        });
    // The link shows the page and clears the search.
    if let Some(c) = open_page {
        d.category = c;
        d.query.clear();
    }
    PaneOutcome {
        changed: menu_keys.carry_out(d) || changed,
        open_config: false,
    }
}

/// Closes the open question if the pane does not show its row: a shortcut
/// row's off the Shortcuts page, the Menu shortcut keys row's off its page
/// and the search's matches, or while it is read-only (`locked`), when its
/// Clear would write from values the file no longer says.
fn close_unshown_question(d: &mut SettingsDialog, searching: bool, locked: bool) {
    let shortcuts = !searching && d.category == Category::Shortcuts;
    let shown = match d.open_question() {
        Some(ShortcutQuestion::Replace { .. }) => shortcuts,
        Some(ShortcutQuestion::ClearMenuChords { .. }) => {
            !shortcuts && !locked && shows_menu_keys(d, searching)
        }
        None => true,
    };
    if !shown {
        d.question = None;
    }
}

/// A page's title, in line with the row labels, after the dot column.
pub(super) fn page_title(ui: &mut Ui, c: Category, chrome: &ChromeColors) {
    ui.horizontal(|ui| {
        ui.add_space(DOT_W + 6.0);
        ui.label(RichText::new(c.label()).size(TITLE_PT).color(chrome.strong));
    });
    ui.add_space(4.0);
}

/// The search's link to the page `c`, found by its terms. Whether it was
/// clicked.
fn page_link(ui: &mut Ui, c: Category) -> bool {
    ui.add_space(ROW_PAD);
    let clicked = ui
        .horizontal(|ui| {
            ui.add_space(DOT_W + 6.0);
            ui.link(format!("Open the {} page", c.label())).clicked()
        })
        .inner;
    ui.add_space(ROW_PAD);
    clicked
}

/// The note at the foot of a page, pointing to config.toml for what the
/// dialog does not edit.
fn page_note(c: Category) -> Option<&'static str> {
    match c {
        Category::Profiles => Some("Profiles are edited in config.toml."),
        _ => None,
    }
}

/// The scope pill's text for an entry that does not apply at once.
fn scope_text(a: Applies) -> Option<&'static str> {
    match a {
        Applies::NewTerminals => Some("new terminals"),
        Applies::NewWindows => Some("new windows"),
        Applies::Restart => Some("after restart"),
        _ => None,
    }
}

/// One setting: the changed dot, the label (with its scope pill) and the
/// hint under it on the left, then any note a reload left, the control on
/// the right. A list's control is a column from the row's top, as tall as
/// the list. A text field's row keeps the space for its message under them,
/// from the label column on; the Menu shortcut keys row's open question goes
/// there too, moving only the rows below. Returns whether the user edited
/// it.
fn row(ui: &mut Ui, e: &'static Entry, cx: &mut RowCtx<'_>) -> bool {
    let chrome = cx.chrome;
    let width = ui.available_width();
    let control_w = CONTROL_W.min(width * 0.45);
    let label_w = (width - control_w - ROW_GAP).max(0.0);
    let line = ui.text_style_height(&egui::TextStyle::Body);
    ui.add_space(ROW_PAD);
    let changed = ui
        .horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let (dot, _) = ui.allocate_exact_size(vec2(DOT_W, line), Sense::hover());
            if cx.draft.is_changed(e) {
                ui.painter()
                    .circle_filled(dot.center(), DOT_R, chrome.strong);
            }
            let left = vec2((label_w - DOT_W - 6.0).max(0.0), 0.0);
            ui.allocate_ui_with_layout(left, Layout::top_down(Align::Min), |ui| {
                ui.set_width(left.x);
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.horizontal(|ui| {
                    ui.label(RichText::new(e.label).color(chrome.strong));
                    if let Some(scope) = scope_text(e.applies) {
                        scope_pill(ui, scope, chrome);
                    }
                });
                if let Some(hint) = cx.menu_keys.hint(e) {
                    ui.add(Label::new(RichText::new(hint).size(SMALL_PT).color(chrome.dim)).wrap());
                }
                if let Some(note) = cx.draft.note(NoteRow::Entry(e.key)) {
                    let colour = error_colour(chrome.dark);
                    ui.add(Label::new(RichText::new(note).size(SMALL_PT).color(colour)).wrap());
                }
            });
            let (height, layout) = if is_list(e.kind) {
                (0.0, Layout::top_down(Align::Max))
            } else {
                let h = ui.spacing().interact_size.y;
                (h, Layout::right_to_left(Align::Center))
            };
            let size = vec2(ui.available_width(), height);
            ui.allocate_ui_with_layout(size, layout, |ui| control(ui, e, cx))
                .inner
        })
        .inner;
    if has_field_text(e.kind) {
        ui.horizontal_top(|ui| {
            // In line with the label, after the dot column and its gap.
            ui.add_space(DOT_W + 6.0);
            field_message(ui, cx.fields.problem(e), chrome);
        });
    }
    cx.menu_keys.question_under(ui, e, cx.draft.base(), chrome);
    ui.add_space(ROW_PAD);
    changed
}

/// Whether `kind`'s control is a list, drawn top-down from the row's top.
fn is_list(kind: Kind) -> bool {
    matches!(kind, Kind::FontList { .. })
}

/// The small amber pill after a label: when a change applies.
fn scope_pill(ui: &mut Ui, text: &str, chrome: &ChromeColors) {
    Frame::new()
        .fill(chrome.scope_fill)
        .corner_radius(8)
        .inner_margin(Margin::symmetric(6, 1))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(PILL_PT).color(chrome.scope_text));
        });
}

/// The Profiles page: each profile's icon, name, command (or "Your shell")
/// and shortcut, read-only.
fn profiles_page(ui: &mut Ui, profiles: &[Profile], chrome: &ChromeColors) {
    for p in profiles {
        ui.add_space(ROW_PAD);
        ui.horizontal_top(|ui| {
            let icon = p.icon.as_deref().unwrap_or("");
            ui.add_sized(
                vec2(28.0, ui.spacing().interact_size.y),
                Label::new(RichText::new(icon).monospace().color(chrome.text)),
            );
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(RichText::new(p.name.as_str()).color(chrome.strong));
                let command = p
                    .command
                    .as_ref()
                    .map_or_else(|| "Your shell".to_owned(), |c| c.join(" "));
                ui.add(Label::new(RichText::new(command).size(SMALL_PT).color(chrome.dim)).wrap());
            });
            if let Some(chord) = p.shortcut.as_deref().and_then(|s| parse_chord(s).ok()) {
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    ui.label(RichText::new(chord_text(&chord)).color(chrome.text));
                });
            }
        });
        ui.add_space(ROW_PAD);
    }
}
