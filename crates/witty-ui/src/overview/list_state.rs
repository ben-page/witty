//! The Overview's list: its rows for one window, each with what it shows and
//! where it sits ([`Entry`]); the grouping, filter, search and folds they are
//! built with; the view they are built from and what the view says (each
//! terminal's status, Clear all, the Show labels); the selection, and the pin
//! that keeps a selected row in place; the click sequence that holds the
//! rows; and the list's metrics as last drawn.
//!
//! The click sequence is in the child `clicks`, the list's metrics (heights,
//! spans, paging, the last draw) in `metrics` and the options and folds in
//! `options`; each is an `impl ListState` block that read its private fields.
//!
//! Logic only. The overlay (`OverviewState`) owns one and follows what
//! [`refresh`](ListState::refresh) and [`select`](ListState::select) report
//! with the preview and the row menu. Rows are rebuilt when the view, the
//! options, the folds or the window's inputs (Recently closed, its workspace)
//! change, never per frame.

mod clicks;
mod metrics;
mod options;

use std::collections::HashMap;
use witty_protocol::{
    OverviewView, SessionId, SessionView, StatusView, TerminalId, TerminalView, WorkspaceId,
};

use super::model::{rows, select_next};
use super::row_text::{self, RowText};
use super::row_types::{Collapsed, GroupBy, Keep, ListOptions, Row, STATUS_ORDER};
use crate::pointer::ClickCounter;
use crate::status::clears_on_sight;

/// What identifies a selectable row across rebuilds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RowKey {
    Terminal(TerminalId),
    Worktree(TerminalId),
    Workspace(WorkspaceId),
    Closed(SessionId),
    ClosedHeader,
    QuietHeader,
}

pub(super) fn key_of(r: &Row) -> Option<RowKey> {
    match r {
        Row::Terminal { id, .. } => Some(RowKey::Terminal(*id)),
        Row::Workspace { id, .. } => Some(RowKey::Workspace(*id)),
        Row::Closed { session, .. } => Some(RowKey::Closed(*session)),
        Row::ClosedHeader { .. } => Some(RowKey::ClosedHeader),
        Row::QuietHeader { .. } => Some(RowKey::QuietHeader),
        Row::Group { git, .. } => git.map(|(_, t)| RowKey::Worktree(t)),
        Row::Notice { .. } | Row::StatusHeader { .. } => None,
    }
}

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
    /// How many views came: another number for each.
    views: u64,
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
    /// Which status-view terminals and workspace headers take two lines,
    /// set before each draw.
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
    /// the list: a page is then one row).
    viewport_height: Option<f32>,
    /// The list's scroll offset when last drawn with room for it; 0, the
    /// top, before that, where the list opens (see
    /// [`scroll_to`](Self::scroll_to)).
    offset: f32,
    /// The list opened or the selection moved: the selected row is scrolled
    /// into view when next drawn. Kept while nothing is selected, so an
    /// opening list waits for its rows (see
    /// [`keep_metrics`](Self::keep_metrics)).
    scroll_to_selected: bool,
}

impl ListState {
    /// The list as it opens with `options`, to select `initial` (the
    /// window's focused terminal) and scroll to it once the rows arrive.
    pub(super) fn new(options: ListOptions, initial: Option<TerminalId>) -> Self {
        Self {
            built: options.clone(),
            show_label: row_text::show_label(options.filter),
            options,
            collapsed: Collapsed::default(),
            view: None,
            views: 0,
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
            scroll_to_selected: true,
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

    /// Another number for each view that came.
    pub(super) fn views(&self) -> u64 {
        self.views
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

    /// Takes a new view from the server.
    pub(super) fn set_view(&mut self, view: OverviewView) {
        self.terminals.clear();
        for w in &view.workspaces {
            let terms = w.tabs.iter().flat_map(|t| &t.terminals);
            for t in terms.chain(&w.scratch_terminal) {
                self.terminals.insert(t.view.id, t.view.clone());
            }
        }
        self.clearable = self.terminals.values().any(|t| clears_on_sight(t.status));
        self.show_labels = row_text::show_labels(Some(&view));
        self.view = Some(view);
        self.views += 1;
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
        if self.selected.is_some() {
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
