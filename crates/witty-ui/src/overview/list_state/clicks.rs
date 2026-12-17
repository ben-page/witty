//! The list's click sequence: a press on a row, counted as a pane counts
//! presses, and the hold that keeps the rows as they are while a second press
//! could still continue it (#218). A child of `list_state`, so it reaches
//! the list's private fields without widening them.

use std::time::Duration;

use super::{ListState, key_of};
use crate::pointer::{ClickCounter, MULTI_CLICK_SECS};

impl ListState {
    /// A primary press on row `i` at `now` (egui seconds), counted as a
    /// pane counts presses. A row that does nothing (a heading, a notice)
    /// ends a row's count, as a press off the rows does; a press on a row
    /// that does something holds the rows as they are for its click
    /// sequence, so the list keeps its order between the presses of one
    /// double click.
    pub(in crate::overview) fn press(&mut self, i: usize, now: f64) {
        self.row_press = key_of(&self.entries[i].row).map(|k| (k, self.row_presses.press(now, k)));
        if self.row_press.is_none() {
            self.end_row_count();
        } else {
            self.click_hold = Some(now);
        }
    }

    /// Whether a click ending on row `i` ends the second press of a double
    /// click on it.
    pub(in crate::overview) fn double_clicked(&self, i: usize) -> bool {
        key_of(&self.entries[i].row).is_some_and(|k| self.row_press == Some((k, 2)))
    }

    /// Ends a row's click count (a press elsewhere), and its hold.
    pub(in crate::overview) fn end_row_count(&mut self) {
        self.row_press = None;
        self.row_presses = ClickCounter::default();
        self.release_rows();
    }

    /// Ends a click sequence's hold: the next refresh rebuilds what waited
    /// (a press elsewhere, a fold, a key, the window hidden).
    pub(in crate::overview) fn release_rows(&mut self) {
        self.click_hold = None;
    }

    /// Ends the hold once a press at `now` (egui seconds) could no longer
    /// continue its click sequence, and returns how long a rebuild that
    /// waits for it still waits.
    pub(in crate::overview) fn rows_held(&mut self, now: f64) -> Option<Duration> {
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
}
