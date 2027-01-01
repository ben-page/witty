//! Tests for line numbers: the gaps, and a seeded random test of every row move against a model.

use std::collections::{HashMap, VecDeque};

use super::super::{Cell, GridCursor, Point};
use super::*;
use crate::config::Size;
use crate::grid::testing::{at, check_invariants, grid};

#[test]
fn lines_open_inside_a_gap_without_filling_it() {
    let numbers = |floor, below, count, opening| {
        let (first, step) = LineNumbers::between(floor, below, count, opening)?;
        let last = first + step * (count as u64 - 1);
        assert!(floor < first && step > 0 && last < below);
        Some((first, last))
    };
    // Below a row that moved up: close to it, and leaving room between.
    assert_eq!(
        numbers(GAP, 2 * GAP, 2, Opening::Below),
        Some((GAP + STEP, GAP + 2 * STEP))
    );
    // Above a row that moved down: with room on both sides.
    assert_eq!(
        numbers(0, GAP, 2, Opening::Above),
        Some((BLOCK - STEP, BLOCK))
    );
    // Again above those: close to them.
    assert_eq!(
        numbers(0, BLOCK, 1, Opening::Above),
        Some((BLOCK - STEP, BLOCK - STEP))
    );
    // A nearly full gap is halved, until it has too few numbers.
    for opening in [Opening::Below, Opening::Above] {
        assert_eq!(numbers(10, 20, 1, opening), Some((15, 15)));
        assert_eq!(numbers(10, 13, 2, opening), Some((11, 12)));
        assert_eq!(numbers(10, 12, 2, opening), None);
        assert_eq!(numbers(10, 11, 1, opening), None);
        assert_eq!(numbers(u64::MAX, 11, 1, opening), None);
        // The tallest screen fits in a gap.
        assert!(numbers(GAP, 2 * GAP, usize::from(u16::MAX), opening).is_some());
    }
}

#[test]
fn a_gap_whose_used_numbers_were_forgotten_counts_as_full() {
    let mut numbers = LineNumbers::new();
    let count = MAX_USED as u64 + 1;
    for line in 1..=count {
        numbers.note_used(Some(line * GAP), line * GAP + 7);
    }
    assert!(numbers.used.len() <= MAX_USED);
    assert_eq!(numbers.used_after(Some(GAP)), u64::MAX);
    assert_eq!(numbers.used_after(Some(count * GAP)), count * GAP + 7);
    assert_eq!(
        numbers.used_after(Some((count + 1) * GAP)),
        (count + 1) * GAP
    );
}

#[test]
fn a_full_gap_moves_the_lines_below_it_past_every_other() {
    let mut grid = grid(5, 4, 9, &["a", "b", "c", "d"]);
    let names: Vec<_> = (0..4).map(|row| grid.start_of(row)).collect();
    // Every number between "b" and "c" is used.
    grid.numbers
        .note_used(Some(names[1].line), names[2].line - 1);
    grid.scroll_down(2..=3, 1, Cell::BLANK);
    check_invariants(&grid);
    let located: Vec<_> = names.iter().map(|&name| grid.locate(name)).collect();
    let row = |row| Some(Point { row, col: 0 });
    assert_eq!(located, [row(0), row(1), None, None]);
    // The gap that opened has room again.
    let c = grid.start_of(3);
    grid.scroll_down(2..=3, 1, Cell::BLANK);
    grid.scroll_up(2..=3, 1, Cell::BLANK);
    check_invariants(&grid);
    assert_eq!(grid.locate(c), None, "it left at the bottom");
}

#[test]
fn numbers_that_run_out_start_again() {
    let mut grid = grid(5, 3, 9, &["a", "bcdef+", "gh", "ijklm+", "no", "p"]);
    grid.numbers.next = RUN_OUT;
    grid.scroll_up(0..=2, 1, Cell::BLANK);
    check_invariants(&grid);
    let last = grid.start_of(2);
    assert_eq!(last.offset, 0);
    assert!(last.line < RUN_OUT);
    grid.scroll_up(0..=2, 1, Cell::BLANK);
    check_invariants(&grid);
    // Row 0 goes on with a line in history: they stay one line.
    let mut grid = self::grid(5, 2, 9, &["a", "bcdef+", "gh"]);
    grid.scroll_up(0..=1, 1, Cell::BLANK);
    grid.numbers.next = RUN_OUT;
    grid.scroll_up(0..=1, 1, Cell::BLANK);
    check_invariants(&grid);
    assert_eq!(grid.history().row_start(2), Some(at(1, 5)));
}

