//! The modes jetty-vt implements and the references ignore, and whether they explain a lead. rio-vt and alacritty
//! know `?1049` only. A lead that uses one of the others runs again with that mode's number replaced by one no engine
//! knows, so a difference that remains is not the mode's.

use std::ops::Range;

use vt_diff::{Case, Step};

use super::{CaseReport, Class, Observation, Shape, classify};
use crate::reference::EngineKind;

/// The modes the references ignore: the alternate screen without `?1049`'s cursor save, and the cursor save alone.
const GAP_MODES: [u16; 3] = [47, 1047, 1048];

/// What opens a DEC private mode sequence.
const DEC_PRIVATE: &[u8] = b"\x1b[?";

/// The last line of a lead that uses a gap mode and differs without it.
pub(super) const NOTE: &str = "also uses modes the references ignore; differs without them";

/// Sorts `case` by its observations. `run` observes the neutralized case on the same engines; it is called only for a
/// lead that a gap mode could explain. A panic in jetty-vt is never a reference gap.
pub(super) fn judge(
    case: &Case,
    observed: &[Observation],
    run: impl FnOnce(&Case) -> Vec<Observation>,
) -> CaseReport {
    let report = classify(&case.name, Shape::of(case), observed);
    let panicked = observed
        .iter()
        .any(|o| o.engine == EngineKind::JettyVt.name() && o.result.is_err());
    if report.class != Class::Lead || panicked {
        return report;
    }
    let Some(plain) = neutralized(case) else {
        return report;
    };
    let replay = classify(&plain.name, Shape::of(&plain), &run(&plain));
    settle(report, replay)
}

/// What a lead is, given the report on its neutralized case: a reference gap when the difference went or only an
/// intended one stayed, a lead with the lines of any other difference that stayed, or the same lead when the references
/// differ and the replay proves nothing.
fn settle(lead: CaseReport, replay: CaseReport) -> CaseReport {
    match replay.class {
        Class::Agree | Class::Intended => CaseReport {
            class: Class::ReferenceGap,
            ..lead
        },
        Class::Lead => {
            let mut lines = replay.lines;
            lines.push(NOTE.to_owned());
            CaseReport { lines, ..lead }
        }
        // `classify` never reports a gap.
        Class::ReferencesDiffer | Class::ReferenceGap => lead,
    }
}

/// The case with each gap mode's digits replaced by as many `9`s, or `None` when it sets and resets none. `?99`,
/// `?999` and `?9999` are modes no engine knows, so lengths, step boundaries and parser effects stay the same.
fn neutralized(case: &Case) -> Option<Case> {
    // One stream: a resize between two feeds does not end a sequence.
    let mut stream: Vec<u8> = Vec::new();
    for step in &case.steps {
        if let Step::Bytes(b) = step {
            stream.extend_from_slice(b);
        }
    }
    let found = gap_digits(&stream);
    if found.is_empty() {
        return None;
    }
    for digits in found {
        stream[digits].fill(b'9');
    }
    let mut plain = case.clone();
    let mut rest = stream.as_slice();
    for step in &mut plain.steps {
        if let Step::Bytes(b) = step {
            let (own, after) = rest.split_at(b.len());
            b.copy_from_slice(own);
            rest = after;
        }
    }
    Some(plain)
}

/// Where the digits of each gap mode stand in `ESC [ ? <digits and ;> h|l`. A sequence with anything else in it is not
/// recognized, so its case stays a lead.
fn gap_digits(stream: &[u8]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    for (at, opener) in stream.windows(DEC_PRIVATE.len()).enumerate() {
        if opener != DEC_PRIVATE {
            continue;
        }
        let mut start = at + DEC_PRIVATE.len();
        let after = &stream[start..];
        let Some(len) = after
            .iter()
            .position(|b| !b.is_ascii_digit() && *b != b';')
            .filter(|end| matches!(after[*end], b'h' | b'l'))
        else {
            continue;
        };
        for digits in after[..len].split(|b| *b == b';') {
            let end = start + digits.len();
            if is_gap_mode(digits) {
                found.push(start..end);
            }
            start = end + 1;
        }
    }
    found
}

/// Whether these digits are a gap mode's number.
fn is_gap_mode(digits: &[u8]) -> bool {
    std::str::from_utf8(digits)
        .ok()
        .and_then(|d| d.parse::<u16>().ok())
        .is_some_and(|mode| GAP_MODES.contains(&mode))
}

#[cfg(test)]
mod tests;
