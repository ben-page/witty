//! The round trip's projection: everything a terminal's state lets a program or the host observe, with styles and
//! links resolved, so two terminals compare equal exactly when the writer recreated the state.
//!
//! Every struct is read by an exhaustive destructuring (types with private fields do it in their own module's
//! `observe`), so a field added later does not compile until the projection says whether it round trips. A field
//! skipped is bound to `_` beside the reason it is not carried, from the list in `docs/engineering/jetty-vt.md`
//! § The state writer.

use std::fmt::Debug;
use std::sync::Arc;
use std::time::Instant;

use crate::config::Config;
use crate::dispatch::Hooked;
use crate::event::Discard;
use crate::grid::{
    Attrs, Blink, CellKind, Color, Links, ObservedLink, ObservedRow, ScreenKind, Style, StyleId,
    Underline,
};
use crate::state::{
    Charsets, CursorStyle, DecMode, Margins, Modes, ObservedCursor, ObservedKitty, ObservedTabs,
    ObservedTitles, SavedCursor, Screen, State,
};
use crate::terminal::Terminal;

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
    pub(crate) primary: ObservedScreen,
    pub(crate) alternate: ObservedScreen,
    pub(crate) active: ScreenKind,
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
    // Not carried (`docs/engineering/jetty-vt.md` § The state writer): `styles` and `links` are interning tables,
    // through which every cell and pen is compared resolved, and their bookkeeping is not carried; `last_printed`,
    // because recreating it prints a character; `sync`, a synchronized update's deadline and counts, and `viewport`,
    // the host's scroll position, which a new server starts fresh. Mode `?2026` itself is in `modes`.
    let State {
        config,
        screens,
        modes,
        styles,
        links,
        cursor_style,
        last_printed: _,
        title,
        sync: _,
        viewport: _,
        cwd,
    } = state;
    let resolve = |id: StyleId| resolve_style(styles.get(id), links);
    let (primary, alternate, active) = screens.observe();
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
        primary,
        alternate,
        active,
        cursor,
        margins: *margins,
        tabs: tabs.observe(config.size.cols()),
        charsets: *charsets,
        modes: modes.observe(),
        cursor_style: observe_cursor_style(*cursor_style),
        titles: title.observe(),
        cwd: cwd.clone(),
        parser_pending: parser.observe(),
        hooked,
    }
}

