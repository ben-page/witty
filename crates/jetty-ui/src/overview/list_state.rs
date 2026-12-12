//! The Overview's list: its rows for one window, each with what it shows
//! and where it sits ([`Entry`]); the grouping, filter, search and folds
//! they are built with; the view they are built from and what the view
//! says (each terminal's status, Clear all, the Show labels); the
//! selection, and the pin that keeps a selected row in place; the click
//! sequence that holds the rows; and the list's metrics as last drawn.
//!
//! Logic only. The overlay (`OverviewState`) owns one and follows what
//! [`refresh`](ListState::refresh) and [`select`](ListState::select) report
//! with the preview and the row menu. Rows are rebuilt when the view, the
//! options, the folds or the window's inputs (Recently closed, its
//! workspace) change, never per frame.

use std::collections::HashMap;
use std::time::Duration;

use egui::Rect;
use jetty_config::RowLayout;
use jetty_core::OverviewLayout;
use jetty_protocol::{
    OverviewView, SessionView, StatusView, TerminalId, TerminalView, WorkspaceId,
};

use super::feedback::ListFeedback;
use super::model::{
    Collapsed, GroupBy, Keep, ListOptions, Row, STATUS_ORDER, StateFilter, rows, select_next,
    selectable,
};
use super::overlay::{RowKey, key_of};
use super::row_text::{self, RowText};
use crate::input_router::{ClickCounter, MULTI_CLICK_SECS};

/// Selectable rows a page key moves before the list has been drawn.
const DEFAULT_PAGE: usize = 10;

/// Float slack, in points, when comparing row tops with the list's height.
const TOP_SLACK: f32 = 0.01;

/// One row of the list, with what it shows and where it sits.
pub(super) struct Entry {
    pub(super) row: Row,
    pub(super) text: RowText,
    /// The row's top in the list, in points: set with the rows and when the
    /// line mode changes.
    pub(super) top: f32,
}

/// The status view's heading for `status`: its own, or `None` for Quiet.
fn heading(status: StatusView) -> Option<StatusView> {
    STATUS_ORDER.contains(&status).then_some(status)
}

/// The Overview's list of one window.
pub(crate) struct ListState {
    /// How the list is grouped, filtered and searched.
    options: ListOptions,
    /// What the user folded.
    collapsed: Collapsed,
    /// The server's latest view.
    view: Option<OverviewView>,
    /// Every terminal's status from the view, for marking the preview seen.
    terminals: HashMap<TerminalId, TerminalView>,
    /// Some terminal is Done, Failed or New output (Clear all), from the
    /// view.
    clearable: bool,
    /// The Show menu's entries with their counts, rebuilt with the view.
    show_labels: Vec<String>,
    /// The Show menu button's label, rebuilt with the filter.
    show_label: String,
    /// The user's home folder (rows show `~` for it).
    home: Option<String>,
    /// Which rows take two lines (status-view terminals, workspace
    /// headers), set before each draw.
    lines: row_text::Lines,
    /// The rows, in order: rebuilt when their inputs change; their tops
    /// also when the line mode changes.
    entries: Vec<Entry>,
    /// The list's height, in points, with the tops.
    height: f32,
    /// The selected row's index in the entries.
    selected: Option<usize>,
    /// What identifies the selected row across rebuilds.
    selected_key: Option<RowKey>,
    /// The terminal to select first (the window's focused one).
    initial: Option<TerminalId>,
    /// The options the rows were last built with: a selected row is pinned
    /// only while they stay (its status changed, not the grouping, filter
    /// or query).
    built: ListOptions,
    /// The pin the rows were last built with, while the selection stays on
    /// its terminal.
    built_keep: Option<Keep>,
    /// Something the rows depend on changed: the next refresh rebuilds.
    stale: bool,
    rebuilds: u64,
    /// Presses on rows, counted as a pane counts them: the second press on
    /// a row within `MULTI_CLICK_SECS` of the first is a double click.
    row_presses: ClickCounter<RowKey>,
    /// The latest press on a row: its row and its click count.
    row_press: Option<(RowKey, u8)>,
    /// When the latest press on a row was (egui seconds), while a press
    /// could still continue its click sequence: the rows are not rebuilt
    /// till then, so the next press lands on the row the last one did even
    /// when a click dropped a pin above it or the view changed (#218).
    click_hold: Option<f64>,
    /// The list's height on screen when last drawn, in points; `None`
    /// before the first draw (a zero height is a window too small to show
    /// the list, and does not replace it).
    viewport_height: Option<f32>,
    /// The list's scroll offset when last drawn.
    offset: f32,
    /// Where the selected row was last drawn (the row menu opens beside it).
    selected_rect: Option<Rect>,
    /// The selection moved: the list scrolls it into view when next drawn.
    scroll_to_selected: bool,
}

