//! The list's metrics: its height, each row's span, the page a page key
//! moves, and what the list reports of its last draw (the viewport, the
//! scroll offset, the request to scroll the selection into view). A child of
//! `list_state`, so it reaches the list's private fields without widening
//! them.

use super::{Entry, ListState};
use crate::overview::feedback::ListFeedback;
use crate::overview::model::{select_next, selectable};

/// Selectable rows a page key moves before the list has been drawn.
const DEFAULT_PAGE: usize = 10;

/// Float slack, in points, when comparing row tops with the list's height.
const TOP_SLACK: f32 = 0.01;
impl ListState {
    /// The list's height, in points.
    pub(in crate::overview) fn height(&self) -> f32 {
        self.height
    }

    /// Row `i`'s top and bottom in the list, in points.
    pub(in crate::overview) fn span(&self, i: usize) -> Option<(f32, f32)> {
        let top = self.entries.get(i)?.top;
        let bottom = self.entries.get(i + 1).map_or(self.height, |e| e.top);
        Some((top, bottom))
    }

    /// The row a page key moves the selection to, `forward` (Page Down) or
    /// back: the farthest selectable row whose top is at most one list
    /// height from the selected row's top, and at least the next selectable
    /// row (a viewport shorter than a row moves one row). Stops at the
    /// first or last selectable row. Before the list was drawn, a page is
    /// [`DEFAULT_PAGE`] selectable rows. With nothing selected, the first
    /// (or last) selectable row.
    pub(in crate::overview) fn page_target(&self, forward: bool) -> Option<usize> {
        let Some((at, from)) = self
            .selected
            .and_then(|i| self.entries.get(i).map(|e| (i, e)))
        else {
            return select_next(self.rows(), None, if forward { 1 } else { -1 });
        };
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

    /// Where the list scrolls to when next drawn, `viewport` points high;
    /// `None` to stay. The first draw always says where: egui still has the
    /// offset the list was last closed at, and an opening list starts at the
    /// top.
    pub(in crate::overview) fn scroll_to(&self, viewport: f32) -> Option<f32> {
        let to = self.scroll_to_selection(viewport);
        if self.viewport_height.is_none() {
            return Some(to.unwrap_or(self.offset));
        }
        to
    }

    /// Where the list scrolls to from its offset to bring the selected row
    /// into view, when asked to; `None` to stay. The first selectable
    /// row brings the rows above it (notices, a heading) with it when all of
    /// them fit, since no key selects those. Not while a click sequence holds
    /// the rows: the row would move from under its next press.
    fn scroll_to_selection(&self, viewport: f32) -> Option<f32> {
        let i = self.selected.filter(|_| self.scroll_to_selected)?;
        let (top, bottom) = self.span(i)?;
        let first = || !self.rows().take(i).any(selectable);
        if self.click_hold.is_none() && bottom <= viewport && first() {
            Some(0.0)
        } else if top < self.offset {
            Some(top)
        } else {
            (bottom > self.offset + viewport).then_some(bottom - viewport)
        }
    }

    /// Asks for the selected row to be scrolled into view when the list is
    /// next drawn.
    pub(in crate::overview) fn show_selected(&mut self) {
        self.scroll_to_selected = true;
    }

    /// Keeps the list's metrics as drawn, `l`, and ends the scroll request
    /// the list was drawn with, unless there was no selected row to show.
    pub(in crate::overview) fn keep_metrics(&mut self, l: &ListFeedback) {
        self.viewport_height = Some(l.viewport_height);
        self.offset = l.offset;
        self.scroll_to_selected &= self.selected.is_none();
    }

    /// The list's scroll offset when last drawn.
    #[cfg(test)]
    pub(in crate::overview) fn offset(&self) -> f32 {
        self.offset
    }
}
