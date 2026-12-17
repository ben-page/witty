//! The click rules of a terminal pane: multi-click counting, the cell under a
//! point, how a primary press starts a selection and where a middle click
//! pastes.

use egui::Modifiers;
use witty_protocol::Pos;

use crate::cell::Cell;
use crate::selection::SelKind;

/// Seconds between presses that still count as one multi-click: in a
/// terminal pane and on an Overview row.
pub const MULTI_CLICK_SECS: f64 = 0.4;

/// Counts single, double and triple clicks on one target: a cell (`Pos`,
/// in a pane) or an Overview row. A press continues the count when it is on
/// the previous press's target within [`MULTI_CLICK_SECS`] of it.
#[derive(Debug)]
pub struct ClickCounter<K = Pos> {
    last: Option<(f64, K)>,
    count: u8,
}

impl<K> Default for ClickCounter<K> {
    fn default() -> Self {
        Self {
            last: None,
            count: 0,
        }
    }
}

impl<K: Copy + PartialEq> ClickCounter<K> {
    /// Registers a press at `at` at time `now` (seconds) and returns the
    /// click count: 1, 2 or 3 (a fourth click starts over).
    pub fn press(&mut self, now: f64, at: K) -> u8 {
        let continues = self
            .last
            .is_some_and(|(t, pos)| pos == at && now - t <= MULTI_CLICK_SECS);
        self.count = if continues && self.count < 3 {
            self.count + 1
        } else {
            1
        };
        self.last = Some((now, at));
        self.count
    }
}

/// The cell under a point `rel` (`(x, y)` relative to the grid's top-left,
/// in the same unit as `cell_size`, a cell's `(width, height)`), clamped to
/// the grid.
#[must_use]
pub fn cell_at(rel: (f32, f32), cell_size: (f32, f32), cols: u16, rows: u16) -> Cell {
    let axis = |pos: f32, size: f32, n: u16| -> u16 {
        if n == 0 || size.is_nan() || size <= 0.0 || !pos.is_finite() {
            return 0;
        }
        let i = (pos / size).floor().clamp(0.0, f32::from(n - 1));
        // Clamped to 0..n-1 above, so the cast is exact.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let i = i as u16;
        i
    };
    Cell {
        row: axis(rel.1, cell_size.1, rows),
        col: axis(rel.0, cell_size.0, cols),
    }
}

/// How a selection started by a primary press grows: Ctrl+Alt held makes it
/// a block (rectangle) whatever the click count, as kitty does; otherwise
/// a double click selects words, a triple click lines, and a single click
/// cells. Alt alone stays free: window managers often take Alt+drag.
#[must_use]
pub fn press_kind(clicks: u8, mods: Modifiers) -> SelKind {
    if mods.ctrl && mods.alt {
        return SelKind::Block;
    }
    match clicks {
        2 => SelKind::Word,
        3 => SelKind::Line,
        _ => SelKind::Cell,
    }
}

/// Whether a middle click pastes PRIMARY: unless the program asked for mouse
/// reports (Shift forces the paste).
#[must_use]
pub fn middle_paste_target(reporting: bool, shift: bool) -> bool {
    !reporting || shift
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn middle_click_pastes_primary_unless_reporting() {
        assert!(middle_paste_target(false, false));
        assert!(!middle_paste_target(true, false));
    }

    #[test]
    fn shift_middle_click_pastes_even_when_reporting() {
        assert!(middle_paste_target(true, true));
    }

    #[test]
    fn press_kind_follows_clicks_and_ctrl_alt() {
        let none = Modifiers::NONE;
        assert_eq!(press_kind(1, none), SelKind::Cell);
        assert_eq!(press_kind(2, none), SelKind::Word);
        assert_eq!(press_kind(3, none), SelKind::Line);
        let ctrl_alt = Modifiers::CTRL | Modifiers::ALT;
        for clicks in 1..=3 {
            assert_eq!(press_kind(clicks, ctrl_alt), SelKind::Block, "{clicks}");
        }
        // Shift (forcing a selection over mouse reports) keeps the block.
        assert_eq!(press_kind(1, ctrl_alt | Modifiers::SHIFT), SelKind::Block);
        // Either modifier alone is not a block.
        assert_eq!(press_kind(1, Modifiers::ALT), SelKind::Cell);
        assert_eq!(press_kind(1, Modifiers::CTRL), SelKind::Cell);
    }

    fn at(line: u64, offset: u32) -> Pos {
        Pos::new(witty_protocol::ScreenView::Primary, line, offset)
    }

    #[test]
    fn clicks_count_to_three_then_start_over() {
        let mut c = ClickCounter::default();
        assert_eq!(c.press(0.0, at(1, 1)), 1);
        assert_eq!(c.press(0.1, at(1, 1)), 2);
        assert_eq!(c.press(0.2, at(1, 1)), 3);
        assert_eq!(c.press(0.3, at(1, 1)), 1);
        // Too slow, or somewhere else: a new single click.
        assert_eq!(c.press(2.0, at(1, 1)), 1);
        assert_eq!(c.press(2.1, at(4, 1)), 1);
    }

    #[test]
    fn cell_at_maps_and_clamps() {
        let cell = |row, col| Cell { row, col };
        assert_eq!(cell_at((25.0, 41.0), (10.0, 20.0), 80, 24), cell(2, 2));
        assert_eq!(cell_at((-5.0, -5.0), (10.0, 20.0), 80, 24), cell(0, 0));
        assert_eq!(
            cell_at((9999.0, 9999.0), (10.0, 20.0), 80, 24),
            cell(23, 79)
        );
    }
}