impl ListState {
    /// The list as it opens with `options`, to select `initial` (the
    /// window's focused terminal) once the rows arrive.
    pub(super) fn new(options: ListOptions, initial: Option<TerminalId>) -> Self {
        Self {
            built: options.clone(),
            show_label: row_text::show_label(options.filter),
            options,
            collapsed: Collapsed::default(),
            view: None,
            terminals: HashMap::new(),
            clearable: false,
            show_labels: row_text::show_labels(None),
            home: None,
            lines: row_text::Lines::default(),
            entries: Vec::new(),
            height: 0.0,
            selected: None,
            selected_key: None,
            initial,
            built_keep: None,
            stale: true,
            rebuilds: 0,
            row_presses: ClickCounter::default(),
            row_press: None,
            click_hold: None,
            viewport_height: None,
            offset: 0.0,
            selected_rect: None,
            scroll_to_selected: false,
        }
    }

    /// The rows as drawn, with their texts and tops.
    pub(super) fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The rows as drawn.
    pub(super) fn rows(&self) -> impl Iterator<Item = &Row> {
        self.entries.iter().map(|e| &e.row)
    }

    /// The list's height, in points.
    pub(super) fn height(&self) -> f32 {
        self.height
    }

    /// Row `i`'s top and bottom in the list, in points.
    pub(super) fn span(&self, i: usize) -> Option<(f32, f32)> {
        let top = self.entries.get(i)?.top;
        let bottom = self.entries.get(i + 1).map_or(self.height, |e| e.top);
        Some((top, bottom))
    }

    /// The selected row's index in the entries.
    pub(super) fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// The selected row.
    pub(super) fn selected_row(&self) -> Option<&Row> {
        self.selected
            .and_then(|i| self.entries.get(i))
            .map(|e| &e.row)
    }

    /// How the list is grouped, filtered and searched.
    pub(super) fn options(&self) -> &ListOptions {
        &self.options
    }

    /// The server's latest view.
    pub(super) fn view(&self) -> Option<&OverviewView> {
        self.view.as_ref()
    }

    /// Every terminal's status from the view.
    pub(super) fn terminals(&self) -> &HashMap<TerminalId, TerminalView> {
        &self.terminals
    }

    /// Whether some terminal is Done, Failed or New output.
    pub(super) fn clearable(&self) -> bool {
        self.clearable
    }

    /// The Show menu button's label.
    pub(super) fn show_label(&self) -> &str {
        &self.show_label
    }

    /// The Show menu's entries with their counts.
    pub(super) fn show_labels(&self) -> &[String] {
        &self.show_labels
    }

    /// Which rows take two lines.
    pub(super) fn lines(&self) -> row_text::Lines {
        self.lines
    }

    /// The row a page key moves the selection to, `forward` (Page Down) or
    /// back: the farthest selectable row whose top is at most one list
    /// height from the selected row's top, and at least the next selectable
    /// row (a viewport shorter than a row moves one row). Stops at the
    /// first or last selectable row. Before the list was drawn, a page is
    /// [`DEFAULT_PAGE`] selectable rows. With nothing selected, the first
    /// (or last) selectable row.
    pub(super) fn page_target(&self, forward: bool) -> Option<usize> {
        let Some(from) = self.selected.and_then(|i| self.entries.get(i)) else {
            return select_next(self.rows(), None, if forward { 1 } else { -1 });
        };
        let at = self.selected.unwrap_or_default();
        let (before, after) = self.entries.split_at(at);
        if forward {
            self.farthest(
                from.top,
                after.iter().enumerate().skip(1).map(|(k, e)| (at + k, e)),
            )
        } else {
            self.farthest(from.top, before.iter().enumerate().rev())
        }
    }