/// What a row is, whatever its number: how far into which line it starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Place {
    line: u32,
    offset: u32,
}

#[derive(Clone, Copy, Debug)]
struct ModelRow {
    at: Place,
    wraps: bool,
}

const COLS: u16 = 5;

/// The rows of a grid as the rules say they move, with a new line for each row that opens or is cut from the row
/// above, and every name the grid gave a row.
struct Model {
    rows: Vec<ModelRow>,
    history: VecDeque<ModelRow>,
    cap: usize,
    lines: u32,
    /// The row each name was given to, and each row's name.
    names: HashMap<LineOffset, Place>,
    given: HashMap<Place, LineOffset>,
    /// How often a row's name changed: its gap was full.
    renamed: usize,
}

impl Model {
    fn new(rows: usize, cap: usize) -> Self {
        let mut model = Self {
            rows: Vec::new(),
            history: VecDeque::new(),
            cap,
            lines: 0,
            names: HashMap::new(),
            given: HashMap::new(),
            renamed: 0,
        };
        model.open(0, rows);
        model
    }

    fn line(&mut self) -> Place {
        self.lines += 1;
        Place {
            line: self.lines,
            offset: 0,
        }
    }

    fn open(&mut self, at: usize, count: usize) {
        for row in at..at + count {
            let at = self.line();
            self.rows.insert(row, ModelRow { at, wraps: false });
        }
    }

    fn above(&mut self, row: usize) -> Option<&mut ModelRow> {
        match row.checked_sub(1) {
            Some(above) => self.rows.get_mut(above),
            None => self.history.back_mut(),
        }
    }

    /// Counts the rows from `row` on that go on with the row above along from it.
    fn follow(&mut self, row: usize) {
        for row in row..self.rows.len() {
            let above = self.rows[row - 1];
            if !above.wraps {
                break;
            }
            self.rows[row].at = Place {
                offset: above.at.offset + u32::from(COLS),
                ..above.at
            };
        }
    }

    /// Gives row `row` a line of its own.
    fn renew(&mut self, row: usize) {
        if row < self.rows.len() {
            self.rows[row].at = self.line();
            self.follow(row + 1);
        }
    }

    fn cut(&mut self, row: usize) {
        if let Some(above) = self.above(row).filter(|above| above.wraps) {
            above.wraps = false;
            self.renew(row);
        }
    }

    fn wrap(&mut self, row: usize) {
        self.rows[row].wraps = true;
        self.follow(row + 1);
    }

    fn remove(&mut self, top: usize, count: usize) {
        let end = top + count;
        let above = self.above(top).map(|above| above.at.line);
        if self.rows[end - 1].wraps && end < self.rows.len() {
            self.rows[end - 1].wraps = false;
            if Some(self.rows[end].at.line) == above {
                self.renew(end);
            }
        }
        self.cut(top);
        self.rows.drain(top..end);
    }

    fn push(&mut self, count: usize) {
        self.history.extend(self.rows.drain(..count));
        while self.history.len() > self.cap {
            self.history.pop_front();
        }
    }

    fn up(&mut self, top: usize, bottom: usize, n: usize, continuing: bool) {
        let n = n.min(bottom + 1 - top);
        if top == 0 && bottom + 1 == self.rows.len() {
            self.push(n);
        } else {
            if n <= bottom - top {
                self.cut(bottom + 1);
            }
            self.remove(top, n);
        }
        self.open(bottom + 1 - n, n);
        if continuing {
            self.wrap(bottom - 1);
        }
    }

    fn down(&mut self, top: usize, bottom: usize, n: usize) {
        let n = n.min(bottom + 1 - top);
        if n <= bottom - top {
            self.cut(top);
        }
        self.remove(bottom + 1 - n, n);
        self.open(top, n);
    }

    /// Checks every name the grid ever gave against the rows it holds now, and takes the names of those.
    fn check(&mut self, grid: &Grid, case: &str) {
        check_invariants(grid);
        assert_eq!(grid.history().len(), self.history.len(), "{case}");
        let held = i64::try_from(self.history.len()).unwrap();
        let mut now = HashMap::new();
        for (row, model) in (-held..).zip(self.history.iter().chain(&self.rows)) {
            let point = Point { row, col: 0 };
            let name = grid.position_at(point).unwrap();
            let before = self.given.insert(model.at, name);
            self.renamed += usize::from(before.is_some_and(|before| before != name));
            let owner = *self.names.entry(name).or_insert(model.at);
            assert_eq!(owner, model.at, "{case}: {name:?} was given to two rows");
            now.insert(name, point);
        }
        for name in self.names.keys() {
            match (grid.locate_past(*name), now.get(name)) {
                (Some((point, false)), Some(row)) => assert_eq!(point, *row, "{case}: {name:?}"),
                // Past the end of its line, which was cut there.
                (None | Some((_, true)), None) => {}
                (found, held) => panic!("{case}: {name:?} is found at {found:?}, not {held:?}"),
            }
        }
    }
}

