//! What the pointer did to the Overview in one frame ([`Feedback`]), which
//! the drawing returns, and [`OverviewState::apply`], which turns it into
//! changes and effects once the frame is drawn: drawing writes nothing.
//!
//! Logic only, tested without a window: `apply` and its parts are
//! `OverviewState`'s methods, which reach its parts through `overlay`'s.

use egui::{Pos2, Rect};
use witty_config::WindowMode;

use super::overlay::{Effect, KeyboardAt, OverviewState};
use super::overlay_types::ToolbarItem;
use super::row_types::{Row, StateFilter};
use super::toolbar::Tab;

/// What the window tells the Overview at each call, read from the window when
/// the call is made so a settings change reaches an open Overview. The shell
/// builds it from the sources [`WindowFacts`](crate::command::WindowFacts)
/// reads: whether the window has a workspace, and `[workspaces] window_mode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OverviewFacts {
    /// False in a window that shows only the Overview.
    pub(crate) has_workspace: bool,
    /// The window mode: single window mode offers no Move to New Window.
    pub(crate) window_mode: WindowMode,
}

impl OverviewFacts {
    /// Whether this window offers Move to New Window.
    pub(crate) fn opens_windows(self) -> bool {
        crate::command::opens_windows(self.window_mode)
    }
}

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
    /// An Overview tab was clicked.
    pub(super) tab: Option<Tab>,
    /// A Show menu entry was picked.
    pub(super) filter: Option<StateFilter>,
    /// The Show menu's button was clicked.
    pub(super) show: bool,
    /// The Close button was clicked.
    pub(super) close: bool,
    /// Where the search box and its caret were drawn, while the keys are in
    /// it: the platform's input method is told.
    pub(super) caret: Option<(Rect, Rect)>,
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
    /// The selected row's widget, when it was drawn and the keys are on it.
    pub(super) focused_row: Option<egui::Id>,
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
    /// A click landed outside the menu after its first frame (see
    /// `RowMenu::fresh`).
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

impl Feedback {
    /// The row that the keys are on, for a screen reader to take as focused.
    pub(crate) fn focused_row(&self) -> Option<egui::Id> {
        self.list.focused_row
    }

    /// Where the search box and its caret were drawn, while the keys are in
    /// it.
    pub(crate) fn search_caret(&self) -> Option<(Rect, Rect)> {
        self.toolbar.caret
    }
}

impl OverviewState {
    /// Carries out what the pointer did in the frame just drawn, `f`, part
    /// by part in the order they are drawn: the backdrop, the toolbar, the
    /// rows, the footer, the row menu. `facts.has_workspace` is false in a
    /// window that shows only the Overview. Returns whether it changed anything
    /// shown: the window then repaints, so it shows without further input.
    pub(crate) fn apply(&mut self, f: Feedback, facts: OverviewFacts) -> bool {
        // The menu the frame drew, if any.
        let drawn_menu = self.menu().is_some();
        let mut changed = self.apply_backdrop(f.backdrop, f.popup_open);
        changed |= self.apply_toolbar(f.toolbar);
        // A right click on a row asks for that row's menu, which replaces
        // the drawn one (a row that offers nothing leaves it): `f.menu` is
        // about the drawn menu, which may have seen the right click as a
        // click elsewhere, so it is not applied. A new menu is not drawn yet
        // (`RowMenu::fresh`): the next frame's feedback is its first.
        let asked_for_menu = f.list.menu_at.is_some();
        changed |= self.apply_rows(f.list, facts);
        if let (Some(m), Some(row)) = (self.menu_mut(), f.list.selected_rect) {
            m.follow_row(row);
        }
        if f.clear_all {
            self.clear_all();
            changed = true;
        }
        if drawn_menu && !asked_for_menu {
            changed |= self.apply_menu(f.menu, facts);
        }
        changed
    }

    /// A click outside the sheet closes the Overview unless it dismisses an
    /// open menu or popup; one on the preview moves the keyboard there.
    fn apply_backdrop(&mut self, b: Option<Backdrop>, popup_open: bool) -> bool {
        match b {
            Some(Backdrop::Outside) if self.menu().is_none() && !popup_open => {
                self.push_effect(Effect::Close);
                true
            }
            Some(Backdrop::Preview) => {
                self.move_keyboard(KeyboardAt::Preview);
                self.close_menu();
                true
            }
            _ => false,
        }
    }

    /// A click on a toolbar item moves the keyboard there.
    fn apply_toolbar(&mut self, t: ToolbarFeedback) -> bool {
        if t.search {
            self.keyboard_to_toolbar(ToolbarItem::Search);
        }
        match t.tab {
            Some(Tab::List(g)) => self.select_tab(g),
            Some(Tab::Manage) => {
                self.leave_for(witty_config::Action::WorkspaceManager);
            }
            Some(Tab::Messages) => {
                self.leave_for(witty_config::Action::AgentMessages);
            }
            None => {}
        }
        if t.show {
            self.keyboard_to_toolbar(ToolbarItem::Show);
        }
        if let Some(f) = t.filter {
            self.set_filter(f);
        }
        if t.close {
            self.push_effect(Effect::Close);
        }
        t != ToolbarFeedback::default()
    }

    /// Carries out the rows' clicks: a click selects, a double click opens,
    /// a right click opens the row menu, a click on a fold folds. A double
    /// click is counted as in a terminal pane ([`ClickCounter`]): two
    /// presses on one row within `MULTI_CLICK_SECS`, whatever came before.
    /// The rows keep their order till a press could no longer count (see
    /// `ListState::press`), so a click that drops a pin above a row does not
    /// move the row from under the second press.
    fn apply_rows(&mut self, l: ListFeedback, facts: OverviewFacts) -> bool {
        let open = self.count_clicks(&l);
        if let Some(i) = l.fold {
            match &self.list().entries()[i].row {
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
            self.move_keyboard(KeyboardAt::List);
            return true;
        }
        if let Some(i) = l.select {
            self.move_keyboard(KeyboardAt::List);
            self.select(i);
        }
        if l.menu_at.is_some() {
            self.open_menu(l.menu_at, facts);
        } else if open && let Some(a) = self.primary_action() {
            self.choose(a, facts);
        }
        l.select.is_some() || l.menu_at.is_some()
    }
}
