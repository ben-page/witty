//! The menu bar: titles, drop-downs drawn from the entries as data, and what
//! a click picks. Every title and every row of a drop-down carries its
//! letter's badge before its text (`badge`).

use std::borrow::Cow;

use egui::containers::menu::MenuConfig;
use egui::{Button, Id, Popup, Response, SetOpenCommand, Ui, UiKind, UiStackInfo};
use witty_protocol::SessionView;

use super::badge::BadgeLook;
use super::hints::{HintFacts, title_badge};
use super::list_scroll::StartRow;
use super::mode::MenuBarMode;
use super::opening::{Opening, popup_wanted};
use super::overview_button::OverviewButton;
use super::tree::{Entry, EntryKind, TOP_MENUS, TopMenu};
use super::{layout, list_scroll, mode_view, submenu};
use crate::chrome::ChromeColors;
use crate::command::{Command, WindowFacts};
use crate::elide::{Short, cut_folder_left, short_name};
use crate::kept_text;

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
/// entries are built only inside its open closure, and a closed menu's popup
/// is not built at all. Its text (the titles and their letters, the pill, the
/// Overview label and count) is kept text (`kept_text`).
/// One loop draws the titles in every mode, each after its badge
/// ([`title_badge`]); in menu mode (`Bar` or `Open`) a breadcrumb follows
/// them and the open path (with `highlight` in its deepest level) drops down
/// without a click.
pub fn menu_bar(
    ui: &mut Ui,
    cx: &WindowFacts<'_>,
    mode: &MenuBarMode,
    highlight: Option<usize>,
    colors: &ChromeColors,
    overview: OverviewButton,
    hints: HintFacts,
) -> Option<MenuPick> {
    let mut picked = None;
    let path: &[usize] = match mode {
        MenuBarMode::Open(path) => path,
        MenuBarMode::Bar | MenuBarMode::Off => &[],
    };
    list_scroll::forget_kept(ui.ctx(), path.len());
    let styles = crate::chrome::menu_styles(ui.ctx(), colors);
    let config = styles.config();
    let opening = Opening::of(ui);
    let bar = egui::MenuBar::new()
        .style(styles.bar.clone())
        .config(config.clone());
    bar.ui(ui, |ui| {
        let look = BadgeLook::of(ui, colors, hints);
        let font = egui::TextStyle::Button.resolve(ui.style());
        let mut anchor = None;
        for (i, top) in TOP_MENUS.iter().enumerate() {
            let badge = title_badge(hints, mode, i);
            // In `Bar` mode the arrows move a highlight over the titles.
            let marked = *mode == MenuBarMode::Bar && highlight == Some(i);
            let title = kept_text::text(ui.ctx(), top.title, &font);
            let button = Button::new(look.labelled(badge, Some(top.letter), title));
            let r = title_menu(ui, button.selected(marked), opening, &config, |ui| {
                let entries = menu_entries(top, cx);
                draw_menu(ui, cx, &entries, &look, opening, &mut picked);
            });
            if path.first() == Some(&i) {
                anchor = Some(opening.anchor(&r));
            }
        }
        if *mode != MenuBarMode::Off {
            let open = mode_view::OpenPath {
                path,
                highlight,
                style: &styles.popup,
                look: &look,
                opening,
            };
            mode_view::keyboard_path(ui, cx, &open, anchor, &mut picked);
        }
        if let Some(pick) = super::pill::right_end(ui, cx, colors, overview) {
            picked = Some(pick);
        }
    });
    picked
}

