//! The list's options and folds: the filter, grouping and query the rows are
//! built with, the folds, the home folder and the line mode, each marking
//! the rows stale. A child of `list_state`, so it reaches the list's private
//! fields without widening them.

use jetty_config::RowLayout;
use jetty_core::OverviewLayout;
use jetty_protocol::WorkspaceId;

use super::ListState;
use crate::overview::row_text;
use crate::overview::row_types::{Collapsed, GroupBy, StateFilter};

impl ListState {
    /// Shows only the terminals `filter` matches.
    pub(in crate::overview) fn set_filter(&mut self, filter: StateFilter) {
        if filter != self.options.filter {
            self.options.filter = filter;
            self.show_label = row_text::show_label(filter);
            self.stale = true;
        }
    }

    /// Groups the list by `g`.
    pub(in crate::overview) fn set_group(&mut self, g: GroupBy) {
        if g != self.options.group {
            self.options.group = g;
            self.stale = true;
        }
    }

    /// Searches for `q` (blank: everything); `cut` when the search box
    /// dropped text at its cap, which the list then says.
    pub(in crate::overview) fn set_query(&mut self, q: String, cut: bool) {
        if q != self.options.query || cut != self.options.query_cut {
            self.options.query = q;
            self.options.query_cut = cut;
            self.stale = true;
        }
    }

    /// The grouping and the Quiet and Recently closed folds (see
    /// [`OverviewLayout`]).
    pub(in crate::overview) fn layout(&self) -> OverviewLayout {
        OverviewLayout {
            group: self.options.group.into(),
            quiet_folded: self.collapsed.quiet(),
            closed_folded: self.collapsed.closed(),
        }
    }

    /// Folds Quiet and Recently closed as `layout` says, and opens every
    /// workspace.
    pub(in crate::overview) fn set_folds(&mut self, layout: OverviewLayout) {
        self.collapsed = Collapsed::with_folds(layout.quiet_folded, layout.closed_folded);
        self.stale = true;
    }

    /// Folds or opens a workspace section.
    pub(in crate::overview) fn toggle_workspace(&mut self, id: WorkspaceId) {
        self.collapsed.toggle_workspace(id);
        self.stale = true;
    }

    /// Folds or opens Recently closed.
    pub(in crate::overview) fn toggle_closed(&mut self) {
        self.collapsed.toggle_closed();
        self.stale = true;
    }

    /// Folds or opens Quiet.
    pub(in crate::overview) fn toggle_quiet(&mut self) {
        self.collapsed.toggle_quiet();
        self.stale = true;
    }

    /// Sets the user's home folder, which rows show as `~`.
    pub(in crate::overview) fn set_home(&mut self, home: Option<String>) {
        if home != self.home {
            self.home = home;
            self.stale = true;
        }
    }

    /// Which rows take two lines, as the `[overview] rows` setting `layout`
    /// and the list's width `list_w` say (see `row_text::lines`): the row
    /// tops follow when it changes.
    pub(in crate::overview) fn set_lines(&mut self, layout: RowLayout, list_w: f32) {
        let lines = row_text::lines(layout, list_w);
        if lines != self.lines {
            self.lines = lines;
            self.height = row_text::set_tops(&mut self.entries, lines);
        }
    }
}