/// A small generator, so that a failure names the seed that repeats it.
struct Random(u64);

impl Random {
    fn below(&mut self, end: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % end as u64).unwrap()
    }
}

/// One random row move on both the grid and the model; returns what it was.
fn step(random: &mut Random, grid: &mut Grid, model: &mut Model) -> String {
    let rows = model.rows.len();
    let last = rows - 1;
    let top = random.below(last);
    let bottom = top + 1 + random.below(last - top);
    let n = 1 + random.below(3);
    let row = random.below(last);
    let short = |row: usize| u16::try_from(row).unwrap();
    let region = short(top)..=short(bottom);
    let whole = 0..=short(last);
    let cursor = GridCursor {
        row: short(last),
        col: 0,
        pending_wrap: false,
    };
    match random.below(20) {
        0..=2 => {
            grid.scroll_up(whole, short(n), Cell::BLANK);
            model.up(0, last, n, false);
            format!("scroll the screen up by {n}")
        }
        3 | 4 => {
            grid.scroll_up_continuing(whole, Cell::BLANK);
            model.up(0, last, 1, true);
            "wrap at the bottom".to_owned()
        }
        5 | 6 => {
            grid.scroll_down(whole, short(n), Cell::BLANK);
            model.down(0, last, n);
            format!("scroll the screen down by {n}")
        }
        7..=9 => {
            grid.scroll_up(region.clone(), short(n), Cell::BLANK);
            model.up(top, bottom, n, false);
            format!("scroll {region:?} up by {n}")
        }
        10 | 11 => {
            grid.scroll_down(region.clone(), short(n), Cell::BLANK);
            model.down(top, bottom, n);
            format!("scroll {region:?} down by {n}")
        }
        12 => {
            grid.scroll_up_continuing(region.clone(), Cell::BLANK);
            model.up(top, bottom, 1, true);
            format!("wrap at the bottom of {region:?}")
        }
        13..=15 => {
            grid.wrap_onto_next(short(row));
            model.wrap(row);
            format!("wrap row {row}")
        }
        16 | 17 => {
            grid.end_line(short(row));
            model.cut(row + 1);
            format!("end row {row}")
        }
        18 if rows > 3 => {
            let _ = grid.resize_rows(short(rows - 1), cursor);
            model.push(1);
            "drop a row".to_owned()
        }
        18 => {
            let _ = grid.resize_rows(short(rows + 2), cursor);
            for _ in 0..2 {
                match model.history.pop_back() {
                    Some(row) => model.rows.insert(0, row),
                    None => model.open(model.rows.len(), 1),
                }
            }
            "add two rows".to_owned()
        }
        _ => {
            grid.clear_history();
            model.history.clear();
            "clear the history".to_owned()
        }
    }
}

#[test]
fn every_row_move_keeps_names_on_their_rows() {
    let (mut renamed, mut steps) = (0, 0);
    for seed in 1..=60 {
        let mut random = Random(0x9E37_79B9_7F4A_7C15_u64.wrapping_mul(seed));
        let cap = [0, 3, 40][random.below(3)];
        let rows = 3 + random.below(5);
        let mut grid = Grid::new(Size::new(COLS, u16::try_from(rows).unwrap()), cap);
        let mut model = Model::new(rows, cap);
        model.check(&grid, "a new grid");
        for number in 0..150 {
            let done = step(&mut random, &mut grid, &mut model);
            model.check(&grid, &format!("seed {seed}, step {number}: {done}"));
            steps += 1;
        }
        renamed += model.renamed;
    }
    // A full gap costs the names below it. These steps crowd a few rows as no program does.
    println!("{renamed} rows lost their name in {steps} steps");
    assert!(renamed < steps / 20, "{renamed} rows lost their name");
}

#[test]
fn a_reset_gives_every_row_a_new_name() {
    let mut grid = grid(COLS, 3, 9, &["a", "bcdef+", "gh", "i"]);
    let names: Vec<_> = (0..3).map(|row| grid.start_of(row)).collect();
    grid.reset();
    check_invariants(&grid);
    for name in names {
        assert_eq!(grid.locate(name), None);
    }
    grid.scroll_down(0..=2, 1, Cell::BLANK);
    check_invariants(&grid);
}
