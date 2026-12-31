//! Where the shell's current command is, so that its exit status can be put on its own rows.
//!
//! A shell reports the status of a command after its output, on the row of the next prompt. Finding the command from
//! there would walk all the output, so its place is kept from the prompt on.

use crate::grid::Position;

/// How far the current command got. Set by `ops::marks`; the positions follow their rows through scrolling and
/// reflow, and name nothing once the rows are gone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Stage {
    /// No prompt since the last command ended.
    #[default]
    None,
    /// A prompt started on this row.
    Prompt(Position),
    /// The display was cleared at a prompt. The shell draws it again without marking it.
    Redrawn,
    /// The command runs; this is the last row of its command line.
    Running(Position),
}

/// The current command, and how many were marked as failed.
#[derive(Debug, Default)]
pub(crate) struct Command {
    pub(crate) stage: Stage,
    /// Tells the host that a mark changed: the row may be in history, which has no damage.
    pub(crate) marked: u64,
}
