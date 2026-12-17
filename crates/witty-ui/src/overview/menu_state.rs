//! The row menu's state ([`RowMenu`]): the row it is for, its entries and
//! their labels (from `row_text`), the entry the keyboard is on, where it
//! was asked for, and whether it has been drawn; its keys and what a
//! [`MenuFeedback`] does to it. It reports the entry chosen ([`MenuStep`]);
//! `OverviewState` (`overlay`) runs it on the selected row.
//!
//! Logic only, tested without a window: `row_menu` draws it.

use egui::{Key, Pos2, Rect};
use witty_config::WindowMode;
use witty_protocol::{OverviewView, WorkspaceSummary};

use super::actions::{RowAction, row_actions};
use super::feedback::MenuFeedback;
use super::list_state::{RowKey, key_of};
use super::row_text;
use super::row_types::Row;

/// The open row menu.
pub(crate) struct RowMenu {
    /// The row it is for.
    key: RowKey,
    /// Its entries, in order, never none, with their labels.
    actions: Vec<RowAction>,
    labels: Vec<String>,
    /// The whole labels of those whose name `labels` cuts.
    whole: Vec<Option<String>>,
    /// The entry the keyboard is on.
    highlight: usize,
    /// Where it was asked for with the mouse; `None`: beside the row.
    at: Option<Pos2>,
    /// Where its row was last drawn; `None` until the row is drawn after
    /// the menu opened.
    row_rect: Option<Rect>,
    /// Not drawn yet: the click that opened it is not a click elsewhere.
    fresh: bool,
    /// The highlight moved since the menu was last drawn: it scrolls the
    /// highlighted entry into view.
    follow: bool,
}

/// What a key or the pointer did to the open row menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MenuStep {
    /// It stays open.
    Stays,
    /// It closes.
    Closes,
    /// It closes, and this entry runs on the selected row.
    Runs(RowAction),
}

impl RowMenu {
    /// `row`'s menu (at `at` when asked for with the mouse), with what the
    /// row offers in `view`; `homes` is the window's workspace list and
    /// `mode` the window mode. `None` when the row offers nothing.
    pub(super) fn new(
        row: &Row,
        view: &OverviewView,
        homes: &[WorkspaceSummary],
        mode: WindowMode,
        at: Option<Pos2>,
    ) -> Option<Self> {
        let key = key_of(row)?;
        let actions = row_actions(row, view, homes, mode);
        if actions.is_empty() {
            return None;
        }
        let labels = actions
            .iter()
            .map(|a| row_text::action_label(*a, view, homes))
            .collect();
        let whole = actions
            .iter()
            .map(|a| row_text::whole_action_label(*a, view, homes))
            .collect();
        Some(Self {
            key,
            actions,
            labels,
            whole,
            highlight: 0,
            at,
            row_rect: None,
            fresh: true,
            follow: true,
        })
    }

    /// The row it is for.
    pub(super) fn row(&self) -> RowKey {
        self.key
    }

    /// Its entries' labels, in order.
    pub(crate) fn labels(&self) -> &[String] {
        &self.labels
    }

    /// Entry `i`'s label with its whole name, if its label cuts it.
    pub(super) fn whole_label(&self, i: usize) -> Option<&str> {
        self.whole.get(i)?.as_deref()
    }

    /// The entry the keyboard is on.
    pub(crate) fn highlight(&self) -> usize {
        self.highlight
    }

    /// Where it was asked for with the mouse; `None`: beside the row.
    pub(super) fn at(&self) -> Option<Pos2> {
        self.at
    }

    /// Where its row was last drawn since the menu opened.
    pub(super) fn row_rect(&self) -> Option<Rect> {
        self.row_rect
    }

    /// Its row was drawn at `row`: the menu stays beside it while the row is
    /// scrolled away.
    pub(super) fn follow_row(&mut self, row: Rect) {
        self.row_rect = Some(row);
    }

    /// Not drawn yet: a click elsewhere is the one that opened it.
    pub(super) fn fresh(&self) -> bool {
        self.fresh
    }

    /// Whether the next drawing scrolls the highlighted entry into view.
    pub(super) fn follow(&self) -> bool {
        self.follow
    }

    /// A key while it is open: Up and Down move the highlight, Enter runs
    /// the highlighted entry, Escape or the Menu key closes it.
    pub(super) fn key(&mut self, key: Key) -> MenuStep {
        match key {
            Key::ArrowUp => self.highlight = self.highlight.saturating_sub(1),
            Key::ArrowDown => {
                self.highlight = (self.highlight + 1).min(self.actions.len().saturating_sub(1));
            }
            Key::Enter => return self.run(self.highlight),
            Key::Escape | Key::Menu => return MenuStep::Closes,
            _ => {}
        }
        self.follow = true;
        MenuStep::Stays
    }

    /// What the pointer did to it in the frame just drawn: a click on an
    /// entry runs it; one elsewhere closes it. Either way it has been
    /// drawn: the next click elsewhere counts.
    pub(super) fn apply(&mut self, m: MenuFeedback) -> MenuStep {
        if let Some(i) = m.picked {
            self.run(i)
        } else if m.clicked_elsewhere {
            MenuStep::Closes
        } else {
            self.fresh = false;
            self.follow = false;
            MenuStep::Stays
        }
    }

    /// Entry `i` runs; an entry it does not have closes it.
    fn run(&self, i: usize) -> MenuStep {
        self.actions
            .get(i)
            .map_or(MenuStep::Closes, |a| MenuStep::Runs(*a))
    }
}

#[cfg(test)]
impl RowMenu {
    /// Its entries, in order.
    pub(crate) fn actions(&self) -> &[RowAction] {
        &self.actions
    }
}
