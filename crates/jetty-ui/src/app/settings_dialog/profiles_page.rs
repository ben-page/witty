//! The Profiles page, drawn by hand from the draft's profile list
//! ([`ProfilesDraft`](crate::settings_dialog::profiles::ProfilesDraft)):
//! the list, or the page of one profile.
//!
//! The list: the notes a reload left, then a row per profile in the draft's
//! order (the menus' order), then `+ Add profile`. A row is drawn in
//! [`list_rows`](super::editors::list_rows)' look, whose cell gets neither
//! the row's index nor a click: the changed dot, then in a field's fill and
//! border the icon, the name, the command (or `Your shell`) and the
//! shortcut ([`shortcut_texts`]), each on one line cut with "…", then ↑ ↓
//! `Duplicate` ×, the row buttons ([`list_button`]). ↑ is disabled on the
//! first row, ↓ on the last and × while one profile is left, all still
//! drawn. × asks nothing: Cancel's "Discard changes?" undoes it. A click
//! on a name or a command opens the profile's page: `‹ Profiles`, back to
//! the list, then its name, then the notes a reload left about it, then its
//! fields ([`super::profile_page`]).
//!
//! While `[keys]`, `[[profiles]]` or `[menus]` has an error, the list and every
//! profile's page show the read-only line with Open config.toml above them, and
//! every control is disabled; a row still opens its page. Nothing here
//! previews: the profiles apply at Save.

use egui::{
    Align, Button, CursorIcon, Frame, Label, Layout, Margin, Response, RichText, Role, ScrollArea,
    Sense, Stroke, TextStyle, TextWrapMode, Ui, WidgetInfo, vec2,
};
use jetty_config::{Category, Profile, join_command};

use super::draw::{RADIUS, TITLE_PT};
use super::editors::{DOWN, UP, list_button};
use super::page::{PaneOutcome, SCROLL_GUTTER, SMALL_PT, page_title};
use super::prompt::{error_colour, read_only_notice};
use super::row_look::{DOT_R, DOT_W};
use super::{SettingsDialog, profile_page};
use crate::chrome::{ChromeColors, EDGE_W};
use crate::settings_dialog::list_op::ListOp;
use crate::settings_dialog::locked::LockedBy;
use crate::settings_dialog::profiles::{RowId, shortcut_texts};

/// What a profile with no command shows.
const YOUR_SHELL: &str = "Your shell";
/// The add control under the list.
const ADD: &str = "+ Add profile";
/// A profile's page's heading: the link back to the list.
const BACK: &str = "‹ Profiles";
/// The duplicate button's text.
const DUPLICATE: &str = "Duplicate";
/// A row's delete button: its glyph and what it does.
const DELETE: (&str, &str) = ("×", "Delete");
/// Why the last profile's × is disabled.
const LAST_PROFILE: &str = "A list needs at least one profile";
/// The space between rows, in points: [`list_rows`](super::editors::list_rows)'.
const ROW_GAP: f32 = 4.0;
/// The icon's column, in points.
const ICON_W: f32 = 28.0;
/// The widest the shortcut's column gets, in points.
const SHORTCUT_W: f32 = 180.0;
/// The space between a row's columns, in points.
const CELL_GAP: f32 = 10.0;

/// The Profiles page: the list, or the page of `d.profile_page` while its
/// row is in the draft. `locked`: the file has an error in `[keys]` or
/// `[[profiles]]`, and the page is read-only. What the user did.
pub(super) fn profiles_page(
    ui: &mut Ui,
    d: &mut SettingsDialog,
    locked: Option<LockedBy>,
    chrome: &ChromeColors,
) -> PaneOutcome {
    let open = d
        .profile_page
        .and_then(|id| Some((id, d.draft.profiles().index_of(id)?)));
    if let Some(row) = open {
        profile_page(ui, d, row, locked, chrome)
    } else {
        d.profile_page = None;
        list(ui, d, locked, chrome)
    }
}

/// What the user did on the list in a frame, carried out once it is drawn
/// ([`carry_out`]).
#[derive(Default)]
struct ListDid {
    /// ↑, ↓ or × on a row.
    op: Option<ListOp>,
    /// `Duplicate` on this row.
    duplicate: Option<RowId>,
    /// A click on this row's name or command.
    open: Option<RowId>,
    /// `+ Add profile`.
    add: bool,
}

