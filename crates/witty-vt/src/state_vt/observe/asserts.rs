//! The round trip's assertions: a target fed the written bytes observes what the source does, and a failure names the
//! first field that differs.

use std::collections::BTreeSet;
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

/// [`assert_observe_the_same`], except that a difference `excused` covers does not fail: a path as a failure prints
/// it covers itself and the paths under it. A failure is followed by `note`, a line on what it means. Returns the
/// excuses that covered a difference.
#[track_caller]
pub(crate) fn assert_observe_the_same_excusing(
    source: &Terminal,
    target: &Terminal,
    input: &[u8],
    written: &[u8],
    note: &str,
    excused: &[&str],
) -> BTreeSet<String> {
    let note = format!("\n{note}");
    assert_observed_the_same_excusing(
        &observe(source),
        &observe(target),
        input,
        written,
        &note,
        excused,
    )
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
    assert_observed_the_same_excusing(want, got, input, written, note, &[]);
}

#[track_caller]
fn assert_observed_the_same_excusing(
    want: &Observed,
    got: &Observed,
    input: &[u8],
    written: &[u8],
    note: &str,
    excused: &[&str],
) -> BTreeSet<String> {
    let input = input.escape_ascii();
    let written = written.escape_ascii();
    let Excusal { first, used } = differences_excusing(want, got, excused);
    if let Some(difference) = first {
        panic!(
            "the round trip differs at {difference}\n input:   {input}\n written: {written}{note}"
        );
    }
    if used.is_empty() {
        assert_eq!(want, got, "input: {input}\nwritten: {written}{note}");
    }
    used
}

/// What a walk of two observations finds: the first difference no excuse covers, and the excuses that covered one.
pub(crate) struct Excusal {
    pub(crate) first: Option<String>,
    pub(crate) used: BTreeSet<String>,
}

/// Walks `source` and `target` for their differences, in the order of the written bytes' effect: screens and their
/// rows first, then the shared state. The first difference no entry of `excused` covers is `first`; one an entry
/// covers is recorded in `used`, and the walk goes on. An entry covers its path and the paths under it (the next
/// character is `.` or `[`), never a longer name. With `excused` empty, `first` is the first difference.
pub(crate) fn differences_excusing(
    source: &Observed,
    target: &Observed,
    excused: &[&str],
) -> Excusal {
    let mut walk = Walk {
        excused,
        excusal: Excusal {
            first: None,
            used: BTreeSet::new(),
        },
    };
    walk.observed(source, target);
    walk.excusal
}

struct Walk<'a> {
    excused: &'a [&'a str],
    excusal: Excusal,
}

impl Walk<'_> {
    fn observed(&mut self, source: &Observed, target: &Observed) {
        let Observed {
            config,
            overrides,
            primary,
            alternate,
            active,
            primary_place,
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
        self.differs("config", config, &target.config);
        self.differs("overrides", overrides, &target.overrides);
        self.screen("primary", primary, &target.primary);
        self.screen("alternate", alternate, &target.alternate);
        self.differs("active", active, &target.active);
        self.differs("primary_place", primary_place, &target.primary_place);
        self.differs("cursor", cursor, &target.cursor);
        self.differs("margins", margins, &target.margins);
        self.differs("tabs", tabs, &target.tabs);
        self.differs("charsets", charsets, &target.charsets);
        self.differs("modes", modes, &target.modes);
        self.differs("cursor_style", cursor_style, &target.cursor_style);
        self.differs("titles", titles, &target.titles);
        self.differs("cwd", cwd, &target.cwd);
        self.differs(
            "parser_pending",
            &parser_pending.escape_ascii().to_string(),
            &target.parser_pending.escape_ascii().to_string(),
        );
        self.differs("hooked", hooked, &target.hooked);
    }

    fn screen(&mut self, path: &str, source: &ObservedScreen, target: &ObservedScreen) {
        let ObservedScreen {
            history,
            rows,
            saved,
            kitty,
        } = source;
        self.rows(&format!("{path}.history"), history, &target.history);
        self.rows(&format!("{path}.rows"), rows, &target.rows);
        self.differs(&format!("{path}.saved"), saved, &target.saved);
        self.differs(&format!("{path}.kitty"), kitty, &target.kitty);
    }

    fn rows(
        &mut self,
        path: &str,
        source: &[ObservedRow<ObservedStyle>],
        target: &[ObservedRow<ObservedStyle>],
    ) {
        // Rows are compared whole first, so a path is formatted only for a row that differs.
        for (i, (source, target)) in source.iter().zip(target).enumerate() {
            if source != target {
                self.row(&format!("{path}[{i}]"), source, target);
            }
        }
        self.differs(&format!("{path}.len()"), &source.len(), &target.len());
    }

    fn row(
        &mut self,
        path: &str,
        source: &ObservedRow<ObservedStyle>,
        target: &ObservedRow<ObservedStyle>,
    ) {
        let ObservedRow {
            cells,
            wraps,
            elsewhere,
            marks,
            failed,
            exit_status,
            cwd,
            zero_width,
        } = source;
        for (col, (source, target)) in cells.iter().zip(&target.cells).enumerate() {
            if source != target {
                self.differs(&format!("{path}.cells[{col}]"), source, target);
            }
        }
        self.differs(
            &format!("{path}.cells.len()"),
            &cells.len(),
            &target.cells.len(),
        );
        self.differs(&format!("{path}.wraps"), wraps, &target.wraps);
        self.differs(&format!("{path}.elsewhere"), elsewhere, &target.elsewhere);
        self.differs(&format!("{path}.marks"), marks, &target.marks);
        self.differs(&format!("{path}.failed"), failed, &target.failed);
        self.differs(
            &format!("{path}.exit_status"),
            exit_status,
            &target.exit_status,
        );
        self.differs(&format!("{path}.cwd"), cwd, &target.cwd);
        self.differs(
            &format!("{path}.zero_width"),
            zero_width,
            &target.zero_width,
        );
    }

    /// Records the difference at `path`, if `source` and `target` differ: an excuse that covers it is used, and with
    /// none the first such difference is the walk's `first`.
    fn differs<T: PartialEq + Debug>(&mut self, path: &str, source: &T, target: &T) {
        if source == target {
            return;
        }
        let mut covered = false;
        for excuse in self.excused {
            if covers(excuse, path) {
                covered = true;
                self.excusal.used.insert((*excuse).to_owned());
            }
        }
        if !covered && self.excusal.first.is_none() {
            self.excusal.first = Some(format!("{path}:\n source: {source:?}\n target: {target:?}"));
        }
    }
}

/// Whether `excuse` names `path` or a path under it.
fn covers(excuse: &str, path: &str) -> bool {
    path.strip_prefix(excuse)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(['.', '[']))
}
