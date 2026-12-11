//! The menu bar: titles, drop-downs drawn from the entries as data, and what
//! a click picks.

use egui::text::{LayoutJob, TextFormat};
use egui::{Atom, Button, Checkbox, Color32, RadioButton, RichText, Stroke, Ui};
use jetty_protocol::SessionView;

use super::mode::MenuBarMode;
use super::overview_button::{OverviewButton, OverviewSizes, overview_button, overview_height};
use super::tree::{Entry, EntryKind, TOP_MENUS, TopMenu, assign_letters, letter_span};
use super::{layout, list_scroll, mode_view};
use crate::chrome::ChromeColors;
use crate::command::{Command, WindowFacts};

/// What a click in the menu bar picked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MenuPick {
    /// Run this command (an entry, or the Overview button).
    Run(Command),
    /// In menu mode: open the submenu at entry `index` of the open level at
    /// `depth` (0: the top menu), as its letter does.
    OpenSubmenu {
        /// The open level the clicked entry is in.
        depth: usize,
        /// The clicked entry's index in that level.
        index: usize,
    },
}

/// The window's menu bar. Returns what a click picked this frame, if
/// anything.
///
/// With menu mode off and every menu closed it builds no entries: a menu's
/// entries are built only inside its open closure. Its text (the titles,
/// the Overview label and badge) is laid out through egui's galley cache
/// like any egui widget's, and the Overview button's size is measured once
/// and kept (see `OverviewSizes`). In menu
/// mode (`Bar` or `Open`) the titles carry key badges, a breadcrumb follows
/// them, and the open path (with `highlight` in its deepest level) drops
/// down without a click.
pub fn menu_bar(
    ui: &mut Ui,
    cx: &WindowFacts<'_>,
    mode: &MenuBarMode,
    highlight: Option<usize>,
    colors: &ChromeColors,
    overview: OverviewButton,
) -> Option<MenuPick> {
    let mut picked = None;
    let open_levels = match mode {
        MenuBarMode::Open(path) => path.len(),
        MenuBarMode::Bar | MenuBarMode::Off => 0,
    };
    list_scroll::forget_kept(ui.ctx(), open_levels);
    let styles = crate::chrome::menu_styles(ui.ctx(), colors);
    let bar = egui::MenuBar::new()
        .style(styles.bar.clone())
        .config(styles.config());
    bar.ui(ui, |ui| {
        if *mode == MenuBarMode::Off {
            for top in TOP_MENUS {
                ui.menu_button(top.title, |ui| {
                    let entries = menu_entries(top, cx);
                    draw_menu(ui, &entries, &mut picked);
                });
            }
        } else {
            mode_view::keyboard_bar(ui, cx, mode, highlight, &styles, &mut picked);
        }
        if overview.shown {
            let sizes = OverviewSizes::of(ui, overview.count);
            // Drawn only beside the menus, never over them: in a window too
            // narrow for it the menus keep their clicks.
            if ui.available_width() >= sizes.width(ui) {
                // One menu button's height, so the label shares the titles'
                // line (the bar's row is taller; centring in it sits low).
                let size = egui::vec2(ui.available_width(), overview_height(ui));
                let layout = egui::Layout::right_to_left(egui::Align::Center);
                ui.allocate_ui_with_layout(size, layout, |ui| {
                    if overview_button(ui, colors, overview, sizes) {
                        picked = Some(MenuPick::Run(Command::OpenOverview));
                    }
                });
            }
        }
    });
    picked
}

/// The entries of the level `path` opens (see
/// [`MenuBarMode::Open`](crate::menus::mode::MenuBarMode::Open)): the top
/// menu at `path[0]`, then each submenu along the rest. Empty for a path
/// that leads nowhere.
#[must_use]
pub fn path_entries(path: &[usize], cx: &WindowFacts<'_>) -> Vec<Entry> {
    let Some((top, rest)) = path
        .split_first()
        .and_then(|(&i, rest)| Some((TOP_MENUS.get(i)?, rest)))
    else {
        return Vec::new();
    };
    let mut level = menu_entries(top, cx);
    for &i in rest {
        level = match level.into_iter().nth(i).map(|e| e.kind) {
            Some(EntryKind::Submenu(children)) => children,
            _ => return Vec::new(),
        };
    }
    level
}

/// The id of menu mode's drop-down at `depth` of the open path (0: the top
/// menu), so a click can be told inside or outside.
#[must_use]
pub fn menu_popup_id(depth: usize) -> egui::Id {
    egui::Id::unique(("jetty-menu-mode", depth))
}

/// The entries of one top menu, with letters assigned.
///
/// A table command's spec decides its entry: one that is not `available`
/// is left out (single window mode leaves out New Window and Move Tab to
/// New Window: the setting, not the window's state); one whose `resolve`
/// gives nothing (no selection, no focused terminal, no active tab) is
/// disabled and carries no command; else it runs what `resolve` gives. So
/// every built-in entry is always present and its letter never depends on
/// the window's state. Only the dynamic lists (profiles, tabs, Recently
/// Closed, workspaces) vary in length.
#[must_use]
pub fn menu_entries(menu: &TopMenu, cx: &WindowFacts<'_>) -> Vec<Entry> {
    let mut entries = layout::build(layout::layout(menu.id), cx);
    assign_letters(&mut entries);
    entries
}

