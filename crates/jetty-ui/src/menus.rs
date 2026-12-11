//! The menu bar and the right-click menus of tabs, panes and the scratch
//! terminal (spec §6.3). Menus only report the [`Command`] the user picked;
//! the app carries it out.
//!
//! The bar's menus are arranged by noun: File, Edit, Pane, Tab,
//! Workspace, Help. Each is built as [`Entry`] data by [`menu_entries`], with
//! chord letters from [`crate::menu_tree`], and drawn from that data. Menu
//! mode ([`crate::menu_keys`]) draws the same entries with key badges.

use egui::text::{LayoutJob, TextFormat};
use egui::{Atom, Button, Checkbox, Color32, RadioButton, RichText, Stroke, Ui};
use jetty_protocol::{SessionView, SplitDir, StatusView, WireName};

use crate::chrome::{ChromeColors, MenuStyles};
use crate::command::{
    Command, CommandId, Offer, PanelItem, SwitcherEntry, WindowFacts, WorkspaceChoice,
};
use crate::menu_keys::MenuBarMode;
use crate::menu_tree::{Entry, EntryKind, TOP_MENUS, TopMenu, assign_letters, letter_span};
use crate::workspaces::entry_label;

mod entries;
mod keyboard;

pub(crate) use keyboard::keycap_format;

/// The Overview button at the bar's right end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OverviewButton {
    /// Terminals that need the user (the badge); 0 draws no badge.
    pub count: u32,
    /// The Overview is open (the button is drawn pressed).
    pub open: bool,
    /// Draw the button. False in a window with no workspace, where the
    /// Overview is all the window shows and the button would close it.
    pub shown: bool,
}

/// The badge's text: nothing for 0, the count up to 99, then `99+`.
#[must_use]
pub fn badge_text(count: u32) -> Option<String> {
    match count {
        0 => None,
        1..=99 => Some(count.to_string()),
        _ => Some("99+".to_owned()),
    }
}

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
            keyboard::keyboard_bar(ui, cx, mode, highlight, &styles, &mut picked);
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

/// The height of a menu button: its text plus the button padding.
fn overview_height(ui: &Ui) -> f32 {
    let text = ui.text_style_height(&egui::TextStyle::Button);
    (text + ui.spacing().button_padding.y * 2.0).max(ui.spacing().interact_size.y)
}

/// The badge text's colour: the chrome background or strong text, whichever
/// contrasts more with the Needs-you marker's colour (the background alone
/// is unreadable on a light scheme), else black or white.
fn badge_text_color(colors: &ChromeColors, marker: Color32) -> Color32 {
    let ratio = |c: Color32| crate::chrome::contrast32(c, marker);
    let best = if ratio(colors.bg) >= ratio(colors.strong) {
        colors.bg
    } else {
        colors.strong
    };
    if ratio(best) >= crate::chrome::MIN_CONTRAST {
        return best;
    }
    // A scheme whose colours both sit near the marker's (solarized-light).
    if ratio(Color32::BLACK) >= ratio(Color32::WHITE) {
        Color32::BLACK
    } else {
        Color32::WHITE
    }
}

/// The Overview button's measurements: the label's and the badge pill's
/// sizes, measured once per font size, pixel density and count and kept in
/// the context (as `new_button` keeps its halves), so the bar does not lay
/// them out twice a frame to see whether the button fits. Galleys are not
/// kept: they point into egui's font atlas, which egui rebuilds when it
/// fills (epaint `Fonts::begin_pass`), and painting goes through egui's
/// own galley cache.
#[derive(Clone, Copy)]
struct OverviewSizes {
    label: egui::Vec2,
    pill: Option<egui::Vec2>,
}

/// The Overview button's label.
const OVERVIEW: &str = "Overview";
/// Space inside the badge's pill.
const PILL_PAD: egui::Vec2 = egui::vec2(6.0, 1.0);
/// Space between the Overview label and its badge.
const BADGE_GAP: f32 = 6.0;

/// The badge's font.
fn badge_font() -> egui::FontId {
    crate::chrome::medium(11.0)
}

