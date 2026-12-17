//! The differential fuzz: random streams through every engine, each finding shrunk to a small stream.

use std::collections::BTreeMap;

use vt_diff::Case;
use vt_diff::corpus;
use vt_diff::fuzz::{show, shrink};

use super::gap::NOTE;
use super::{CaseReport, Class, compare};
use crate::reference::EngineKind;

/// Examples kept per class and kind of first difference.
const EXAMPLES_PER_KIND: usize = 3;

/// The result of a fuzz run.
#[derive(Debug, Default)]
pub struct FuzzReport {
    /// Streams run.
    pub streams: usize,
    /// Streams by class.
    pub counts: BTreeMap<Class, usize>,
    /// Streams by class and the kind of their first difference (`cursor`, `text`, `panic`, ...); not the agreeing ones.
    pub kinds: BTreeMap<(Class, String), usize>,
    /// Minimal reproducers: the first few of each class and kind, leads first.
    pub examples: Vec<(Class, String)>,
}

impl FuzzReport {
    /// The report as text: the examples, the counts by class, then the counts by class and kind. `engines` are the
    /// names that ran.
    #[must_use]
    pub fn render(&self, engines: &[&str]) -> String {
        use std::fmt::Write as _;
        let mut out = String::new();
        for (class, example) in &self.examples {
            let _ = writeln!(out, "{}  {example}", label(*class).0);
        }
        let count = |class| self.counts.get(&class).copied().unwrap_or(0);
        let _ = writeln!(
            out,
            "streams: {}, all agree: {}, witty-vt differs from agreeing references: {}, references differ: {}, reference gaps: {}, intended: {} (engines: {})",
            self.streams,
            count(Class::Agree),
            count(Class::Lead),
            count(Class::ReferencesDiffer),
            count(Class::ReferenceGap),
            count(Class::Intended),
            engines.join(", ")
        );
        for ((class, kind), count) in &self.kinds {
            let _ = writeln!(
                out,
                "  {}, first difference in {kind}: {count}",
                label(*class).1
            );
        }
        out
    }
}

/// A class's label on an example line and in the counts by kind.
fn label(class: Class) -> (&'static str, &'static str) {
    match class {
        Class::Lead => ("LEAD", "lead"),
        Class::ReferencesDiffer => ("REFS", "references differ"),
        Class::ReferenceGap => ("GAP", "reference gap"),
        Class::Intended => ("INTENDED", "intended"),
        Class::Agree => ("AGREE", "all agree"),
    }
}

/// The kind of a difference line: what precedes its first colon.
fn kind_of(report: &CaseReport) -> String {
    let first = report
        .lines
        .iter()
        .find(|l| !l.starts_with("witty-vt matches"));
    first
        .and_then(|l| l.split(':').next())
        .unwrap_or_default()
        .to_owned()
}

/// A minimal reproducer as text: the first line of its report, the stream, and the note of a lead that has one.
pub(super) fn example(min: &Case, report: &CaseReport) -> String {
    let first = report
        .lines
        .first()
        .and_then(|l| l.lines().next())
        .unwrap_or_default();
    let mut text = format!(
        "{}  [{}]  first: {first}\n      minimal ({}x{}): {}",
        min.name,
        kind_of(report),
        min.cols,
        min.rows,
        show(min)
    );
    if report.lines.last().is_some_and(|l| l == NOTE) {
        text.push_str("\n      ");
        text.push_str(NOTE);
    }
    text
}

/// What a trial must keep for a shrink to accept it: the class and the kind of the first difference.
fn signature(case: &Case, engines: &[EngineKind]) -> (Class, String) {
    let report = compare(case, engines);
    let kind = kind_of(&report);
    (report.class, kind)
}

/// Differential test over `n` random escape-sequence streams from `seed`.
#[must_use]
pub fn fuzz(engines: &[EngineKind], seed: u64, n: usize) -> FuzzReport {
    let mut report = FuzzReport {
        streams: n,
        ..FuzzReport::default()
    };
    for i in 0..n {
        let case = corpus::random(seed.wrapping_add(i as u64));
        let found = signature(&case, engines);
        *report.counts.entry(found.0).or_default() += 1;
        if found.0 == Class::Agree {
            continue;
        }
        let count = report.kinds.entry(found.clone()).or_default();
        *count += 1;
        if *count <= EXAMPLES_PER_KIND {
            let min = shrink(&case, &|trial| signature(trial, engines) == found);
            let text = example(&min, &compare(&min, engines));
            report.examples.push((found.0, text));
        }
    }
    report.examples.sort_by_key(|(class, _)| *class);
    report
}