    /// The last selectable row of `rows` (indexed, in the direction of
    /// travel) within a page of `top`, but at least the first.
    fn farthest<'a>(
        &self,
        top: f32,
        rows: impl Iterator<Item = (usize, &'a Entry)>,
    ) -> Option<usize> {
        let mut target = None;
        for (moved, (i, e)) in rows.filter(|(_, e)| selectable(&e.row)).enumerate() {
            let fits = match self.viewport_height {
                Some(h) => (e.top - top).abs() <= h + TOP_SLACK,
                None => moved < DEFAULT_PAGE,
            };
            if target.is_some() && !fits {
                break;
            }
            target = Some(i);
        }
        target
    }

    /// The list's scroll offset when last drawn.
    pub(super) fn offset(&self) -> f32 {
        self.offset
    }

    /// Where the selected row was last drawn.
    pub(super) fn selected_rect(&self) -> Option<Rect> {
        self.selected_rect
    }

    /// Whether the list scrolls the selection into view when next drawn.
    pub(super) fn scroll_to_selected(&self) -> bool {
        self.scroll_to_selected
    }

    /// Takes a new view from the server.
    pub(super) fn set_view(&mut self, view: OverviewView) {
        self.terminals.clear();
        for w in &view.workspaces {
            let terms = w.tabs.iter().flat_map(|t| &t.terminals);
            for t in terms.chain(&w.scratch_terminal) {
                self.terminals.insert(t.view.id, t.view.clone());
            }
        }
        self.clearable = self.terminals.values().any(|t| {
            matches!(
                t.status,
                StatusView::Done | StatusView::Failed | StatusView::NewOutput
            )
        });
        self.show_labels = row_text::show_labels(Some(&view));
        self.view = Some(view);
        self.stale = true;
    }

    /// Something the rows depend on outside the view changed: rebuild at
    /// the next refresh.
    pub(super) fn invalidate(&mut self) {
        self.stale = true;
    }

    /// Rebuilds the rows if anything they depend on changed: `closed` is
    /// Recently closed, `mine` the workspace this window shows. Keeps the
    /// selection on its row (or the nearest one after where it was), and a
    /// selected terminal whose status changed in place. Waits while a click
    /// sequence holds the rows (see [`press`](Self::press)). Returns whether
    /// it rebuilt; before the first view there is nothing to build, and it
    /// returns `true` with no rows.
    pub(super) fn refresh(&mut self, closed: &[SessionView], mine: Option<WorkspaceId>) -> bool {
        if !self.stale || self.click_hold.is_some() {
            return false;
        }
        self.stale = false;
        self.rebuilds += 1;
        let Some(view) = &self.view else {
            return true;
        };
        let here = mine
            .and_then(|id| view.workspaces.iter().find(|w| w.id == id))
            .and_then(|w| w.window);
        let keep = self.pin();
        if self.built != self.options {
            self.built.clone_from(&self.options);
        }
        self.built_keep = keep;
        let rows = rows(view, closed, &self.options, &self.collapsed, here, keep);
        let texts = row_text::texts(&rows, self.options.group, self.home.as_deref());
        self.entries.clear();
        self.entries
            .extend(rows.into_iter().zip(texts).map(|(row, text)| Entry {
                row,
                text,
                top: 0.0,
            }));
        self.height = row_text::set_tops(&mut self.entries, self.lines);

        let old = self.selected;
        let found = self
            .selected_key
            .and_then(|k| self.rows().position(|r| key_of(r) == Some(k)));
        let n = self.entries.len();
        self.selected = match (found, old) {
            (Some(i), _) => Some(i),
            // Its row is gone: the nearest one at or after where it was.
            (None, Some(i)) => select_next(self.rows(), Some(i.min(n)), 0),
            (None, None) => self.first_selection(),
        };
        if n > 0 {
            self.initial = None;
        }
        self.selected_key = self.selected_row().and_then(key_of);
        true
    }

