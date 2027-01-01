//! Tests for resizing a grid.

use super::super::{Cell, CellKind, CommandRow, MarkKinds, Point};
use super::*;
use crate::config::Size;
use crate::grid::History;
use crate::grid::testing::{
    at, check_invariants, check_reflow_against_full_rewrap, check_same_grid, grid, history_text,
    replace_row, row, screen_text, wrapped,
};

pub(super) fn cursor(row: u16, col: u16) -> GridCursor {
    GridCursor {
        row,
        col,
        pending_wrap: false,
    }
}

pub(super) fn pending(row: u16, col: u16) -> GridCursor {
    GridCursor {
        pending_wrap: true,
        ..cursor(row, col)
    }
}

pub(super) fn reflow(grid: &mut Grid, cols: u16, at: GridCursor) -> GridCursor {
    let to = Size::new(cols, grid.size().rows());
    let resized = grid.resize_cols(to, ColumnResize::Reflow, at, None, &mut Styles::new());
    check_invariants(grid);
    resized.cursor
}

mod cap;
mod cases;
mod cols;
mod elsewhere;
mod rows;
mod saved;