impl OverviewSizes {
    fn of(ui: &Ui, count: u32) -> Self {
        let font = egui::TextStyle::Button.resolve(ui.style());
        let key = (
            font.size.to_bits(),
            ui.ctx().pixels_per_point().to_bits(),
            count,
        );
        let id = egui::Id::unique("jetty-overview-button");
        if let Some((k, sizes)) = ui.data(|d| d.get_temp::<((u32, u32, u32), Self)>(id))
            && k == key
        {
            return sizes;
        }
        let painter = ui.painter();
        let measure =
            |text: String, font| painter.layout_no_wrap(text, font, Color32::WHITE).size();
        let sizes = Self {
            label: measure(OVERVIEW.to_owned(), font),
            pill: badge_text(count).map(|text| measure(text, badge_font()) + PILL_PAD * 2.0),
        };
        ui.data_mut(|d| d.insert_temp(id, (key, sizes)));
        sizes
    }

    /// The button's width: the label, the badge and the button padding.
    fn width(&self, ui: &Ui) -> f32 {
        let content = self.label.x + self.pill.map_or(0.0, |p| BADGE_GAP + p.x);
        content + ui.spacing().button_padding.x * 2.0
    }
}

/// Draws the Overview button and its badge; true when clicked.
fn overview_button(
    ui: &mut Ui,
    colors: &ChromeColors,
    overview: OverviewButton,
    sizes: OverviewSizes,
) -> bool {
    // The menu bar's button padding, so the label lines up with the titles.
    let pad = ui.spacing().button_padding;
    let marker = crate::status::marker(StatusView::NeedsYou).map_or(colors.text, |m| m.color);
    let height = overview_height(ui);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(sizes.width(ui), height), egui::Sense::click());
    let count = overview.count;
    response.widget_info(|| {
        let label = match (count, badge_text(count)) {
            (1, _) => "Overview, 1 terminal needs you".to_owned(),
            (_, Some(n)) => format!("Overview, {n} terminals need you"),
            (_, None) => OVERVIEW.to_owned(),
        };
        egui::WidgetInfo::labeled(egui::Role::Button, true, label)
    });
    let fill = if overview.open {
        colors.active
    } else if response.hovered() {
        colors.hover
    } else {
        Color32::TRANSPARENT
    };
    // Like the menu titles: strong when hovered or open.
    let ink = if overview.open || response.hovered() {
        colors.strong
    } else {
        colors.text
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 6.0, fill);
    let font = egui::TextStyle::Button.resolve(ui.style());
    let x = rect.left() + pad.x;
    painter.text(
        egui::pos2(x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        OVERVIEW,
        font,
        ink,
    );
    // Only a non-zero count lays out a badge.
    if let (Some(text), Some(size)) = (badge_text(count), sizes.pill) {
        let at = egui::pos2(
            x + sizes.label.x + BADGE_GAP,
            rect.center().y - size.y / 2.0,
        );
        let pill_rect = egui::Rect::from_min_size(at, size);
        painter.rect_filled(pill_rect, size.y / 2.0, marker);
        let ink = badge_text_color(colors, marker);
        let galley = painter.layout_no_wrap(text, badge_font(), ink);
        painter.galley(pill_rect.min + PILL_PAD, galley, ink);
    }
    response.clicked()
}

/// The entries of the level `path` opens (see
/// [`MenuBarMode::Open`](crate::menu_keys::MenuBarMode::Open)): the top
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
    let mut entries = entries::build(entries::layout(menu.id), cx);
    assign_letters(&mut entries);
    entries
}