/// The list: the title, the read-only line while `locked`, then the notes,
/// the rows and `+ Add profile`, scrolling under them.
fn list(
    ui: &mut Ui,
    d: &mut SettingsDialog,
    locked: Option<LockedBy>,
    chrome: &ChromeColors,
) -> PaneOutcome {
    let mut out = PaneOutcome::default();
    page_title(ui, Category::Profiles, chrome);
    if let Some(l) = locked {
        out.open_config = read_only_notice(ui, l.read_only_line(), chrome);
        ui.add_space(4.0);
    }
    let editable = locked.is_none();
    let mut did = ListDid::default();
    let salt = ("jetty-settings-pane", Category::Profiles, false);
    ScrollArea::vertical()
        .id_salt(salt)
        .auto_shrink(false)
        .show(ui, |ui| {
            // Clear of the scroll bar.
            ui.set_max_width((ui.available_width() - SCROLL_GUTTER).max(0.0));
            let all = d.draft.profiles().notes().iter().map(String::as_str);
            notes(ui, all, chrome);
            // The shortcut each place gives depends on the shortcut edits too.
            let shortcuts = shortcut_texts(&d.draft.candidate());
            let profiles = d.draft.profiles();
            let last = profiles.list().len().saturating_sub(1);
            ui.spacing_mut().item_spacing.y = ROW_GAP;
            for (i, p) in profiles.list().iter().enumerate() {
                let Some(id) = profiles.id_at(i) else {
                    continue;
                };
                let row = Row {
                    i,
                    id,
                    profile: p,
                    shortcut: shortcuts.get(i).map_or("", String::as_str),
                    marked: profiles.is_marked(i),
                    last,
                    editable,
                };
                profile_row(ui, &row, chrome, &mut did);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add_space(DOT_W + 6.0);
                did.add = ui.add_enabled(editable, Button::new(ADD)).clicked();
            });
        });
    out.changed = carry_out(d, &did, editable);
    out
}

/// The notes a reload left, one under another, in the error colour, in
/// line with the title.
fn notes<'a>(ui: &mut Ui, notes: impl Iterator<Item = &'a str>, chrome: &ChromeColors) {
    let mut notes = notes.peekable();
    if notes.peek().is_none() {
        return;
    }
    let colour = error_colour(chrome.dark);
    for note in notes {
        ui.horizontal_top(|ui| {
            ui.add_space(DOT_W + 6.0);
            ui.add(Label::new(RichText::new(note).size(SMALL_PT).color(colour)).wrap());
        });
    }
    ui.add_space(8.0);
}

/// What one list row shows.
struct Row<'a> {
    /// Its place in the list.
    i: usize,
    /// Its row's id.
    id: RowId,
    /// The profile.
    profile: &'a Profile,
    /// Its shortcut's text.
    shortcut: &'a str,
    /// Whether it shows the changed dot.
    marked: bool,
    /// The last row's place.
    last: usize,
    /// Whether its buttons are enabled.
    editable: bool,
}

/// One row: the changed dot, then in a field's fill and border the columns
/// and, at the right, the buttons.
fn profile_row(ui: &mut Ui, row: &Row<'_>, chrome: &ChromeColors, did: &mut ListDid) {
    let line = ui.text_style_height(&TextStyle::Body);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (dot, _) = ui.allocate_exact_size(vec2(DOT_W, line), Sense::hover());
        if row.marked {
            ui.painter()
                .circle_filled(dot.center(), DOT_R, chrome.strong);
        }
        Frame::new()
            .fill(chrome.field)
            .stroke(Stroke::new(EDGE_W, chrome.field_edge))
            .corner_radius(RADIUS)
            .inner_margin(Margin::symmetric(8, 1))
            .show(ui, |ui| {
                let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
                ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    ui.spacing_mut().button_padding.x = 4.0;
                    buttons(ui, row, did);
                    ui.add_space(6.0);
                    let rest = vec2(ui.available_width(), ui.available_height());
                    ui.allocate_ui_with_layout(rest, Layout::left_to_right(Align::Center), |ui| {
                        ui.style_mut().wrap_mode = Some(TextWrapMode::Truncate);
                        if columns(ui, row, chrome) {
                            did.open = Some(row.id);
                        }
                    });
                });
            });
    });
}

/// A row's buttons, right to left so they read ↑ ↓ `Duplicate` ×.
fn buttons(ui: &mut Ui, row: &Row<'_>, did: &mut ListDid) {
    let name = row.profile.name.as_str();
    let only = row.last == 0;
    let (glyph, says) = DELETE;
    let why = if only { LAST_PROFILE } else { says };
    if list_button(ui, glyph, says, why, row.editable && !only, name).clicked() {
        did.op = Some(ListOp::Remove(row.i));
    }
    if list_button(ui, DUPLICATE, DUPLICATE, DUPLICATE, row.editable, name).clicked() {
        did.duplicate = Some(row.id);
    }
    for ((glyph, says), enabled, op) in [
        (DOWN, row.i < row.last, ListOp::Down(row.i)),
        (UP, row.i > 0, ListOp::Up(row.i)),
    ] {
        if list_button(ui, glyph, says, says, row.editable && enabled, name).clicked() {
            did.op = Some(op);
        }
    }
}

