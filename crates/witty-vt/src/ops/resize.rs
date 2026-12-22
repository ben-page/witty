//! Resizing the terminal.

use crate::config::Size;
use crate::grid::{ColumnResize, SavedPlace, ScreenKind, Styles};
use crate::state::{DecMode, Screen, State};

/// Gives both screens `size`. The primary screen reflows and the alternate one truncates. Each screen's cursor and
/// saved cursor follow its text; a saved cursor whose text left the screen goes to the first row (text in history) or
/// the last (text dropped below). Margins cover the whole screen and tab stops follow the width. Origin mode is reset,
/// as xterm does.
pub(crate) fn resize(state: &mut State, size: Size) {
    if size == state.config.size {
        return;
    }
    for (kind, how) in [
        (ScreenKind::Primary, ColumnResize::Reflow),
        (ScreenKind::Alternate, ColumnResize::Truncate),
    ] {
        resize_screen(state.screens.get_mut(kind), &mut state.styles, size, how);
    }
    state.modes.set_dec(DecMode::Origin, false);
    state.config.size = size;
    state.size_report_due = true;
    // Forget rows lost below the cursor before growing can reuse their logical positions.
    if state.graphics.has_placements() {
        state.graphics.collect(&state.screens);
    }
    // A view whose top text now sits on the live screen follows the live screen again.
    if state.viewport.offset(&state.screens.active().grid) == 0 {
        state.viewport.scroll_to_bottom();
    }
}

fn resize_screen(screen: &mut Screen, styles: &mut Styles, size: Size, how: ColumnResize) {
    let mut cursor = screen.cursor.grid_cursor();
    let saved_cursor = screen.saved.map(|saved| saved.cursor.grid_cursor());
    let mut saved_place = saved_cursor.map(SavedPlace::from);
    if size.cols() != screen.grid.size().cols() {
        let resized = screen
            .grid
            .resize_cols(size, how, cursor, saved_cursor, styles);
        cursor = resized.cursor;
        saved_place = resized.saved;
    }
    if size.rows() != screen.grid.size().rows() {
        let resized = screen.grid.resize_rows(size.rows(), cursor);
        cursor = resized.cursor;
        if let Some(place) = saved_place.as_mut() {
            place.row += i64::from(resized.moved);
        }
    }
    screen.cursor.follow_grid(cursor);
    if let (Some(saved), Some(place)) = (screen.saved.as_mut(), saved_place) {
        saved.cursor.follow_grid(place.on_screen(size.rows()));
    }
    screen.margins.left = 0;
    screen.margins.right = size.cols() - 1;
    screen.margins.top = 0;
    screen.margins.bottom = size.rows() - 1;
    screen.tabs.resize(size.cols());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::state::{Cursor, SavedCursor};

    fn state() -> State {
        State::new(Config::new(Size::new(10, 4)))
    }

    #[test]
    fn resize_resets_margins_on_both_screens() {
        let mut state = state();
        for kind in [ScreenKind::Primary, ScreenKind::Alternate] {
            let margins = &mut state.screens.get_mut(kind).margins;
            margins.top = 1;
            margins.bottom = 2;
        }
        resize(&mut state, Size::new(10, 5));
        for kind in [ScreenKind::Primary, ScreenKind::Alternate] {
            let margins = state.screens.get(kind).margins;
            assert_eq!((margins.top, margins.bottom), (0, 4));
        }
    }

    #[test]
    fn resize_to_the_same_size_keeps_margins_and_origin_mode() {
        let mut state = state();
        let margins = &mut state.screens.get_mut(ScreenKind::Primary).margins;
        margins.top = 1;
        margins.bottom = 2;
        state.modes.set_dec(DecMode::Origin, true);
        resize(&mut state, Size::new(10, 4));
        let margins = state.screens.get(ScreenKind::Primary).margins;
        assert_eq!((margins.top, margins.bottom), (1, 2));
        assert!(state.modes.dec(DecMode::Origin));
    }

    #[test]
    fn resize_extends_tab_stops() {
        let mut state = state();
        resize(&mut state, Size::new(20, 4));
        for kind in [ScreenKind::Primary, ScreenKind::Alternate] {
            assert!(state.screens.get(kind).tabs.is_stop(16));
        }
    }

    #[test]
    fn resize_moves_and_clamps_the_saved_cursor() {
        let mut state = state();
        let screen = state.screens.get_mut(ScreenKind::Primary);
        screen.cursor.move_to(3, 0);
        screen.saved = Some(SavedCursor {
            cursor: Cursor::at(3, 9, false),
            charsets: screen.charsets,
            origin: false,
        });
        resize(&mut state, Size::new(5, 2));
        let saved = state.screens.get(ScreenKind::Primary).saved.unwrap();
        assert_eq!((saved.cursor.row(), saved.cursor.col()), (1, 4));
    }
}
