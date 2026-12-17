//! Whether an update leaves given viewport cells showing the same text: a link's hover, a file link
//! waiting on the window's worker and a pending link request keep through a repaint that redraws
//! their rows with the same text (`watch`, a full-screen program). A child of
//! [`term_view`](super), so it reads the decode buffer and the preedit overlay's saved cells.

use witty_protocol::{TermUpdate, decode_row};
use witty_render::SelRange;

use super::TermView;

impl TermView {
    /// Whether update `u` (not applied yet: `self` still holds the state before it) leaves `cells`
    /// (viewport cells) showing what they show now. Not when `u` brings a new size or viewport offset,
    /// nor when the start of any row that `cells` cover moved (`u.row_starts`, when it carries them),
    /// redrawn or not. Otherwise, for each changed row that `cells` cover: not when a covered cell's
    /// text (its base char plus zero-width chars) differs. Style is not compared. Under a preedit
    /// overlay the real (saved) cells are compared, never the preedit.
    ///
    /// A method because it reuses the decode buffer: it allocates nothing once that has grown.
    #[must_use]
    pub fn cells_unchanged(&mut self, cells: &[SelRange], u: &TermUpdate) -> bool {
        let (cols, rows) = (self.grid.cols(), self.grid.rows());
        if (u.cols, u.rows) != (cols, rows)
            || u.viewport_offset != self.viewport_offset
            || !self.grid.is_consistent()
        {
            return false;
        }
        if let Some(starts) = &u.row_starts {
            // Every covered row, redrawn or not: a row whose start moved shows another line.
            let moved = cells
                .iter()
                .flat_map(|c| {
                    (c.start.0..=c.end.0.min(rows.saturating_sub(1)))
                        .filter(move |&row| c.cols_on_row(row, cols).is_some())
                })
                .map(usize::from)
                .any(|row| starts.get(row) != self.row_starts.get(row));
            if moved {
                return false;
            }
        }
        let width = usize::from(cols);
        for r in &u.changed {
            if r.index >= rows {
                continue; // validate_server_msg rejects this; never index past the grid
            }
            let covered = || cells.iter().filter_map(|c| c.cols_on_row(r.index, cols));
            if covered().next().is_none() {
                continue;
            }
            let index = usize::from(r.index);
            decode_row(r, cols, &mut self.scratch);
            let from = index * width;
            let Some(old) = self.grid.cells().get(from..from + width) else {
                return false;
            };
            for (c0, c1) in covered() {
                for col in usize::from(c0)..usize::from(c1) {
                    // Under the preedit overlay, the real cells are the saved ones.
                    let was = old
                        .get(col)
                        .map(|o| self.overlay.under(index, col).unwrap_or(o));
                    let now = self.scratch.get(col);
                    if was.map(|c| &c.text) != now.map(|c| &c.text) {
                        return false;
                    }
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests;
