//! The round trip's projection: everything a terminal's state lets a program or the host observe, with styles and
//! links resolved, so two terminals compare equal exactly when the writer recreated the state.
//!
//! Every struct is read by an exhaustive destructuring (types with private fields do it in their own module's
//! `observe`), so a field added later does not compile until the projection says whether it round trips. A field
//! skipped is bound to `_` beside the reason it is not carried, from the list in
//! `docs/engineering/witty-vt/state-writer.md`.

use std::sync::Arc;

use crate::config::Config;
use crate::dispatch::Hooked;
use crate::grid::{
    Attrs, Blink, CellKind, Color, Links, ObservedLink, ObservedRow, ScreenKind, Style, StyleId,
    Underline,
};
use crate::state::{
    Charsets, CursorStyle, DecMode, Margins, Modes, ObservedCursor, ObservedKitty, ObservedTabs,
    ObservedTitles, SavedCursor, Screen, State,
};
use crate::terminal::Terminal;

mod asserts;

pub(crate) use asserts::{
    Excusal, assert_observe_the_same, assert_observe_the_same_excusing, assert_round_trips,
    assert_terminal_round_trips, assert_terminal_round_trips_to_cap, differences_excusing,
};

/// A style resolved: its link is the link itself, not where it is interned.
#[derive(Debug, PartialEq)]
pub(crate) struct ObservedStyle {
    pub(crate) fg: Color,
    pub(crate) bg: Color,
    pub(crate) underline_color: Color,
    pub(crate) attrs: Attrs,
    pub(crate) underline: Underline,
    pub(crate) blink: Blink,
    pub(crate) link: Option<ObservedLink>,
}

/// What `DECSC` saved on a screen.
#[derive(Debug, PartialEq)]
pub(crate) struct ObservedSaved {
    pub(crate) cursor: ObservedCursor<ObservedStyle>,
    pub(crate) charsets: Charsets,
    pub(crate) origin: bool,
}

/// What belongs to each screen: its rows, its saved cursor and its kitty stack.
#[derive(Debug, PartialEq)]
pub(crate) struct ObservedScreen {
    pub(crate) history: Vec<ObservedRow<ObservedStyle>>,
    pub(crate) rows: Vec<ObservedRow<ObservedStyle>>,
    pub(crate) saved: Option<ObservedSaved>,
    pub(crate) kitty: ObservedKitty,
}

/// A terminal's observable state.
#[derive(Debug, PartialEq)]
pub(crate) struct Observed {
    /// The writer's precondition: the target is built from the same configuration, size included.
    pub(crate) config: Config,
    pub(crate) overrides: crate::ColorOverrides,
    pub(crate) primary: ObservedScreen,
    pub(crate) alternate: ObservedScreen,
    pub(crate) active: ScreenKind,
    /// The primary cursor's row and column while the alternate screen is active, else `None`: a resize's reflow is
    /// anchored to the primary's cursor, so its place is carried, though its pen, pending wrap and the rest of
    /// the inactive screen's cursor are not.
    pub(crate) primary_place: Option<(u16, u16)>,
    /// The active screen's cursor, margins, tab stops and charsets: a switch gives them to the other screen, so the
    /// inactive screen's are not carried.
    pub(crate) cursor: ObservedCursor<ObservedStyle>,
    pub(crate) margins: Margins,
    pub(crate) tabs: ObservedTabs,
    pub(crate) charsets: Charsets,
    pub(crate) modes: Modes,
    pub(crate) cursor_style: CursorStyle,
    pub(crate) titles: ObservedTitles,
    pub(crate) cwd: Option<Arc<[u8]>>,
    /// The bytes of the sequence, string or character the parser has begun and not finished, rebuilt from its state.
    pub(crate) parser_pending: Vec<u8>,
    /// The DCS in progress that a table row matched.
    pub(crate) hooked: Hooked,
}

/// The observable state of `t`.
pub(crate) fn observe(t: &Terminal) -> Observed {
    let (parser, hooked, state) = t.observe_parts();
    // Not carried (`docs/engineering/witty-vt/state-writer.md`): `styles` and `links` are interning tables,
    // through which every cell and pen is compared resolved, and their bookkeeping is not carried; `last_printed`,
    // because recreating it prints a character; `sync`, a synchronized update's deadline and counts, and `viewport`,
    // the host's scroll position, which a new server starts fresh. Mode `?2026` itself is in `modes`.
    let State {
        colors: crate::colors::Colors { overrides, base: _ }, // The host supplies the current base palette.
        config,
        cell_pixels: _, // Supplied by the host, from the PTY or the next window resize.
        size_report_due: _, // The new host requests one report.
        graphics: _,    // Encoded images and pending transfers expire at server upgrade.
        screens,
        modes,
        styles,
        links,
        cursor_style,
        last_printed: _,
        elsewhere: _, // The new host asks again before feeding text.
        command: _, // Its positions name lines of this host only; replaying the marks finds the command again.
        title,
        sync: _,
        viewport: _,
        cwd,
    } = state;
    let resolve = |id: StyleId| resolve_style(styles.get(id), links);
    let (primary, alternate, active) = screens.observe();
    let primary_place =
        (active == ScreenKind::Alternate).then(|| (primary.cursor.row(), primary.cursor.col()));
    // The active screen's grid, saved cursor and kitty stack are observed with the screen, below.
    let Screen {
        grid: _,
        cursor,
        saved,
        margins,
        tabs,
        charsets,
        kitty: _,
    } = match active {
        ScreenKind::Primary => primary,
        ScreenKind::Alternate => alternate,
    };
    let mut primary = observe_screen(primary, &resolve);
    let mut alternate = observe_screen(alternate, &resolve);
    let rows = match active {
        ScreenKind::Primary => &mut primary.rows,
        ScreenKind::Alternate => &mut alternate.rows,
    };
    // A cursor the save holds is restored from it (`ESC 8`), its pending wrap with it.
    let held = SavedCursor {
        cursor: *cursor,
        charsets: *charsets,
        origin: modes.dec(DecMode::Origin),
    };
    let cursor = cursor.observe(&resolve);
    let cursor = if saved.as_ref() == Some(&held) {
        cursor
    } else {
        mask_unheld_pending_wrap(cursor, rows)
    };
    Observed {
        config: config.clone(),
        overrides: overrides.clone(),
        primary,
        alternate,
        active,
        primary_place,
        cursor,
        margins: *margins,
        tabs: tabs.observe(config.size.cols()),
        charsets: *charsets,
        modes: modes.observe(),
        cursor_style: observe_cursor_style(*cursor_style),
        titles: title.observe(),
        cwd: cwd.clone(),
        parser_pending: parser.observe(),
        // An upgrade drains in-flight graphics to ST without replaying content.
        hooked: if hooked == Hooked::Sixel {
            Hooked::None
        } else {
            hooked
        },
    }
}