/// A row's columns, left to right: the icon, the name, the command and the
/// shortcut, each as wide in every row, so they line up. Whether the name
/// or the command was clicked.
fn columns(ui: &mut Ui, row: &Row<'_>, chrome: &ChromeColors) -> bool {
    ui.spacing_mut().item_spacing.x = CELL_GAP;
    let p = row.profile;
    let width = ui.available_width();
    let shortcut_w = SHORTCUT_W.min(width * 0.3);
    let flexible = (width - ICON_W - shortcut_w - 3.0 * CELL_GAP).max(0.0);
    let name_w = flexible * 0.4;
    let icon = RichText::new(p.icon.as_deref().unwrap_or(""))
        .monospace()
        .color(chrome.text);
    cell(ui, ICON_W, icon, false);
    let name = cell(
        ui,
        name_w,
        RichText::new(p.name.as_str()).color(chrome.strong),
        true,
    );
    let command = p
        .command
        .as_deref()
        .map_or_else(|| YOUR_SHELL.to_owned(), join_command);
    let command = cell(
        ui,
        flexible - name_w,
        RichText::new(command).color(chrome.dim),
        true,
    );
    cell(
        ui,
        shortcut_w,
        RichText::new(row.shortcut).color(chrome.text),
        false,
    );
    let open = name.clicked() || command.clicked();
    name.widget_info(|| WidgetInfo::labeled(Role::Link, true, format!("Open {}", p.name)));
    open
}

/// `text` on one line in a column `width` wide, cut with "…" when longer;
/// `opens`: it opens the profile's page on a click.
fn cell(ui: &mut Ui, width: f32, text: RichText, opens: bool) -> Response {
    let height = ui.available_height();
    ui.allocate_ui_with_layout(
        vec2(width, height),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_width(width);
            let sense = if opens {
                Sense::click()
            } else {
                Sense::hover()
            };
            let resp = ui.add(Label::new(text).truncate().sense(sense));
            if opens {
                resp.on_hover_cursor(CursorIcon::PointingHand)
            } else {
                resp
            }
        },
    )
    .inner
}

/// Carries out `did`: a clicked name or command opens its page; while
/// `editable`, ↑ ↓ × move or delete a row, `Duplicate` inserts a copy below
/// it, and `+ Add profile` appends a profile and opens its page. Whether
/// the draft changed.
fn carry_out(d: &mut SettingsDialog, did: &ListDid, editable: bool) -> bool {
    if let Some(id) = did.open {
        d.profile_page = Some(id);
    }
    if !editable {
        return false;
    }
    let changed = if let Some(op) = did.op {
        d.draft.move_profile(op)
    } else if let Some(id) = did.duplicate {
        d.draft.duplicate_profile(id).is_some()
    } else if did.add {
        d.profile_page = Some(d.draft.add_profile());
        true
    } else {
        false
    };
    if changed {
        d.forget_gone_rows();
    }
    changed
}

/// The page of the profile at `i` (the row `id`): `‹ Profiles` (back to
/// the list) and the profile's name, then the read-only line while
/// `locked`, then the notes a reload left about it, then its fields
/// ([`profile_page::fields`]). What the user did.
fn profile_page(
    ui: &mut Ui,
    d: &mut SettingsDialog,
    (id, i): (RowId, usize),
    locked: Option<LockedBy>,
    chrome: &ChromeColors,
) -> PaneOutcome {
    let mut out = PaneOutcome::default();
    let name = d
        .draft
        .profiles()
        .list()
        .get(i)
        .map_or("", |p| p.name.as_str());
    let back = ui
        .horizontal(|ui| {
            ui.add_space(DOT_W + 6.0);
            let back = ui.link(RichText::new(BACK).size(TITLE_PT)).clicked();
            ui.add_space(8.0);
            ui.style_mut().wrap_mode = Some(TextWrapMode::Truncate);
            ui.label(RichText::new(name).size(TITLE_PT).color(chrome.strong));
            back
        })
        .inner;
    ui.add_space(4.0);
    if let Some(l) = locked {
        out.open_config = read_only_notice(ui, l.read_only_line(), chrome);
        ui.add_space(4.0);
    }
    // Why a reload undid this profile's edits: they change on a reload or
    // a change to the list, never on a key press, so the fields under them
    // never move on one.
    notes(ui, d.draft.profiles().notes_on(id), chrome);
    out.changed = profile_page::fields(ui, d, id, i, locked.is_none(), chrome);
    if back {
        d.profile_page = None;
    }
    out
}
