//! What the pointer did to the Overview in one frame ([`Feedback`]), which
//! the drawing returns, and [`OverviewState::apply`], which turns it into
//! changes and effects once the frame is drawn: drawing writes nothing.

use egui::{Pos2, Rect};

use super::model::{GroupBy, Row, StateFilter};
use super::overlay::{Effect, Focus, OverviewState, ToolbarItem, key_of};
use super::row_text::{ROW_H, ROW2_H};
use crate::input_router::ClickCounter;

/// Where a click on the backdrop landed: the backdrop takes every click
/// the sheet's parts do not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Backdrop {
    /// Outside the sheet, on the dimmed window.
    Outside,
    /// On the preview or its heading.
    Preview,
}

/// What the pointer did in the toolbar.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ToolbarFeedback {
    /// The search box was clicked.
    pub(super) search: bool,
    /// A Group by choice was clicked.
    pub(super) group: Option<GroupBy>,
    /// A Show menu entry was picked.
    pub(super) filter: Option<StateFilter>,
    /// The Show menu's button was clicked.
    pub(super) show: bool,
    /// The Close button was clicked.
    pub(super) close: bool,
}

/// What the pointer did to the rows, and the list's metrics this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ListFeedback {
    /// The list's height on screen, in points.
    pub(super) viewport_height: f32,
    /// How far the list is scrolled, in points.
    pub(super) offset: f32,
    /// Where the selected row was drawn; `None` when it was not (scrolled
    /// away).
    pub(super) selected_rect: Option<Rect>,
    /// The row a primary press landed on, and when (egui seconds).
    pub(super) press: Option<(usize, f64)>,
    /// A primary press landed anywhere but on a row.
    pub(super) pressed_elsewhere: bool,
    /// The row a primary click (press and release) ended on.
    pub(super) clicked: Option<usize>,
    /// The row a click (either button) selects.
    pub(super) select: Option<usize>,
    /// The section whose fold was clicked.
    pub(super) fold: Option<usize>,
    /// Where a right click asked for the row menu.
    pub(super) menu_at: Option<Pos2>,
}

/// What the pointer did to the row menu.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MenuFeedback {
    /// The entry clicked.
    pub(super) picked: Option<usize>,
    /// A click landed outside the menu after its first frame.
    pub(super) clicked_elsewhere: bool,
}

/// What the pointer did to the Overview in one frame, part by part, and
/// the list's metrics: returned by the drawing, applied after it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Feedback {
    /// A click on the backdrop.
    pub(super) backdrop: Option<Backdrop>,
    /// A popup (the Show menu) was open when the backdrop was drawn: a click
    /// outside the sheet dismisses it and does nothing else.
    pub(super) popup_open: bool,
    pub(super) toolbar: ToolbarFeedback,
    pub(super) list: ListFeedback,
    /// Clear all was clicked.
    pub(super) clear_all: bool,
    pub(super) menu: MenuFeedback,
}

impl OverviewState {
    /// Carries out what the pointer did in the frame just drawn, `f`, part
    /// by part in the order they are drawn: the backdrop, the toolbar, the
    /// rows, the footer, the row menu. `has_workspace` is false in a window
    /// that shows only the Overview. Returns whether it changed anything
    /// shown: the window then repaints, so it shows without further input.
    pub(crate) fn apply(&mut self, f: Feedback, has_workspace: bool) -> bool {
        // The menu the frame drew, if any (a right click opens a new one).
        let drawn_menu = self.menu.is_some();
        let mut changed = self.apply_backdrop(f.backdrop, f.popup_open);
        changed |= self.apply_toolbar(f.toolbar);
        let opened = f.list.menu_at.is_some();
        changed |= self.apply_rows(f.list, has_workspace);
        if f.clear_all {
            self.clear_all();
            changed = true;
        }
        if drawn_menu && !opened {
            changed |= self.apply_menu(f.menu, has_workspace);
        }
        changed
    }

    /// A click outside the sheet closes the Overview unless it dismisses an
    /// open menu or popup; one on the preview moves the keyboard there.
    fn apply_backdrop(&mut self, b: Option<Backdrop>, popup_open: bool) -> bool {
        match b {
            Some(Backdrop::Outside) if self.menu.is_none() && !popup_open => {
                self.effects.push(Effect::Close);
                true
            }
            Some(Backdrop::Preview) => {
                self.focus = Focus::Preview;
                self.menu = None;
                true
            }
            _ => false,
        }
    }