/// A top menu's title and its drop-down, as egui's `MenuButton` draws them
/// (once a menu is open, hovering another title opens that one instead),
/// but placed by `opening`, and not built while the menu is closed and stays
/// so. Returns the title's response.
fn title_menu<R>(
    ui: &mut Ui,
    button: Button<'_>,
    opening: Opening,
    config: &MenuConfig,
    content: impl FnOnce(&mut Ui) -> R,
) -> Response {
    let response = ui.add(button);
    let id = Popup::default_response_id(&response);
    let open_title = Id::unique("witty-menu-bar-open");
    let switching = response.hovered() && !response.clicked() && {
        let open = ui.data(|d| d.get_temp::<Id>(open_title));
        open.is_some_and(|o| o != id && Popup::is_id_open(ui.ctx(), o))
    };
    if !switching && !popup_wanted(&response, id) {
        return response;
    }
    let mut menu = Popup::menu(&response)
        .anchor(opening.anchor(&response))
        .align(opening.align());
    if switching {
        menu = menu.open_memory(Some(SetOpenCommand::Bool(true)));
    }
    let shown = menu
        .close_behavior(config.close_behavior)
        .style(config.style.clone())
        .info(
            UiStackInfo::new(UiKind::Menu)
                .with_tag_value(MenuConfig::MENU_CONFIG_TAG, config.clone()),
        )
        .show(content);
    if shown.is_some() {
        ui.data_mut(|d| d.insert_temp(open_title, id));
    }
    response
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

/// The id of menu mode's drop-down that the open path `path` leads to (its
/// first index alone: the top menu's), so a click can be told inside or
/// outside. Each menu and submenu has its own, so none takes on the size or
/// the scroll of another.
#[must_use]
pub fn menu_popup_id(path: &[usize]) -> egui::Id {
    egui::Id::unique(("witty-menu-mode", path))
}

/// The entries of one top menu.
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
    layout::build(layout::layout(menu.id), cx)
}

/// Draws `entries` into a menu opened with the mouse, recording the
/// command picked as a [`MenuPick::Run`].
pub(super) fn draw_menu(
    ui: &mut Ui,
    cx: &WindowFacts<'_>,
    entries: &[Entry],
    look: &BadgeLook,
    opening: Opening,
    picked: &mut Option<MenuPick>,
) {
    let mut run = None;
    draw_entries(ui, cx, entries, look, opening, &mut run, &mut None);
    if let Some(command) = run {
        *picked = Some(MenuPick::Run(command));
    }
}

/// Draws `entries` into a menu opened with the mouse, recording a pick in
/// `picked`. Rows look as in a menu opened from the keyboard
/// ([`entry_button`]), so a menu does not change shape with the way it was
/// opened. A submenu opens on hover, as egui's do: from a bar that opens
/// downward it is egui's, beside its entry and downward; from one that
/// opens upward it is [`submenu::upward_submenu`], beside its entry (over
/// its parent when the window has no room on either side) and upward,
/// ending level with its entry's row, so it stays above the bar unless it
/// is taller than the room above that entry. A hovered entry whose name was
/// cut shows it whole, from `cx`. Leaves in `start` the chosen radio entry,
/// if there is one, for a list to open at.
fn draw_entries(
    ui: &mut Ui,
    cx: &WindowFacts<'_>,
    entries: &[Entry],
    look: &BadgeLook,
    opening: Opening,
    picked: &mut Option<Command>,
    start: &mut Option<StartRow>,
) {
    for e in entries {
        match &e.kind {
            EntryKind::Separator => {
                ui.separator();
            }
            EntryKind::Submenu(children) => {
                if opening.is_upward() {
                    submenu::upward_submenu(ui, look.entry(e, false), opening, |ui, inner| {
                        list_scroll::list_rows(ui, e.list, inner, |ui, at| {
                            draw_entries(ui, cx, children, look, inner, picked, at);
                        });
                    });
                } else {
                    ui.menu_button(look.entry(e, false), |ui| {
                        list_scroll::list_rows(ui, e.list, opening, |ui, at| {
                            draw_entries(ui, cx, children, look, opening, picked, at);
                        });
                    });
                }
            }
            EntryKind::Command { .. }
            | EntryKind::Radio { .. }
            | EntryKind::Check { .. }
            | EntryKind::Note => {
                let r = ui.add_enabled(e.enabled(), entry_button(e, look, false, false));
                if e.chosen() {
                    *start = Some(StartRow {
                        rect: r.rect,
                        follow: false,
                    });
                }
                if let Some(uncut) = e.uncut {
                    uncut.tooltip(&r, cx);
                }
                if r.clicked()
                    && let Some(command) = e.runs()
                {
                    *picked = Some(command);
                    ui.close();
                }
            }
        }
    }
}