/// Draws `entries` into a menu opened with the mouse, recording the
/// command picked as a [`MenuPick::Run`].
fn draw_menu(ui: &mut Ui, entries: &[Entry], picked: &mut Option<MenuPick>) {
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
                ui.menu_button(entry_text(ui, e), |ui| draw_entries(ui, children, picked));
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

/// A submenu of a context menu, styled like the menu it opens from: egui
/// gives a context menu's submenus its own menu style otherwise.
fn submenu(ui: &mut Ui, label: &str, styles: &MenuStyles, add_contents: impl FnOnce(&mut Ui)) {
    egui::containers::menu::SubMenuButton::new(label)
        .config(styles.config())
        .ui(ui, add_contents);
}

/// The destinations of a move: every workspace but this window's, then New
/// Workspace. Returns the one picked, if any.
fn workspace_choices(ui: &mut Ui, workspaces: &[SwitcherEntry]) -> Option<WorkspaceChoice> {
    let mut picked = None;
    let mut others = workspaces.iter().filter(|e| !e.here).peekable();
    let any = others.peek().is_some();
    for e in others {
        if ui.button(entry_label(e)).clicked() {
            picked = Some(WorkspaceChoice::Existing(e.id));
        }
    }
    if any {
        ui.separator();
    }
    if ui.button("New Workspace").clicked() {
        picked = Some(WorkspaceChoice::New);
    }
    picked
}

fn append(job: &mut LayoutJob, text: &str, format: &TextFormat) {
    if !text.is_empty() {
        job.append(text, 0.0, format.clone());
    }
}

/// The label of an activity panel's menu item: its spec's, saying so when
/// the panel is open but its terminal is too narrow to show it.
fn panel_item_label(panel: PanelItem) -> String {
    let label = CommandId::ToggleActivityPanel.spec().label;
    if panel.open && panel.too_narrow {
        format!("{label} (terminal too narrow)")
    } else {
        label.to_owned()
    }
}

/// Split the focused pane with the profile at `index` (the rows of Split
/// with Profile, in the bar and the pane menu); `None` with no focused pane
/// or no workspace. Always to the right.
fn split_with_profile(cx: &WindowFacts<'_>, index: usize) -> Option<Command> {
    cx.focused
        .filter(|_| cx.has_workspace)
        .map(|t| Command::SplitWith(t, SplitDir::Right, index))
}

/// A row of a context menu.
#[derive(Clone, Copy)]
enum Row {
    /// A table command, by its context-menu text (its spec's `short`, else
    /// its label): left out when not offered, disabled when it cannot act.
    Command(CommandId),
    /// The target terminal's activity panel, checked while it is open.
    ActivityPanel,
    /// A line between groups.
    Separator,
    /// A submenu: split the target pane with each profile.
    SplitWithProfile,
    /// A submenu: where the target tab can move (disabled for a window's
    /// only tab).
    MoveTabToWorkspace,
    /// A submenu: where the target pane can move (disabled for a
    /// workspace's only terminal).
    MovePaneToWorkspace,
}

use CommandId as C;
use Row::{Command as Id, Separator as Sep};

/// The tab menu: close, close the others, rename, move; its focused
/// terminal's activity panel.
const TAB_MENU: &[Row] = &[
    Id(C::CloseTab),
    Id(C::CloseOtherTabs),
    Id(C::RenameTab),
    Id(C::MoveTabToNewWindow),
    Row::MoveTabToWorkspace,
    Sep,
    Row::ActivityPanel,
];

/// The pane menu: copy and paste; split; promote and move; its activity
/// panel; close.
const PANE_MENU: &[Row] = &[
    Id(C::Copy),
    Id(C::Paste),
    Sep,
    Id(C::SplitRight),
    Id(C::SplitDown),
    Row::SplitWithProfile,
    Id(C::PromotePane),
    Row::MovePaneToWorkspace,
    Row::ActivityPanel,
    Sep,
    Id(C::ClosePane),
];

/// The scratch terminal's menu: copy and paste; promote it, hide it.
const SCRATCH_MENU: &[Row] = &[
    Id(C::Copy),
    Id(C::Paste),
    Sep,
    Id(C::PromoteScratch),
    Id(C::ToggleScratch),
];

/// Draws a context menu's `rows` for the facts `cx` aims at what was
/// clicked; `styles` style its submenus. Returns the command picked.
fn context_menu(
    ui: &mut Ui,
    rows: &[Row],
    cx: &WindowFacts<'_>,
    styles: &MenuStyles,
) -> Option<Command> {
    let mut picked = None;
    for row in rows {
        match *row {
            Row::Command(id) => {
                let Some(Offer { spec, command }) = id.offer(cx) else {
                    continue;
                };
                let text = spec.short.unwrap_or(spec.label);
                if ui
                    .add_enabled(command.is_some(), Button::new(text))
                    .clicked()
                {
                    picked = command;
                }
            }
            Row::ActivityPanel => {
                let Some(Offer { command, .. }) = C::ToggleActivityPanel.offer(cx) else {
                    continue;
                };
                let panel = cx.activity_panel;
                let mut checked = panel.open;
                let check = Checkbox::new(&mut checked, panel_item_label(panel));
                if ui.add_enabled(command.is_some(), check).clicked() {
                    ui.close();
                    picked = command;
                }
            }
            Row::Separator => {
                ui.separator();
            }
            Row::SplitWithProfile => submenu(ui, "Split with Profile", styles, |ui| {
                for (i, p) in cx.profiles.iter().enumerate() {
                    let command = split_with_profile(cx, i);
                    let text = crate::profiles::item_text(p);
                    if ui
                        .add_enabled(command.is_some(), Button::new(text))
                        .clicked()
                    {
                        picked = command;
                    }
                }
            }),
            Row::MoveTabToWorkspace => {
                let tab = cx.movable_tab();
                ui.add_enabled_ui(tab.is_some(), |ui| {
                    submenu(ui, "Move to Workspace", styles, |ui| {
                        let choice = workspace_choices(ui, cx.workspaces);
                        if let (Some(i), Some(c)) = (tab, choice) {
                            picked = Some(Command::MoveTabToWorkspace(i, c));
                        }
                    });
                });
            }
            Row::MovePaneToWorkspace => {
                let pane = cx.movable_pane();
                ui.add_enabled_ui(pane.is_some(), |ui| {
                    submenu(ui, "Move Pane to Workspace", styles, |ui| {
                        let choice = workspace_choices(ui, cx.workspaces);
                        if let (Some(t), Some(c)) = (pane, choice) {
                            picked = Some(Command::MovePaneToWorkspace(t, c));
                        }
                    });
                });
            }
        }
    }
    picked
}

/// The right-click menu of a tab, for the facts aimed at it (`active_tab`
/// the tab, `focused` its focused terminal). Move to New Window is left out
/// in single window mode; what needs a second tab is disabled.
pub fn tab_menu(ui: &mut Ui, facts: &WindowFacts<'_>, styles: &MenuStyles) -> Option<Command> {
    context_menu(ui, TAB_MENU, facts, styles)
}

/// The right-click menu of a pane, for the facts aimed at it (`focused` and
/// `key_target` the pane). Promote Pane to Tab is disabled for its tab's
/// only terminal, Move Pane to Workspace for its workspace's.
pub fn pane_menu(ui: &mut Ui, facts: &WindowFacts<'_>, styles: &MenuStyles) -> Option<Command> {
    context_menu(ui, PANE_MENU, facts, styles)
}

/// The right-click menu of the scratch terminal (no activity panel), for
/// the facts aimed at it (`key_target` the scratch terminal).
pub fn scratch_menu(ui: &mut Ui, facts: &WindowFacts<'_>, styles: &MenuStyles) -> Option<Command> {
    context_menu(ui, SCRATCH_MENU, facts, styles)
}

/// A name typed for a tab or a workspace: trimmed and cut to what the server
/// accepts ([`MAX_TITLE`](jetty_protocol::MAX_TITLE) chars). Empty means "no name".
#[must_use]
pub fn cut_name(text: &str) -> WireName {
    WireName::cut(text.trim())
}

/// "title — folder" for a Recently Closed entry.
pub(crate) fn session_label(s: &SessionView) -> String {
    let title = if s.title.is_empty() {
        "(untitled)"
    } else {
        s.title.as_str()
    };
    match &s.cwd {
        Some(cwd) if !cwd.is_empty() => format!("{title} — {cwd}"),
        _ => title.to_owned(),
    }
}

#[cfg(test)]
mod tests;
