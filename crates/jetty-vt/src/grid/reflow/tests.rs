//! Tests for resizing a grid.

use super::super::{Cell, CellKind, LineOffset, MarkKinds, Point};
use super::*;
use crate::config::Size;
use crate::grid::History;
use crate::grid::testing::{
    check_invariants, check_reflow_against_full_rewrap, grid, history_text, row, screen_text,
    wrapped,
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
    let cursor = grid.resize_cols(cols, ColumnResize::Reflow, at, &mut Styles::new());
    check_invariants(grid);
    cursor
}

pub(super) fn at(line: u64, offset: u32) -> LineOffset {
    LineOffset { line, offset }
}

mod cap;
mod cases;
mod cols;
mod rows;
