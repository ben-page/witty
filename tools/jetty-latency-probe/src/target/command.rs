//! The command target: any shell command that opens a terminal window.

use super::process::{Children, CommandLine};
use super::{Running, TargetError};

/// `cmd` run by `sh -c`.
fn command_line(cmd: &str) -> CommandLine {
    CommandLine::new("sh", &["-c", cmd])
}

/// Starts `cmd` through `sh -c`.
///
/// # Errors
/// A [`TargetError`] if the process will not start.
pub(super) fn spawn(cmd: &str) -> Result<Running, TargetError> {
    let mut running = Running {
        children: Children::default(),
        trace_copy: None,
        sample_log: None,
        private_root: None,
    };
    running.children.start(cmd, &command_line(cmd), &[], None)?;
    Ok(running)
}

#[cfg(test)]
mod tests {
    use super::super::test_support::strings;
    use super::*;

    #[test]
    fn command_runs_through_sh() {
        assert_eq!(
            strings(&command_line("foot -e cat")),
            ["sh", "-c", "foot -e cat"]
        );
    }
}
