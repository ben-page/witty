//! The overlay's list: its selection and what follows it (the preview, the
//! row menu), the clicks on its rows, its filter, grouping, layout, folds
//! and lines. A child of `overlay`, so it reaches the state's private fields
//! without widening them.

use std::time::Duration;

use witty_config::RowLayout;
use witty_core::OverviewLayout;
use witty_protocol::{ClientMsg, WorkspaceId};

use super::OverviewState;
use crate::overview::feedback::ListFeedback;
use crate::overview::list_state::key_of;
use crate::overview::model::select_next;
use crate::overview::overlay_types::{Effect, ToolbarItem};
use crate::overview::row_types::{GroupBy, ListOptions, Row, StateFilter};

impl OverviewState {
    /// Ends a click sequence's hold: the next refresh rebuilds what waited
    /// (a press elsewhere, a fold, a key, the window hidden).
    pub(crate) fn release_rows(&mut self) {
        self.list.release_rows();
    }

    /// Ends the hold once a press at `now` (egui seconds) could no longer
    /// continue its click sequence, and returns how long a rebuild that
    /// waits for it still waits.
    pub(crate) fn rows_held(&mut self, now: f64) -> Option<Duration> {
        self.list.rows_held(now)
    }

    /// The selected row.
    pub(crate) fn selected_row(&self) -> Option<&Row> {
        self.list.selected_row()
    }

    /// Selects row `i` if it can be selected (terminals, workspaces, closed
    /// sessions): the preview follows.
    pub(crate) fn select(&mut self, i: usize) {
        if self.list.select(i) {
            self.follow_list();
        }
    }

    /// Takes the list's part of what the pointer did (see
    /// [`ListState::press`](crate::overview::list_state::ListState::press)): its metrics, a press anywhere but on a row
    /// ending a row's count, as a press elsewhere in a pane does, and a
    /// press on a row. Returns whether the click ended the second press of
    /// a double click on its row.
    pub(in crate::overview) fn count_clicks(&mut self, l: &ListFeedback) -> bool {
        self.list.keep_metrics(l);
        if l.pressed_elsewhere {
            self.list.end_row_count();
        }
        if let Some((i, now)) = l.press {
            self.list.press(i, now);
        }
        l.clicked.is_some_and(|i| self.list.double_clicked(i))
    }

    pub(in crate::overview) fn move_selection(&mut self, delta: isize) {
        if let Some(i) = select_next(self.list.rows(), self.list.selected(), delta) {
            self.select(i);
        }
    }

    /// Moves the selection a page, `forward` or back (see
    /// [`ListState::page_target`](crate::overview::list_state::ListState::page_target)).
    pub(in crate::overview) fn page_selection(&mut self, forward: bool) {
        if let Some(i) = self.list.page_target(forward) {
            self.select(i);
        }
    }

    /// Follows the list's selection: a row menu whose row is no longer
    /// selected closes, and the preview points at the selected terminal.
    pub(super) fn follow_list(&mut self) {
        let key = self.list.selected_row().and_then(key_of);
        if self.menu.as_ref().is_some_and(|m| Some(m.row()) != key) {
            self.menu = None;
        }
        self.follow_selection();
    }

    /// Points the preview at the selected terminal row, with the row's
    /// heading (see [`PreviewState::follow`](crate::overview::preview_state::PreviewState::follow)).
    fn follow_selection(&mut self) {
        let term = match self.list.selected_row() {
            Some(Row::Terminal { id, .. }) => Some(*id),
            _ => None,
        };
        let heading = self
            .list
            .selected()
            .and_then(|i| self.list.entries().get(i))
            .map_or("", |e| e.text.heading.as_str());
        self.preview.follow(term, heading, &mut self.effects);
    }

    /// Shows only the terminals `filter` matches.
    pub(crate) fn set_filter(&mut self, filter: StateFilter) {
        self.list.set_filter(filter);
    }

    /// The grouping, filter and search, for the window to keep while the
    /// overlay is closed.
    pub(crate) fn list_options(&self) -> ListOptions {
        self.list.options().clone()
    }

    /// The layout every window opens with: the grouping and the Quiet and
    /// Recently closed folds (the Show filter and the search stay with this
    /// window, see [`OverviewLayout`]).
    pub(crate) fn layout(&self) -> OverviewLayout {
        self.list.layout()
    }

    /// Takes the remembered `layout`, as it opens.
    pub(crate) fn set_layout(&mut self, layout: OverviewLayout) {
        self.set_group(layout.group.into());
        self.list.set_folds(layout);
    }

    pub(crate) fn select_tab(&mut self, group: GroupBy) {
        self.set_group(group);
        self.keyboard_to_toolbar(ToolbarItem::GroupBy);
    }

    /// Groups the list by `g`. The filter is kept for the workspace view;
    /// the status view has no Show, so the keyboard leaves it.
    pub(crate) fn set_group(&mut self, g: GroupBy) {
        self.list.set_group(g);
        if g == GroupBy::Status && self.toolbar == ToolbarItem::Show {
            self.toolbar = ToolbarItem::GroupBy;
        }
    }

    /// Whether Clear all has something to clear: some terminal in any
    /// workspace is Done, Failed or New output.
    pub(crate) fn clearable(&self) -> bool {
        self.list.clearable()
    }

    /// Clear all: every terminal's Done, Failed and New output is marked
    /// seen (the server's `MarkAllSeen`); nothing when there is none.
    pub(crate) fn clear_all(&mut self) {
        if self.list.clearable() {
            self.effects.push(Effect::Send(ClientMsg::MarkAllSeen));
        }
    }

    /// Sets the user's home folder, which rows show as `~`.
    pub(crate) fn set_home(&mut self, home: Option<String>) {
        self.list.set_home(home);
    }

    /// Which rows take two lines, as the `[overview] rows` setting `layout`
    /// and the list's width `list_w` say (see `row_text::lines`): the row tops
    /// follow when it changes. Set before each draw.
    pub(crate) fn set_lines(&mut self, layout: RowLayout, list_w: f32) {
        self.list.set_lines(layout, list_w);
    }

    /// Folds or opens a workspace section.
    pub(crate) fn toggle_workspace(&mut self, id: WorkspaceId) {
        self.list.toggle_workspace(id);
    }

    /// Folds or opens Recently closed.
    pub(crate) fn toggle_closed(&mut self) {
        self.list.toggle_closed();
    }

    /// Folds or opens Quiet.
    pub(crate) fn toggle_quiet(&mut self) {
        self.list.toggle_quiet();
    }
}
