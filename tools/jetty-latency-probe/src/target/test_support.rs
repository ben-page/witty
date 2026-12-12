//! Helpers the target modules' tests share.

use super::CommandLine;

/// `err` and its sources, outermost first, as one line.
pub(super) fn chain(err: &dyn std::error::Error) -> String {
    let mut text = err.to_string();
    let mut source = err.source();
    while let Some(inner) = source {
        text.push_str(": ");
        text.push_str(&inner.to_string());
        source = inner.source();
    }
    text
}

pub(super) fn strings(line: &CommandLine) -> Vec<String> {
    std::iter::once(&line.program)
        .chain(&line.args)
        .map(|s| s.to_string_lossy().into_owned())
        .collect()
}