fn observe_screen(screen: &Screen, resolve: &impl Fn(StyleId) -> ObservedStyle) -> ObservedScreen {
    // A switch overwrites the inactive screen's cursor, margins, tab stops and charsets with the active screen's, so
    // they are not carried; the active screen's are observed once, in `Observed`.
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
/// (`docs/engineering/jetty-vt.md` § The state writer), so it is not compared there: the writer makes it in the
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
/// (`docs/engineering/jetty-vt.md` § The state writer). The wrap is made by printing its cell again. No print leaves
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

/// Feeds `input` to a terminal built from `config`, writes its state, feeds the bytes to a fresh terminal built from
/// the same `config`, and asserts that both observe the same. A failure names the first field that differs and shows
/// the input and the written bytes escaped.
#[track_caller]
pub(crate) fn assert_round_trips(config: &Config, input: &[u8]) {
    let mut source = Terminal::new(config.clone());
    source.feed(input, Instant::now(), &mut Discard);
    assert_terminal_round_trips(&source, input);
}

/// Writes the state of `source`, which `input` describes, feeds the bytes to a fresh terminal built from the
/// configuration `source` has now (its size after a resize), asserts that both observe the same, and returns the
/// target, so a test can feed both further.
#[track_caller]
pub(crate) fn assert_terminal_round_trips(source: &Terminal, input: &[u8]) -> Terminal {
    let written = source.state_as_vt();
    let (_, _, state) = source.observe_parts();
    let mut target = Terminal::new(state.config.clone());
    target.feed(&written, Instant::now(), &mut Discard);
    assert_observe_the_same(source, &target, input, &written);
    target
}

/// [`assert_terminal_round_trips`], except that a primary history over its cap (only a reflow leaves one) is
/// compared as its newest cap rows, which is what the target, reading the rows into a history held to its cap, keeps.
#[track_caller]
pub(crate) fn assert_terminal_round_trips_to_cap(source: &Terminal, input: &[u8]) {
    let written = source.state_as_vt();
    let (_, _, state) = source.observe_parts();
    let mut target = Terminal::new(state.config.clone());
    target.feed(&written, Instant::now(), &mut Discard);
    let history = state.screens.get(ScreenKind::Primary).grid.history();
    let mut want = observe(source);
    want.primary
        .history
        .drain(..history.len().saturating_sub(history.cap()));
    assert_observed_the_same(&want, &observe(&target), input, &written, "");
}

/// Asserts that `source`, which `input` describes, and `target`, fed `written`, observe the same. A failure names the
/// first field that differs and shows both byte strings escaped.
#[track_caller]
pub(crate) fn assert_observe_the_same(
    source: &Terminal,
    target: &Terminal,
    input: &[u8],
    written: &[u8],
) {
    assert_observed_the_same(&observe(source), &observe(target), input, written, "");
}

/// [`assert_observe_the_same`], its failure followed by `note`, a line on what the failure means.
#[track_caller]
pub(crate) fn assert_observe_the_same_noting(
    source: &Terminal,
    target: &Terminal,
    input: &[u8],
    written: &[u8],
    note: &str,
) {
    let note = format!("\n{note}");
    assert_observed_the_same(&observe(source), &observe(target), input, written, &note);
}

/// Asserts that `want`, observed of a source `input` describes, and `got`, observed of a target fed `written`, are
/// the same, as [`assert_observe_the_same`] does; a failure ends with `note`.
#[track_caller]
fn assert_observed_the_same(
    want: &Observed,
    got: &Observed,
    input: &[u8],
    written: &[u8],
    note: &str,
) {
    let input = input.escape_ascii();
    let written = written.escape_ascii();
    if let Some(difference) = first_difference(want, got) {
        panic!(
            "the round trip differs at {difference}\n input:   {input}\n written: {written}{note}"
        );
    }
    assert_eq!(want, got, "input: {input}\nwritten: {written}{note}");
}

/// The path and both values of the first field that differs between `source` and `target`, walked in the order of
/// the written bytes' effect: screens and their rows first, then the shared state.
fn first_difference(source: &Observed, target: &Observed) -> Option<String> {
    let Observed {
        config,
        primary,
        alternate,
        active,
        cursor,
        margins,
        tabs,
        charsets,
        modes,
        cursor_style,
        titles,
        cwd,
        parser_pending,
        hooked,
    } = source;
    differs("config", config, &target.config)
        .or_else(|| screen_difference("primary", primary, &target.primary))
        .or_else(|| screen_difference("alternate", alternate, &target.alternate))
        .or_else(|| differs("active", active, &target.active))
        .or_else(|| differs("cursor", cursor, &target.cursor))
        .or_else(|| differs("margins", margins, &target.margins))
        .or_else(|| differs("tabs", tabs, &target.tabs))
        .or_else(|| differs("charsets", charsets, &target.charsets))
        .or_else(|| differs("modes", modes, &target.modes))
        .or_else(|| differs("cursor_style", cursor_style, &target.cursor_style))
        .or_else(|| differs("titles", titles, &target.titles))
        .or_else(|| differs("cwd", cwd, &target.cwd))
        .or_else(|| {
            differs(
                "parser_pending",
                &parser_pending.escape_ascii().to_string(),
                &target.parser_pending.escape_ascii().to_string(),
            )
        })
        .or_else(|| differs("hooked", hooked, &target.hooked))
}

fn screen_difference(
    path: &str,
    source: &ObservedScreen,
    target: &ObservedScreen,
) -> Option<String> {
    let ObservedScreen {
        history,
        rows,
        saved,
        kitty,
    } = source;
    rows_difference(&format!("{path}.history"), history, &target.history)
        .or_else(|| rows_difference(&format!("{path}.rows"), rows, &target.rows))
        .or_else(|| differs(&format!("{path}.saved"), saved, &target.saved))
        .or_else(|| differs(&format!("{path}.kitty"), kitty, &target.kitty))
}

fn rows_difference(
    path: &str,
    source: &[ObservedRow<ObservedStyle>],
    target: &[ObservedRow<ObservedStyle>],
) -> Option<String> {
    // Rows are compared whole first, so a path is formatted only for the row that differs.
    source
        .iter()
        .zip(target)
        .enumerate()
        .find(|(_, (source, target))| source != target)
        .and_then(|(i, (source, target))| row_difference(&format!("{path}[{i}]"), source, target))
        .or_else(|| differs(&format!("{path}.len()"), &source.len(), &target.len()))
}

fn row_difference(
    path: &str,
    source: &ObservedRow<ObservedStyle>,
    target: &ObservedRow<ObservedStyle>,
) -> Option<String> {
    let ObservedRow {
        cells,
        wraps,
        marks,
        exit_status,
        cwd,
        zero_width,
    } = source;
    cells
        .iter()
        .zip(&target.cells)
        .enumerate()
        .find_map(|(col, (source, target))| {
            differs(&format!("{path}.cells[{col}]"), source, target)
        })
        .or_else(|| {
            differs(
                &format!("{path}.cells.len()"),
                &cells.len(),
                &target.cells.len(),
            )
        })
        .or_else(|| differs(&format!("{path}.wraps"), wraps, &target.wraps))
        .or_else(|| differs(&format!("{path}.marks"), marks, &target.marks))
        .or_else(|| {
            differs(
                &format!("{path}.exit_status"),
                exit_status,
                &target.exit_status,
            )
        })
        .or_else(|| differs(&format!("{path}.cwd"), cwd, &target.cwd))
        .or_else(|| {
            differs(
                &format!("{path}.zero_width"),
                zero_width,
                &target.zero_width,
            )
        })
}

fn differs<T: PartialEq + Debug>(path: &str, source: &T, target: &T) -> Option<String> {
    (source != target).then(|| format!("{path}:\n source: {source:?}\n target: {target:?}"))
}
