//! The messages of the agent port: what the host delivers to a monitor and what a monitor hands
//! back.

use super::{ActivityKey, AgentSessionId, ForegroundProcess};

/// An event the host delivers to a monitor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentInput {
    /// The foreground process changed.
    Foreground(Option<ForegroundProcess>),
    /// The answer to [`AgentOutput::Read`].
    FileRead {
        /// The file.
        path: String,
        /// Its contents.
        bytes: Vec<u8>,
    },
    /// The file asked for does not exist.
    FileMissing {
        /// The file.
        path: String,
    },
    /// A watched file grew.
    FileAppended {
        /// The file.
        path: String,
        /// The new bytes.
        bytes: Vec<u8>,
    },
    /// A watched file was replaced or truncated.
    FileReset {
        /// The file.
        path: String,
    },
    /// A hook payload (one JSON document).
    Hook {
        /// The raw JSON.
        json: Vec<u8>,
    },
    /// A periodic wake-up.
    Tick,
}

/// A request or fact a monitor hands the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentOutput {
    /// The agent's name for this terminal.
    Title(String),
    /// The agent's session id.
    Session(AgentSessionId),
    /// An activity event.
    Activity(ActivityEvent),
    /// Clear the activity log (the transcript restarted).
    ActivityReset,
    /// Read a file once; the answer is `FileRead` or `FileMissing`.
    Read {
        /// The file.
        path: String,
        /// The most bytes wanted: a larger file answers `FileMissing` (a folder's listing loses
        /// its last names). The host applies its own cap too.
        max_bytes: usize,
    },
    /// Start watching a file, from its start.
    Watch {
        /// The file.
        path: String,
    },
    /// Stop watching a file.
    Unwatch {
        /// The file.
        path: String,
    },
}

/// A command an agent ran.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActivityEvent {
    /// The command began.
    CommandStarted {
        /// Its key.
        key: ActivityKey,
        /// The command text.
        command: String,
        /// When, in Unix milliseconds, if known.
        at_unix_ms: Option<u64>,
    },
    /// The command ended.
    CommandFinished {
        /// Its key.
        key: ActivityKey,
        /// How it ended.
        outcome: CommandOutcome,
        /// Its output.
        output: String,
        /// When, in Unix milliseconds, if known.
        at_unix_ms: Option<u64>,
    },
}

/// How a command ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandOutcome {
    /// Succeeded.
    Passed,
    /// Failed, with its exit status when known.
    Failed {
        /// The exit status.
        exit: Option<i32>,
    },
    /// Stopped by the user.
    Interrupted,
}