    /// The pin the rows are built with. A selected terminal whose status
    /// changed holds its place (under its heading, or against the filter)
    /// until the selection leaves it: the list never moves on by itself
    /// because looking at a row cleared it. A changed grouping, filter or
    /// query never pins.
    fn pin(&self) -> Option<Keep> {
        let Some(RowKey::Terminal(t)) = self.selected_key else {
            return None;
        };
        if self.options != self.built {
            return None;
        }
        // The pin the rows were last built with holds while the selection
        // stays on its terminal (a row's own status is not the heading it
        // was listed under); else the row's status as shown now.
        self.built_keep
            .filter(|k| k.term == t)
            .or_else(|| match self.selected_row() {
                Some(Row::Terminal { status, .. }) => Some(Keep {
                    term: t,
                    status: *status,
                }),
                _ => None,
            })
    }

    /// The first selection: the window's focused terminal, else the first
    /// terminal, else the first selectable row.
    fn first_selection(&self) -> Option<usize> {
        let is_term = |r: &Row, want: Option<TerminalId>| matches!(r, Row::Terminal { id, .. } if want.is_none_or(|w| *id == w));
        self.initial
            .and_then(|t| self.rows().position(|r| is_term(r, Some(t))))
            .or_else(|| self.rows().position(|r| is_term(r, None)))
            .or_else(|| select_next(self.rows(), None, 1))
    }

    /// Selects row `i` if it can be selected (terminals, workspaces, closed
    /// sessions, the Recently closed and Quiet headers). Returns whether it
    /// did.
    pub(super) fn select(&mut self, i: usize) -> bool {
        let Some(key) = self.entries.get(i).and_then(|e| key_of(&e.row)) else {
            return false;
        };
        if self.selected_key != Some(key) {
            if self.pinned_selected() {
                // The pinned row goes once the selection leaves it.
                self.stale = true;
            }
            // The pin goes with the selection, even if it comes back
            // before the rows are rebuilt.
            self.built_keep = None;
        }
        self.selected = Some(i);
        self.selected_key = Some(key);
        self.scroll_to_selected = true;
        true
    }

    /// Whether the selected row is a terminal listed where it is only
    /// because it is selected: one the filter no longer matches, or under a
    /// heading that is no longer its status's.
    fn pinned_selected(&self) -> bool {
        let Some(&Row::Terminal { id, status, .. }) = self.selected_row() else {
            return false;
        };
        match self.options.group {
            GroupBy::Workspace => !self.options.filter.shows(status),
            GroupBy::Status => self
                .built_keep
                .is_some_and(|k| k.term == id && heading(k.status) != heading(status)),
        }
    }

    /// Shows only the terminals `filter` matches.
    pub(super) fn set_filter(&mut self, filter: StateFilter) {
        if filter != self.options.filter {
            self.options.filter = filter;
            self.show_label = row_text::show_label(filter);
            self.stale = true;
        }
    }

    /// Groups the list by `g`.
    pub(super) fn set_group(&mut self, g: GroupBy) {
        if g != self.options.group {
            self.options.group = g;
            self.stale = true;
        }
    }

    /// Searches for `q` (blank: everything).
    pub(super) fn set_query(&mut self, q: String) {
        if q != self.options.query {
            self.options.query = q;
            self.stale = true;
        }
    }

    /// The grouping and the Quiet and Recently closed folds (see
    /// [`OverviewLayout`]).
    pub(super) fn layout(&self) -> OverviewLayout {
        OverviewLayout {
            group: self.options.group.into(),
            quiet_folded: self.collapsed.quiet(),
            closed_folded: self.collapsed.closed(),
        }
    }

    /// Folds Quiet and Recently closed as `layout` says, and opens every
    /// workspace.
    pub(super) fn set_folds(&mut self, layout: OverviewLayout) {
        self.collapsed = Collapsed::with_folds(layout.quiet_folded, layout.closed_folded);
        self.stale = true;
    }

