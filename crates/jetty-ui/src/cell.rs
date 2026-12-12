//! A viewport cell of a terminal's grid. One type, row first, for every
//! caller: the pointer's cell, a mouse report, select mode's moves, a link
//! hover and the search and selection highlights, so none swaps the two by
//! hand.

/// The cell at viewport row `row` (0 at the top) and column `col` (0 at the
/// left).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Cell {
    /// The viewport row.
    pub row: u16,
    /// The column.
    pub col: u16,
}
