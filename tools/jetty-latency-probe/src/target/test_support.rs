//! Helpers the target modules' tests share.

use std::process::Child;

use super::process::{CommandLine, command};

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

/// `line`'s program and arguments as lossy strings.
pub(super) fn strings(line: &CommandLine) -> Vec<String> {
    std::iter::once(&line.program)
        .chain(&line.args)
        .map(|s| s.to_string_lossy().into_owned())
        .collect()
}

/// A `sleep 30` child in its own process group, for tests to adopt or kill.
pub(super) fn sleeper() -> Child {
    command(
        &CommandLine {
            program: "sleep".into(),
            args: vec!["30".into()],
        },
        &[],
    )
    .spawn()
    .unwrap()
}
