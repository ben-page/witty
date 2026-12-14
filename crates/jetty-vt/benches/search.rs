//! Search over a full scrollback: a literal found in the oldest row, and a regex that matches nothing.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use jetty_vt::{CaseMode, Direction, PatternKind, Search, SearchFrom, SearchStep, Terminal};

#[path = "support/scrollback.rs"]
mod scrollback;

use scrollback::{SCROLLBACK, full_scrollback};

/// Searches from the bottom row's last cell until the search ends, returning how it ended.
fn run(terminal: &Terminal, search: &Search, direction: Direction) -> SearchStep {
    let size = terminal.size();
    let mut from = SearchFrom::At(
        terminal
            .position_at(jetty_vt::Point {
                row: i64::from(size.rows()) - 1,
                col: size.cols() - 1,
            })
            .unwrap(),
    );
    loop {
        match terminal
            .search(search, from, direction, SCROLLBACK)
            .unwrap()
        {
            SearchStep::More(next) => from = SearchFrom::At(next),
            done => return done,
        }
    }
}

fn bench(c: &mut Criterion) {
    let terminal = full_scrollback();
    let literal = Search::new("line 00000", PatternKind::Literal, CaseMode::Sensitive).unwrap();
    let regex = Search::new("z{3}q", PatternKind::Regex, CaseMode::Sensitive).unwrap();
    c.bench_function("search_full_scrollback_backward", |b| {
        b.iter(|| {
            let step = run(&terminal, black_box(&literal), Direction::Backward);
            assert!(matches!(step, SearchStep::Found(_)));
        });
    });
    c.bench_function("search_regex_no_match", |b| {
        b.iter(|| {
            let step = run(&terminal, black_box(&regex), Direction::Backward);
            assert_eq!(step, SearchStep::NotFound);
        });
    });
}

criterion_group!(benches, bench);
criterion_main!(benches);
