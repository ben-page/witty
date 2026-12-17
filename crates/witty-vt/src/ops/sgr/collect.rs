//! Style and link garbage collection: which interned styles are still referenced, and which links those styles
//! refer to.

use crate::grid::{Row, ScreenKind};
use crate::state::State;

/// Frees the styles that no cell, pen, erase style or saved cursor of either screen refers to, then the links no
/// remaining style refers to.
pub(super) fn collect_styles(state: &mut State) {
    let kinds = [ScreenKind::Primary, ScreenKind::Alternate];
    let live = kinds.into_iter().flat_map(|kind| {
        let screen = state.screens.get(kind);
        let history = screen.grid.history().iter();
        let cells = screen
            .grid
            .rows()
            .iter()
            .chain(history)
            .flat_map(Row::cells);
        let cursors = [Some(screen.cursor), screen.saved.map(|saved| saved.cursor)];
        let pens = cursors
            .into_iter()
            .flatten()
            .flat_map(|c| [c.pen(), c.erase()]);
        cells.map(|cell| cell.style()).chain(pens)
    });
    state.styles.collect(live);
    state.links.collect(state.styles.links());
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::config::{Config, Size};
    use crate::event::Discard;
    use crate::grid::{Cell, Color, Style, StyleId, Styles};
    use crate::ops::Ctx;
    use crate::ops::sgr::{SgrChange, sgr};
    use crate::state::SavedCursor;

    fn fg(color: Color) -> Style {
        Style {
            fg: color,
            ..Style::default()
        }
    }

    /// A state of `size` whose primary saved cursor alone holds two styles, its pen and erase style; the live
    /// cursor is back on the default.
    fn with_saved_pens(size: Size) -> (State, StyleId, StyleId) {
        let mut state = State::new(Config::new(size));
        let pen = state.styles.intern(&fg(Color::Rgb(1, 2, 3)));
        let erase = state.styles.intern(&fg(Color::Rgb(4, 5, 6)));
        let screen = state.screens.active_mut();
        screen.cursor.set_pens(pen, erase);
        screen.saved = Some(SavedCursor {
            cursor: screen.cursor,
            charsets: screen.charsets,
            origin: false,
        });
        screen.cursor.set_pens(StyleId::DEFAULT, StyleId::DEFAULT);
        (state, pen, erase)
    }

    #[test]
    fn a_saved_cursors_pens_survive_a_collection() {
        let (mut state, pen, erase) = with_saved_pens(Size::new(4, 2));
        collect_styles(&mut state);
        assert_eq!(*state.styles.get(pen), fg(Color::Rgb(1, 2, 3)));
        assert_eq!(*state.styles.get(erase), fg(Color::Rgb(4, 5, 6)));
    }

    #[test]
    fn links_live_while_a_live_style_refers_to_them() {
        let mut state = State::new(Config::new(Size::new(4, 2)));
        let kept = state.links.intern(None, "kept").ok();
        let dropped = state.links.intern(None, "dropped").ok();
        let linked = |link| Style {
            link,
            ..Style::default()
        };
        let pen = state.styles.intern(&linked(kept));
        state.styles.intern(&linked(dropped));
        state
            .screens
            .active_mut()
            .cursor
            .set_pens(pen, StyleId::DEFAULT);
        collect_styles(&mut state);
        assert_eq!(state.links.len(), 1);
        let uri = |link: Option<_>| {
            link.and_then(|l| state.links.get(l))
                .map(|link| link.uri().to_owned())
        };
        assert_eq!(uri(kept).as_deref(), Some("kept"));
        assert_eq!(uri(dropped), None);
    }

    /// The primary history rows the churn tests hold: 1,000,000 cells at 100 columns, so a collection walks over
    /// 15 times the cells the floor's growth pays for at [`Styles::WALK_PER_STYLE`].
    const HISTORY_ROWS: usize = 10_000;

    /// The styles only one place holds: the primary saved cursor's two pens, and the primary history's cells.
    struct Held {
        pen: StyleId,
        erase: StyleId,
        history: StyleId,
    }

    /// `with_saved_pens` at 100 columns with [`HISTORY_ROWS`] rows of history in `history`, on the alternate screen.
    fn churning(history: Style) -> (State, Held) {
        let (mut state, pen, erase) = with_saved_pens(Size::new(100, 2));
        let history = state.styles.intern(&history);
        let grid = &mut state.screens.active_mut().grid;
        let cols = usize::from(grid.size().cols());
        let last = grid.size().rows() - 1;
        for _ in 0..HISTORY_ROWS {
            grid.row_mut(0).fill(0..cols, Cell::new('h', history));
            grid.scroll_up(0..=last, 1, Cell::BLANK);
        }
        assert_eq!(grid.history().len(), HISTORY_ROWS);
        state.screens.switch_to(ScreenKind::Alternate);
        (
            state,
            Held {
                pen,
                erase,
                history,
            },
        )
    }

    /// The cells of both screens, history included: what a collection walks besides the pens.
    fn cells(state: &State) -> usize {
        [ScreenKind::Primary, ScreenKind::Alternate]
            .into_iter()
            .map(|kind| {
                let grid = &state.screens.get(kind).grid;
                grid.rows()
                    .iter()
                    .chain(grid.history().iter())
                    .map(Row::len)
                    .sum::<usize>()
            })
            .sum()
    }

    /// Sets `pens` pens through SGR, each a new truecolor foreground and background, as a truecolor animation does
    /// (two new styles a pen: the pen and its erase style). Returns, for each collection, how many styles the table
    /// had grown by since the previous one left it.
    fn churn(state: &mut State, pens: u32) -> Vec<usize> {
        let now = Instant::now();
        let mut grown = Vec::new();
        let mut left = state.styles.len();
        for n in 0..pens {
            let before = state.styles.len();
            let [_, r, g, b] = n.to_be_bytes();
            let changes = [
                SgrChange::Foreground(Color::Rgb(r, g, b)),
                SgrChange::Background(Color::Rgb(b, g, r)),
            ];
            sgr(
                &mut Ctx {
                    state,
                    sink: &mut Discard,
                    now,
                },
                changes,
            );
            let after = state.styles.len();
            if after < before {
                grown.push(before + 2 - left);
                left = after;
            }
        }
        grown
    }

    #[test]
    fn a_style_churn_collects_no_more_often_than_it_grows() {
        let (mut state, _) = churning(Style::default());
        let walked = cells(&state);
        let grown = churn(&mut state, 200_000);
        assert!(grown.len() >= 3, "the churn should collect: {grown:?}");
        // The first collection is due at the floor: no walk was measured before it.
        for (n, &grown) in grown.iter().enumerate().skip(1) {
            assert!(
                grown * Styles::WALK_PER_STYLE > walked,
                "collection {n} walked {walked} cells after {grown} new styles, over {} a style",
                Styles::WALK_PER_STYLE
            );
        }
    }

    #[test]
    fn a_style_only_the_history_holds_survives_the_churn() {
        let (mut state, held) = churning(fg(Color::Rgb(7, 8, 9)));
        let grown = churn(&mut state, 120_000);
        assert!(grown.len() >= 2, "the churn should collect: {grown:?}");
        assert_eq!(*state.styles.get(held.history), fg(Color::Rgb(7, 8, 9)));
        let history = state.screens.get(ScreenKind::Primary).grid.history();
        assert!(
            history
                .iter()
                .flat_map(Row::cells)
                .all(|cell| cell.style() == held.history)
        );
    }

    #[test]
    fn a_style_only_a_saved_cursor_holds_survives_the_churn() {
        let (mut state, held) = churning(Style::default());
        let grown = churn(&mut state, 120_000);
        assert!(grown.len() >= 2, "the churn should collect: {grown:?}");
        assert_eq!(*state.styles.get(held.pen), fg(Color::Rgb(1, 2, 3)));
        assert_eq!(*state.styles.get(held.erase), fg(Color::Rgb(4, 5, 6)));
    }
}
