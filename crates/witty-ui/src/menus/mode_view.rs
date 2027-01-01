//! Menu mode's drawing after the bar's titles: a breadcrumb, and the open
//! path as drop-downs anchored under or beside their parents, with the
//! highlight and every entry's letter lit (a disabled one's faint).
//! Everything here is built only while menu mode is on. The shortcuts
//! dialog's keycaps ([`keycap_format`]) live here too.

use egui::style::StyleModifier;
use egui::text::TextFormat;
use egui::{Align, Color32, CornerRadius, Layout, Margin, Popup, PopupAnchor, Stroke, Ui};

use super::badge::BadgeLook;
use super::bar::{MenuPick, entry_button, menu_entries, menu_popup_id};
use super::list_scroll::{StartRow, list_rows, to_bring_in_view};
use super::opening::Opening;
use crate::command::WindowFacts;
use crate::menus::tree::{Entry, EntryKind, TOP_MENUS};

/// The least width of a drop-down, so short menus do not look cramped.
const MIN_MENU_WIDTH: f32 = 180.0;

/// Menu mode's part of the bar, drawn after its titles: the breadcrumb of
/// the open path, then its drop-downs, the first under the open title
/// (`anchor`).
pub(super) fn keyboard_path(
    ui: &mut Ui,
    cx: &WindowFacts<'_>,
    open: &OpenPath<'_>,
    anchor: Option<PopupAnchor>,
    picked: &mut Option<MenuPick>,
) {
    let root = open
        .path
        .first()
        .and_then(|&i| TOP_MENUS.get(i))
        .map(|top| menu_entries(top, cx));
    ui.weak(breadcrumb(open.path, root.as_deref()));
    if let (Some(anchor), Some(root)) = (anchor, &root) {
        draw_open_path(ui, cx, root, open, anchor, picked);
    }
}

/// What menu mode's open path is drawn with.
pub(super) struct OpenPath<'a> {
    /// The open path ([`MenuBarMode::Open`](crate::menus::mode::MenuBarMode::Open)); empty at the bar.
    pub path: &'a [usize],
    /// The highlighted entry of the deepest level.
    pub highlight: Option<usize>,
    /// The drop-downs' style.
    pub style: &'a StyleModifier,
    /// The entries' badges.
    pub look: &'a BadgeLook,
    /// Where the bar opens its menus.
    pub opening: Opening,
}

/// One open level's place in the path.
#[derive(Clone, Copy)]
struct Level {
    /// Its depth (0: the top menu).
    depth: usize,
    /// The entry highlighted: the one whose submenu is open, else the
    /// highlight.
    marked: Option<usize>,
    /// The entry whose submenu is open, if any.
    child: Option<usize>,
    /// It lists what the window has, so it scrolls.
    list: bool,
}

/// "Tab ›" or "Tab › New Tab with Profile ›" for an open path; a hint in
/// the bar.
fn breadcrumb(path: &[usize], root: Option<&[Entry]>) -> String {
    let Some(top) = path.first().and_then(|&i| TOP_MENUS.get(i)) else {
        return "Menus: press a letter, Esc to leave".to_owned();
    };
    let mut text = format!("{} ›", top.title);
    let mut level = root.unwrap_or_default();
    for &i in &path[1..] {
        let Some(e) = level.get(i) else { break };
        text.push(' ');
        text.push_str(&e.label);
        text.push_str(" ›");
        level = match &e.kind {
            EntryKind::Submenu(children) => children,
            _ => &[],
        };
    }
    text
}

/// Draws one drop-down per level of `path`: the top menu under its title,
/// each submenu beside its entry (from a bar at the window's bottom, the
/// top menu above its title and each submenu ending on its entry's bottom).
/// The deepest level shows `highlight`; the levels above it mark the entry
/// whose submenu is open. A list's level scrolls, its marked entry kept in
/// view.
fn draw_open_path(
    ui: &Ui,
    cx: &WindowFacts<'_>,
    root: &[Entry],
    open: &OpenPath<'_>,
    anchor: PopupAnchor,
    picked: &mut Option<MenuPick>,
) {
    let OpenPath {
        path,
        highlight,
        style,
        look,
        mut opening,
    } = *open;
    let mut level = root;
    let mut list = false;
    let mut anchor = anchor;
    let mut align = opening.align();
    for depth in 0..path.len() {
        let child = path.get(depth + 1).copied();
        let at = Level {
            depth,
            marked: child.or(highlight),
            child,
            list,
        };
        // From a bar that opens upward a submenu falls back only to its
        // mirror image on the left: egui's other alignments, its default,
        // reach below the entry. A top menu and a top bar's submenus keep
        // egui's.
        let mirror = [align.flipped_x()];
        let mut popup = Popup::new(
            menu_popup_id(&path[..=depth]),
            ui.ctx().clone(),
            anchor,
            ui.layer_id(),
        )
        .align(align);
        if depth > 0 && opening.is_upward() {
            popup = popup.align_alternatives(&mirror);
        }
        let shown = popup
            .style(style.clone())
            .layout(Layout::top_down_justified(Align::Min))
            .show(|ui| {
                ui.set_min_width(MIN_MENU_WIDTH);
                list_rows(ui, list, opening, |ui, start| {
                    draw_level(ui, cx, level, look, at, picked, start)
                })
            });
        let (Some(child), Some(Some((child_anchor, child_bottom)))) =
            (child, shown.map(|r| r.inner))
        else {
            break;
        };
        let Some((EntryKind::Submenu(children), child_list)) =
            level.get(child).map(|e| (&e.kind, e.list))
        else {
            break;
        };
        level = children;
        list = child_list;
        anchor = child_anchor;
        align = opening.submenu_align();
        opening = opening.beside(child_bottom);
    }
}