/// Draws `entries` into a menu opened with the mouse, recording the
/// command picked as a [`MenuPick::Run`].
pub(super) fn draw_menu(ui: &mut Ui, entries: &[Entry], picked: &mut Option<MenuPick>) {
    let mut run = None;
    draw_entries(ui, entries, &mut run);
    if let Some(command) = run {
        *picked = Some(MenuPick::Run(command));
    }
}

/// Draws `entries` into an open menu, recording a pick in `picked`.
fn draw_entries(ui: &mut Ui, entries: &[Entry], picked: &mut Option<Command>) {
    for e in entries {
        match &e.kind {
            EntryKind::Separator => {
                ui.separator();
            }
            EntryKind::Note => {
                ui.add_enabled(false, Button::new(e.label.as_str()));
            }
            EntryKind::Command { command } => {
                let mut button = Button::new(entry_text(ui, e));
                if let Some(shortcut) = &e.shortcut {
                    button = button.shortcut_text(shortcut.as_str());
                }
                if ui.add_enabled(command.is_some(), button).clicked()
                    && let Some(command) = command
                {
                    *picked = Some(*command);
                    ui.close();
                }
            }
            EntryKind::Radio { command, selected } => {
                let clicked = match &e.shortcut {
                    // A marked entry keeps its chord, at the right edge.
                    Some(shortcut) => {
                        let atoms = (
                            entry_text(ui, e),
                            Atom::grow(),
                            RichText::new(shortcut.as_str()).weak(),
                        );
                        ui.add(RadioButton::new(*selected, atoms)).clicked()
                    }
                    None => ui.radio(*selected, entry_text(ui, e)).clicked(),
                };
                if clicked {
                    *picked = Some(*command);
                    ui.close();
                }
            }
            EntryKind::Check { command, checked } => {
                let mut checked = *checked;
                let shortcut = e.shortcut.as_deref().unwrap_or_default();
                let atoms = (
                    entry_text(ui, e),
                    Atom::grow(),
                    RichText::new(shortcut).weak(),
                );
                if ui
                    .add_enabled(command.is_some(), Checkbox::new(&mut checked, atoms))
                    .clicked()
                    && let Some(command) = command
                {
                    *picked = Some(*command);
                    ui.close();
                }
            }
            EntryKind::Submenu(children) => {
                ui.menu_button(entry_text(ui, e), |ui| {
                    list_scroll::list_rows(ui, e.list, |ui| draw_entries(ui, children, picked));
                });
            }
        }
    }
}

/// An entry's label with its letter subtly underlined. A letter the label
/// lacks (a list key such as `1`) is shown before it, weak.
fn entry_text(ui: &Ui, e: &Entry) -> LayoutJob {
    let weak = ui.visuals().weak_text_color();
    let plain = TextFormat {
        font_id: egui::TextStyle::Button.resolve(ui.style()),
        // Resolved to the widget's own text color, so hover still shows.
        color: Color32::PLACEHOLDER,
        ..TextFormat::default()
    };
    let marked = TextFormat {
        underline: Stroke::new(1.0, weak),
        ..plain.clone()
    };
    let mut job = LayoutJob::default();
    let label = e.label.as_str();
    match e.letter.map(|l| (l, letter_span(label, l))) {
        Some((_, Some(span))) => {
            append(&mut job, &label[..span.start], &plain);
            append(&mut job, &label[span.clone()], &marked);
            append(&mut job, &label[span.end..], &plain);
        }
        Some((letter, None)) => {
            let mut buf = [0u8; 4];
            let key = TextFormat {
                color: weak,
                ..marked
            };
            append(&mut job, letter.encode_utf8(&mut buf), &key);
            append(&mut job, "  ", &plain);
            append(&mut job, label, &plain);
        }
        None => append(&mut job, label, &plain),
    }
    job
}

fn append(job: &mut LayoutJob, text: &str, format: &TextFormat) {
    if !text.is_empty() {
        job.append(text, 0.0, format.clone());
    }
}

/// "title — folder" for a closed session; the re-run dialog names it so.
pub(crate) fn session_label(s: &SessionView) -> String {
    titled_label(session_title(s), s.cwd.as_deref())
}

/// [`session_label`] with the title cut to
/// [`NAME_COLUMNS`](crate::elide::NAME_COLUMNS) and the folder cut from the
/// left to [`FOLDER_COLUMNS`](crate::elide::FOLDER_COLUMNS): a Recently
/// Closed entry.
pub(crate) fn closed_label(s: &SessionView) -> String {
    let title = crate::elide::short_name(session_title(s));
    let folder = s.cwd.as_deref().map(crate::elide::cut_folder_left);
    titled_label(&title, folder.as_deref())
}

/// A closed session's title; an untitled one reads "(untitled)".
fn session_title(s: &SessionView) -> &str {
    if s.title.is_empty() {
        "(untitled)"
    } else {
        s.title.as_str()
    }
}

/// "`title` — folder", or `title` alone when there is no folder.
fn titled_label(title: &str, folder: Option<&str>) -> String {
    match folder {
        Some(folder) if !folder.is_empty() => format!("{title} — {folder}"),
        _ => title.to_owned(),
    }
}