fn observe_screen(screen: &Screen, resolve: &impl Fn(StyleId) -> ObservedStyle) -> ObservedScreen {
    // A switch overwrites the inactive screen's cursor, margins, tab stops and charsets with the active screen's, so
    // they are not carried, except the primary cursor's place under the alternate screen (`Observed::primary_place`);
    // the active screen's are observed once, in `Observed`.
    let Screen {
        grid,
        cursor: _,
        saved,
        margins: _,
        tabs: _,
        charsets: _,
        kitty,
    } = screen;
    let size = grid.size();
    let (one_row, one_column) = (size.rows() == 1, size.cols() == 1);
    let mut grid = grid.observe(resolve);
    if one_row || one_column {
        mask_last_column_tab_starts(&mut grid.history, one_column);
        mask_last_column_tab_starts(&mut grid.rows, one_column);
    }
    let saved = saved.as_ref().map(|saved| observe_saved(saved, resolve));
    ObservedScreen {
        history: grid.history,
        rows: grid.rows,
        saved,
        kitty: kitty.observe(),
    }
}

/// A tab start in the last column is not carried on a one-column screen, nor in a wrapped row on a one-row screen
/// (`docs/engineering/witty-vt/state-writer.md`), so it is not compared there: the writer makes it in the
/// column to its left, which a one-column screen lacks, and moves it into a wrapped row from the next row, which on a
/// one-row screen has scrolled that row away. `every_row` masks every row's, else only the wrapped rows'. Any other
/// tab start is compared.
fn mask_last_column_tab_starts(rows: &mut [ObservedRow<ObservedStyle>], every_row: bool) {
    for row in rows.iter_mut().filter(|row| every_row || row.wraps) {
        if let Some(last) = row.cells.last_mut() {
            last.tab_start = false;
        }
    }
}

/// What a live pending wrap the screen's save does not hold cannot carry is not compared
/// (`docs/engineering/witty-vt/state-writer.md`). The wrap is made by printing its cell again. No print leaves
/// a wrap pending on a leading spacer (a wide character printed in the last column wraps; a narrow one replaces the
/// spacer), so there the wrap is not compared; a scroll under a pending wrap (`SU`) makes one. A print clears a tab
/// start, so under the wrap the tab start is not compared; ICH, a shrink or `ESC 8` leaves one there. A saved
/// cursor, a held one, and any other cell are compared.
fn mask_unheld_pending_wrap(
    mut cursor: ObservedCursor<ObservedStyle>,
    rows: &mut [ObservedRow<ObservedStyle>],
) -> ObservedCursor<ObservedStyle> {
    if !cursor.pending_wrap {
        return cursor;
    }
    let Some(cell) = rows
        .get_mut(usize::from(cursor.row))
        .and_then(|row| row.cells.get_mut(usize::from(cursor.col)))
    else {
        return cursor;
    };
    if cell.kind == CellKind::LeadingSpacer {
        cursor.pending_wrap = false;
    }
    cell.tab_start = false;
    cursor
}

fn observe_saved(
    saved: &SavedCursor,
    resolve: &impl Fn(StyleId) -> ObservedStyle,
) -> ObservedSaved {
    let SavedCursor {
        cursor,
        charsets,
        origin,
    } = saved;
    ObservedSaved {
        cursor: cursor.observe(resolve),
        charsets: *charsets,
        origin: *origin,
    }
}

fn observe_cursor_style(style: CursorStyle) -> CursorStyle {
    let CursorStyle { shape, blink } = style;
    CursorStyle { shape, blink }
}

fn resolve_style(style: &Style, links: &Links) -> ObservedStyle {
    let Style {
        fg,
        bg,
        underline_color,
        attrs,
        underline,
        blink,
        link,
    } = *style;
    ObservedStyle {
        fg,
        bg,
        underline_color,
        attrs,
        underline,
        blink,
        link: link.map(|id| {
            links
                .get(id)
                .expect("a style's link is held while the style is")
                .observe()
        }),
    }
}
