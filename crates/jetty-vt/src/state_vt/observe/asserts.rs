//! The round trip's assertions: a target fed the written bytes observes what the source does, and a failure names the
//! first field that differs.

use std::fmt::Debug;
use std::time::Instant;

use super::{Observed, ObservedScreen, ObservedStyle, observe};
use crate::config::Config;
use crate::event::Discard;
use crate::grid::{ObservedRow, ScreenKind};
use crate::terminal::Terminal;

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