/// The button of an entry that is not a separator: its badge and label, and
/// at the right its shortcut, after a check mark when it is the chosen
/// radio or a check that is on, or `›` for a submenu. What is at the right is
/// weak; on the `highlighted` row (menu mode's, which the caller selects) it
/// takes the row's own text colour, `highlight_text`, for weak text does not
/// read there.
pub(super) fn entry_button<'a>(
    e: &'a Entry,
    look: &BadgeLook,
    by_keyboard: bool,
    highlighted: bool,
) -> Button<'a> {
    let shortcut = e.shortcut.as_deref().unwrap_or_default();
    let marked = match e.kind {
        EntryKind::Radio { selected: on, .. } | EntryKind::Check { checked: on, .. } => on,
        _ => false,
    };
    let right = match (&e.kind, marked, shortcut.is_empty()) {
        (EntryKind::Submenu(_), _, _) => Cow::Borrowed("›"),
        (_, true, true) => Cow::Borrowed("✔"),
        (_, true, false) => Cow::Owned(format!("✔ {shortcut}")),
        (_, false, _) => Cow::Borrowed(shortcut),
    };
    let button = Button::new(look.entry(e, by_keyboard));
    if right.is_empty() {
        button
    } else if highlighted {
        button.right_text(right)
    } else {
        button.shortcut_text(right)
    }
}

/// "title — folder" for a closed session; the re-run dialog names it so.
pub(crate) fn session_label(s: &SessionView, home: Option<&str>) -> String {
    let folder = s
        .cwd
        .as_deref()
        .map(|dir| crate::home_path::shorten(dir, home));
    titled_label(session_title(s), folder.as_deref())
}

/// [`session_label`] with the title cut to
/// [`NAME_COLUMNS`](crate::elide::NAME_COLUMNS) and the folder cut from the
/// left to [`FOLDER_COLUMNS`](crate::elide::FOLDER_COLUMNS): a Recently
/// Closed entry.
pub(crate) fn closed_label(s: &SessionView, home: Option<&str>) -> Short<'static> {
    let title = short_name(session_title(s));
    let path = s
        .cwd
        .as_deref()
        .map(|dir| crate::home_path::shorten(dir, home));
    let folder = path.as_deref().map(cut_folder_left);
    Short {
        text: Cow::Owned(titled_label(&title.text, folder.as_ref().map(|f| &*f.text))),
        cut: title.cut || folder.is_some_and(|f| f.cut),
    }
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

#[cfg(test)]
mod tests {
    use egui::vec2;
    use witty_platform::conformance::allocations;

    use super::*;
    use crate::test_frame::{HeadlessUi, settled_costs};

    #[test]
    fn a_closed_menu_costs_no_allocation() {
        let mut h = HeadlessUi::new(vec2(400.0, 300.0));
        let config = MenuConfig::new();
        let [menu, bare] = settled_costs(|| {
            let mut costs = [0; 2];
            h.frame(Vec::new(), |ui| {
                let title = || Button::new("File");
                let (_, menu) = allocations(|| {
                    title_menu(ui, title(), Opening::DOWN, &config, |_| {
                        panic!("a closed menu is drawn")
                    })
                });
                costs = [menu, allocations(|| ui.add(title())).1];
            });
            costs
        });
        assert_eq!(menu, bare, "a closed menu, its title alone");
    }
}
