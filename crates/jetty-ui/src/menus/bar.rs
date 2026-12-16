//! The menu bar: titles, drop-downs drawn from the entries as data, and what
//! a click picks. Every title and every row of a drop-down carries its
//! letter's badge (see `hints`), drawn here as its own shapes in a slot
//! before the text, so the text never moves when the badge changes.

use std::borrow::Cow;

use egui::containers::menu::MenuConfig;
use egui::{
    Align2, Atom, AtomExt, Atoms, Button, Color32, CornerRadius, FontId, Id, Popup, Rect, Response,
    SetOpenCommand, Stroke, StrokeKind, Ui, UiKind, UiStackInfo, Vec2,
};
use jetty_protocol::SessionView;

use super::hints::{Badge, HintFacts, entry_badge, title_badge};
use super::mode::MenuBarMode;
use super::opening::Opening;
use super::overview_button::OverviewButton;
use super::tree::{Entry, EntryKind, TOP_MENUS, TopMenu};
use super::{layout, list_scroll, mode_view, submenu};
use crate::chrome::ChromeColors;
use crate::command::{Command, WindowFacts};
use crate::elide::{Short, cut_folder_left, short_name};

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
/// like any egui widget's, and the Overview button's size and the badge
/// slot are measured once and kept (see `OverviewSizes` and `BadgeSlot`).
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
        let look = BadgeLook {
            slot: BadgeSlot::of(ui),
            colors: *colors,
            facts: hints,
        };
        let mut anchor = None;
        for (i, top) in TOP_MENUS.iter().enumerate() {
            let badge = title_badge(hints, mode, i);
            // In `Bar` mode the arrows move a highlight over the titles.
            let marked = *mode == MenuBarMode::Bar && highlight == Some(i);
            let button = Button::new(look.labelled(badge, Some(top.letter), top.title));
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
/// but placed by `opening`. Returns the title's response.
fn title_menu<R>(
    ui: &mut Ui,
    button: Button<'_>,
    opening: Opening,
    config: &MenuConfig,
    content: impl FnOnce(&mut Ui) -> R,
) -> Response {
    let response = ui.add(button);
    let mut menu = Popup::menu(&response)
        .anchor(opening.anchor(&response))
        .align(opening.align());
    let id = menu.get_id();
    let open_title = Id::unique("jetty-menu-bar-open");
    if response.hovered() && !response.clicked() {
        let open = ui.data(|d| d.get_temp::<Id>(open_title));
        if open.is_some_and(|o| o != id && Popup::is_id_open(ui.ctx(), o)) {
            menu = menu.open_memory(Some(SetOpenCommand::Bool(true)));
        }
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

/// The id of menu mode's drop-down at `depth` of the open path (0: the top
/// menu), so a click can be told inside or outside.
#[must_use]
pub fn menu_popup_id(depth: usize) -> egui::Id {
    egui::Id::unique(("jetty-menu-mode", depth))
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
    draw_entries(ui, cx, entries, look, opening, &mut run);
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
/// cut shows it whole, from `cx`.
fn draw_entries(
    ui: &mut Ui,
    cx: &WindowFacts<'_>,
    entries: &[Entry],
    look: &BadgeLook,
    opening: Opening,
    picked: &mut Option<Command>,
) {
    for e in entries {
        match &e.kind {
            EntryKind::Separator => {
                ui.separator();
            }
            EntryKind::Submenu(children) => {
                if opening.is_upward() {
                    submenu::upward_submenu(ui, look.entry(e, false), opening, |ui, inner| {
                        list_scroll::list_rows(ui, e.list, inner, |ui| {
                            draw_entries(ui, cx, children, look, inner, picked);
                        });
                    });
                } else {
                    ui.menu_button(look.entry(e, false), |ui| {
                        list_scroll::list_rows(ui, e.list, opening, |ui| {
                            draw_entries(ui, cx, children, look, opening, picked);
                        });
                    });
                }
            }
            EntryKind::Command { .. }
            | EntryKind::Radio { .. }
            | EntryKind::Check { .. }
            | EntryKind::Note => {
                let r = ui.add_enabled(e.enabled(), entry_button(e, look, false, false));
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

/// The badge slot: its size, measured once per font size and pixel density
/// and kept in the context (as `OverviewSizes` keeps its measures), and the
/// letter's font. The slot is as wide as the widest letter's keycap, so
/// every badge takes the same room.
#[derive(Clone)]
pub(super) struct BadgeSlot {
    /// The keycap's box.
    size: Vec2,
    /// The letter's font.
    font: FontId,
}

/// Every letter or digit a badge shows, measured for the widest.
const KEYCAPS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
/// The letter's size beside the text's (the mockup: 10.5 px beside 13 px).
const BADGE_SCALE: f32 = 0.8;
/// Space inside the keycap, beside and above and below the letter.
const BADGE_PAD: Vec2 = egui::vec2(2.0, 1.0);
/// Room after the keycap, added to the button's own gap between its parts.
const BADGE_GAP: f32 = 2.0;
/// The keycap's corner radius.
const BADGE_RADIUS: u8 = 3;

impl BadgeSlot {
    fn of(ui: &Ui) -> Self {
        let text = egui::TextStyle::Button.resolve(ui.style());
        let key = (text.size.to_bits(), ui.ctx().pixels_per_point().to_bits());
        let id = egui::Id::unique("jetty-badge-slot");
        if let Some((k, slot)) = ui.data(|d| d.get_temp::<((u32, u32), Self)>(id))
            && k == key
            && slot.font.family == text.family
        {
            return slot;
        }
        let font = FontId::new(text.size * BADGE_SCALE, text.family);
        let painter = ui.painter();
        let measure = |c: char| {
            painter
                .layout_no_wrap(c.to_string(), font.clone(), Color32::WHITE)
                .size()
        };
        let glyph = KEYCAPS.chars().map(measure).fold(Vec2::ZERO, Vec2::max);
        let height = glyph.y + 2.0 * BADGE_PAD.y;
        let slot = Self {
            size: egui::vec2((glyph.x + 2.0 * BADGE_PAD.x).max(height), height),
            font,
        };
        ui.data_mut(|d| d.insert_temp(id, (key, slot.clone())));
        slot
    }
}

/// What a badge is drawn with: the slot, the chrome's colours and the facts
/// that decide each badge.
#[derive(Clone)]
pub(super) struct BadgeLook {
    slot: BadgeSlot,
    colors: ChromeColors,
    facts: HintFacts,
}

impl BadgeLook {
    /// `label` after the badge `badge` of `letter`. With no letter, a badge
    /// that shows keeps its room empty, so the label lines up with its
    /// neighbours'.
    fn labelled<'a>(&self, badge: Badge, letter: Option<char>, label: &'a str) -> Atoms<'a> {
        let room = egui::vec2(self.slot.size.x + BADGE_GAP, self.slot.size.y);
        let mut atoms = Atoms::new(label);
        let lit = match (badge, letter) {
            (Badge::None, _) => return atoms,
            (Badge::Space, _) | (_, None) => {
                atoms.push_left(Atom::default().atom_size(room));
                return atoms;
            }
            (Badge::Lit, Some(_)) => true,
            (Badge::Faint, Some(_)) => false,
        };
        let cap = letter.map_or(' ', |l| l.to_ascii_uppercase());
        let look = self.clone();
        atoms.push_left(Atom::paint(room, move |ui, args| {
            look.paint(ui, args.rect, cap, lit, args.fallback_text_color);
        }));
        atoms
    }

    /// An entry's badge and label in a menu opened `by_keyboard` or with the
    /// mouse ([`entry_badge`]).
    pub(super) fn entry<'a>(&self, e: &'a Entry, by_keyboard: bool) -> Atoms<'a> {
        let badge = entry_badge(self.facts, by_keyboard, e.enabled());
        self.labelled(badge, e.letter, &e.label)
    }

    /// Paints the keycap of `cap` at the left of `rect`. Lit: the `hint_lit`
    /// fill, a `hint_lit_edge` border and a `strong` letter. Faint: no fill,
    /// a `hint_edge` outline and a `dim` letter, `text` while its widget is
    /// hovered or open (its own text then turns from `text` to `strong`, and
    /// `dim` is not guarded on those fills), `highlight_text` on a highlighted
    /// row, whose own text it is.
    fn paint(&self, ui: &Ui, rect: Rect, cap: char, lit: bool, widget_text: Color32) {
        let c = &self.colors;
        let (fill, edge, ink) = if lit {
            (c.hint_lit, c.hint_lit_edge, c.strong)
        } else if widget_text == c.highlight_text {
            // Where `text` or `strong` is the same colour it reads too.
            (Color32::TRANSPARENT, c.hint_edge, c.highlight_text)
        } else if widget_text == c.text {
            // Relies on `strong` differing from `text` on every scheme
            // (`chrome` tests `strong_and_text_tell_the_widget_states_apart`).
            (Color32::TRANSPARENT, c.hint_edge, c.dim)
        } else {
            (Color32::TRANSPARENT, c.hint_edge, c.text)
        };
        let size = self.slot.size;
        let keycap = Rect::from_min_size(rect.left_center() - egui::vec2(0.0, size.y / 2.0), size);
        let painter = ui.painter();
        painter.rect(
            keycap,
            CornerRadius::same(BADGE_RADIUS),
            fill,
            Stroke::new(1.0, edge),
            StrokeKind::Inside,
        );
        painter.text(
            keycap.center(),
            Align2::CENTER_CENTER,
            cap,
            self.slot.font.clone(),
            ink,
        );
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
pub(crate) fn closed_label(s: &SessionView) -> Short<'static> {
    let title = short_name(session_title(s));
    let folder = s.cwd.as_deref().map(cut_folder_left);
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