    /// Folds or opens a workspace section.
    pub(super) fn toggle_workspace(&mut self, id: WorkspaceId) {
        self.collapsed.toggle_workspace(id);
        self.stale = true;
    }

    /// Folds or opens Recently closed.
    pub(super) fn toggle_closed(&mut self) {
        self.collapsed.toggle_closed();
        self.stale = true;
    }

    /// Folds or opens Quiet.
    pub(super) fn toggle_quiet(&mut self) {
        self.collapsed.toggle_quiet();
        self.stale = true;
    }

    /// Sets the user's home folder, which rows show as `~`.
    pub(super) fn set_home(&mut self, home: Option<String>) {
        if home != self.home {
            self.home = home;
            self.stale = true;
        }
    }

    /// Which rows take two lines, as the `[overview] rows` setting `layout`
    /// and the list's width `list_w` say (see `row_text::lines`): the row
    /// tops follow when it changes.
    pub(super) fn set_lines(&mut self, layout: RowLayout, list_w: f32) {
        let lines = row_text::lines(layout, list_w);
        if lines != self.lines {
            self.lines = lines;
            self.height = row_text::set_tops(&mut self.entries, lines);
        }
    }

    /// A primary press on row `i` at `now` (egui seconds), counted as a
    /// pane counts presses. A row that does nothing (a heading, a notice)
    /// ends a row's count, as a press off the rows does; a press on a row
    /// that does something holds the rows as they are for its click
    /// sequence, so the list keeps its order between the presses of one
    /// double click.
    pub(super) fn press(&mut self, i: usize, now: f64) {
        self.row_press = key_of(&self.entries[i].row).map(|k| (k, self.row_presses.press(now, k)));
        if self.row_press.is_none() {
            self.end_row_count();
        } else {
            self.click_hold = Some(now);
        }
    }

    /// Whether a click ending on row `i` ends the second press of a double
    /// click on it.
    pub(super) fn double_clicked(&self, i: usize) -> bool {
        key_of(&self.entries[i].row).is_some_and(|k| self.row_press == Some((k, 2)))
    }

    /// Ends a row's click count (a press elsewhere), and its hold.
    pub(super) fn end_row_count(&mut self) {
        self.row_press = None;
        self.row_presses = ClickCounter::default();
        self.release_rows();
    }

    /// Ends a click sequence's hold: the next refresh rebuilds what waited
    /// (a press elsewhere, a fold, a key, the window hidden).
    pub(super) fn release_rows(&mut self) {
        self.click_hold = None;
    }

    /// Ends the hold once a press at `now` (egui seconds) could no longer
    /// continue its click sequence, and returns how long a rebuild that
    /// waits for it still waits.
    pub(super) fn rows_held(&mut self, now: f64) -> Option<Duration> {
        let since = now - self.click_hold?;
        if since > MULTI_CLICK_SECS {
            self.click_hold = None;
            return None;
        }
        // Just past the window, so the press it ends could not have counted.
        let left = MULTI_CLICK_SECS - since + 0.001;
        self.stale
            .then(|| Duration::try_from_secs_f64(left).ok())
            .flatten()
    }

    /// Keeps the list's metrics as drawn, `l`, and ends the scroll request
    /// the list was drawn with. The selected row's rect stays where it was
    /// last drawn while it is scrolled away.
    pub(super) fn keep_metrics(&mut self, l: &ListFeedback) {
        if l.viewport_height > 0.0 {
            self.viewport_height = Some(l.viewport_height);
        }
        self.offset = l.offset;
        if l.selected_rect.is_some() {
            self.selected_rect = l.selected_rect;
        }
        self.scroll_to_selected = false;
    }

    /// How many times the rows were rebuilt.
    #[cfg(test)]
    pub(super) fn rebuilds(&self) -> u64 {
        self.rebuilds
    }

    /// What the user folded.
    #[cfg(test)]
    pub(super) fn folds(&self) -> &Collapsed {
        &self.collapsed
    }
}
