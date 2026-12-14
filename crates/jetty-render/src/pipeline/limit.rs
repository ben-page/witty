//! The most rows one instance buffer can draw.

use super::INSTANCE_SIZE;
use crate::grid::{CURSOR_SLOTS, SLOTS_PER_CELL};
use egui_wgpu::wgpu;

/// One instance buffer's slots on a device; the rows a grid draws are bounded by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridLimit {
    max_slots: u64,
}

impl GridLimit {
    /// A window with no device (the headless one): no grid is too big.
    pub const NONE: Self = Self {
        max_slots: u64::MAX,
    };

    /// The limit of `device`: its buffer size limit over the slot size.
    #[must_use]
    pub fn of_device(device: &wgpu::Device) -> Self {
        Self::from_buffer_size(device.limits().max_buffer_size)
    }

    /// The limit of a device whose buffers hold at most `bytes`.
    #[must_use]
    pub fn from_buffer_size(bytes: u64) -> Self {
        Self::from_slots(bytes / INSTANCE_SIZE)
    }

    /// The limit of a buffer holding at most `max_slots` instance slots.
    #[must_use]
    pub(crate) fn from_slots(max_slots: u64) -> Self {
        Self { max_slots }
    }

    /// The instance slots one buffer may hold.
    pub(super) fn max_slots(self) -> u64 {
        self.max_slots
    }

    /// Of a `cols` by `rows` grid, the rows one buffer draws: all of them, or as many as fit
    /// after the clear and the cursor's `CURSOR_SLOTS`. 0 when not one row fits, or when
    /// `cols` is 0.
    #[must_use]
    pub fn rows(self, cols: u16, rows: u16) -> u16 {
        let per_row = u64::from(cols) * SLOTS_PER_CELL as u64;
        let room = self.max_slots.saturating_sub(1 + CURSOR_SLOTS as u64);
        let Some(fit) = room.checked_div(per_row) else {
            return 0;
        };
        u16::try_from(fit).map_or(rows, |fit| fit.min(rows))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLOTS: u64 = SLOTS_PER_CELL as u64;
    const OVERHEAD: u64 = 1 + CURSOR_SLOTS as u64;

    #[test]
    fn the_rows_that_fit_match_the_planner() {
        let limit = GridLimit::from_buffer_size(wgpu::Limits::default().max_buffer_size);
        assert_eq!(limit.rows(1000, 1000), 958);
    }

    #[test]
    fn a_grid_under_the_limit_keeps_every_row() {
        let limit = GridLimit::from_buffer_size(wgpu::Limits::default().max_buffer_size);
        assert_eq!(limit.rows(200, 50), 50);
        assert_eq!(GridLimit::NONE.rows(u16::MAX, u16::MAX), u16::MAX);
    }

    #[test]
    fn a_limit_one_slot_short_of_the_grid_drops_a_row() {
        let full = OVERHEAD + 4 * 3 * SLOTS;
        assert_eq!(GridLimit::from_slots(full).rows(4, 3), 3);
        assert_eq!(GridLimit::from_slots(full - 1).rows(4, 3), 2);
    }

    #[test]
    fn a_limit_below_the_clear_the_cursor_and_one_row_draws_nothing() {
        assert_eq!(
            GridLimit::from_slots(OVERHEAD + 4 * SLOTS - 1).rows(4, 3),
            0
        );
        assert_eq!(GridLimit::from_slots(0).rows(4, 3), 0);
    }

    #[test]
    fn no_columns_draw_no_rows() {
        assert_eq!(GridLimit::NONE.rows(0, 5), 0);
    }

    #[test]
    fn a_fit_over_u16_max_rows_is_every_row() {
        // A fit of 65_536 rows truncates to 0 as a `u16`.
        let limit = GridLimit::from_slots(OVERHEAD + SLOTS * 65_536);
        assert_eq!(limit.rows(1, u16::MAX), u16::MAX);
    }
}