/// The entries of the open level `at`, its marked entry highlighted (kept
/// in view when the level is a scrolling list). A click runs an entry or
/// opens a submenu, as its letter does; a disabled entry or a note takes no
/// click. An entry whose name was cut shows it whole, from `cx`, while the
/// mouse rests on it. Leaves in `start` the marked entry, or with none the
/// chosen radio entry, for a list to open at. Returns where the entry whose
/// submenu is open is, to anchor it, and its bottom.
fn draw_level(
    ui: &mut Ui,
    cx: &WindowFacts<'_>,
    entries: &[Entry],
    look: &BadgeLook,
    at: Level,
    picked: &mut Option<MenuPick>,
    start: &mut Option<StartRow>,
) -> Option<(PopupAnchor, f32)> {
    let Level {
        depth,
        marked,
        child,
        list,
    } = at;
    let mut child_anchor = None;
    for (i, e) in entries.iter().enumerate() {
        let selected = marked == Some(i);
        let r = if matches!(e.kind, EntryKind::Separator) {
            ui.separator()
        } else {
            let button = entry_button(e, look, true, selected).selected(selected);
            ui.add_enabled(e.enabled(), button)
        };
        if let Some(uncut) = e.uncut {
            uncut.tooltip(&r, cx);
        }
        if r.clicked() {
            match (&e.kind, e.runs()) {
                (EntryKind::Submenu(_), _) => {
                    *picked = Some(MenuPick::OpenSubmenu { depth, index: i });
                }
                (_, Some(command)) => *picked = Some(MenuPick::Run(command)),
                (_, None) => {}
            }
        }
        if child == Some(i) {
            child_anchor = Some((PopupAnchor::from(&r), r.interact_rect.max.y));
        }
        if selected || (marked.is_none() && e.chosen()) {
            *start = Some(StartRow {
                rect: r.rect,
                follow: list && selected && to_bring_in_view(ui, depth, i, &r),
            });
        }
    }
    child_anchor
}

/// The box around a key: the keycap fill (a text field's, which chrome text
/// reads on), a rounded 1 pt outline, and the text color of the widget it
/// sits in. The shortcuts dialog's keycaps (the menus draw their badges as
/// shapes, `badge`'s `BadgeLook`).
pub(crate) fn keycap_format(ui: &Ui) -> TextFormat {
    let visuals = ui.visuals();
    TextFormat {
        font_id: egui::TextStyle::Button.resolve(ui.style()),
        color: Color32::PLACEHOLDER,
        background: visuals.text_edit_bg_color(),
        background_margin: Margin::symmetric(3, 0),
        background_corner_radius: CornerRadius::same(3),
        background_stroke: Stroke::new(1.0, visuals.weak_text_color()),
        ..TextFormat::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::Command;

    #[test]
    fn breadcrumb_follows_the_open_path() {
        let root = vec![
            Entry::command("New Tab", Command::NewTab),
            Entry::submenu(
                "New Tab with Profile",
                vec![Entry::command("Shell", Command::NewTabWith(0))],
            ),
        ];
        assert_eq!(breadcrumb(&[], None), "Menus: press a letter, Esc to leave");
        assert_eq!(breadcrumb(&[3], Some(&root)), "Tab ›");
        assert_eq!(
            breadcrumb(&[3, 1], Some(&root)),
            "Tab › New Tab with Profile ›"
        );
        // A stale path stops where it leads nowhere.
        assert_eq!(breadcrumb(&[3, 7], Some(&root)), "Tab ›");
    }
}