    /// A click on a toolbar item moves the keyboard there.
    fn apply_toolbar(&mut self, t: ToolbarFeedback) -> bool {
        if t.search {
            self.focus = Focus::Toolbar;
            self.toolbar = ToolbarItem::Search;
        }
        if let Some(g) = t.group {
            self.set_group(g);
            self.focus = Focus::Toolbar;
            self.toolbar = ToolbarItem::GroupBy;
        }
        if t.show {
            self.focus = Focus::Toolbar;
            self.toolbar = ToolbarItem::Show;
        }
        if let Some(f) = t.filter {
            self.set_filter(f);
        }
        if t.close {
            self.effects.push(Effect::Close);
        }
        t != ToolbarFeedback::default()
    }

    /// Keeps the list's metrics, and ends the scroll request the list was
    /// drawn with. The selected row's rect stays where it was last drawn
    /// while it is scrolled away.
    fn keep_metrics(&mut self, l: &ListFeedback) {
        let unit = if self.lines.status && self.list.group == GroupBy::Status {
            ROW2_H
        } else {
            ROW_H
        };
        // Truncation is intended: a count of whole rows.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        {
            self.page = (l.viewport_height / unit).floor().max(1.0) as usize;
        }
        self.list_offset = l.offset;
        if l.selected_rect.is_some() {
            self.selected_rect = l.selected_rect;
        }
        self.scroll_to_selected = false;
    }

    /// Carries out the rows' clicks: a click selects, a double click opens,
    /// a right click opens the row menu, a click on a fold folds. A double
    /// click is counted as in a terminal pane ([`ClickCounter`]): two
    /// presses on one row within `MULTI_CLICK_SECS`, whatever came before.
    /// The rows keep their order till a press could no longer count (see
    /// `hold_rows`), so a click that drops a pin above a row does not move
    /// the row from under the second press.
    fn apply_rows(&mut self, l: ListFeedback, has_workspace: bool) -> bool {
        self.keep_metrics(&l);
        // A press anywhere but on a row ends a row's count, as a press
        // elsewhere in a pane does.
        if l.pressed_elsewhere {
            self.end_row_count();
        }
        if let Some((i, now)) = l.press {
            self.row_press = key_of(&self.rows()[i]).map(|k| (k, self.row_presses.press(now, k)));
            // A row that does nothing (a heading, a notice) ends a row's
            // count, as a press off the rows does.
            if self.row_press.is_none() {
                self.end_row_count();
            } else {
                self.hold_rows(now);
            }
        }
        // The click ends the second press of a double click on its row.
        let open = l.clicked.is_some_and(|i| {
            key_of(&self.rows()[i]).is_some_and(|k| self.row_press == Some((k, 2)))
        });
        if let Some(i) = l.fold {
            match &self.rows()[i] {
                Row::Workspace { id, .. } => {
                    let id = *id;
                    self.toggle_workspace(id);
                }
                Row::ClosedHeader { .. } => self.toggle_closed(),
                Row::QuietHeader { .. } => self.toggle_quiet(),
                _ => {}
            }
            // A fold shows at once.
            self.release_rows();
            self.focus = Focus::List;
            return true;
        }
        if let Some(i) = l.select {
            self.focus = Focus::List;
            self.select(i);
        }
        if l.menu_at.is_some() {
            self.open_menu(l.menu_at);
        } else if open && let Some(a) = self.primary_action() {
            self.choose(a, has_workspace);
        }
        l.select.is_some() || l.menu_at.is_some()
    }

    fn end_row_count(&mut self) {
        self.row_press = None;
        self.row_presses = ClickCounter::default();
        self.release_rows();
    }

    /// A click on an entry runs it; one elsewhere closes the menu. Either
    /// way the menu has been drawn: the next click elsewhere counts.
    fn apply_menu(&mut self, m: MenuFeedback, has_workspace: bool) -> bool {
        if let Some(i) = m.picked {
            self.run_menu_entry(i, has_workspace);
            true
        } else if m.clicked_elsewhere {
            self.menu = None;
            true
        } else {
            if let Some(menu) = &mut self.menu {
                menu.fresh = false;
            }
            false
        }
    }
}
