//! The messages of the agent port: what the host delivers to a monitor and what a monitor hands
//! back.

use super::{ActivityKey, AgentSessionId, ForegroundProcess};

/// An event the host delivers to a monitor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentInput {
    /// The terminal title sampled by the server. Untrusted, even for a local process.
    TerminalTitle(String),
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
        /// Whether the terminal's foreground process itself ran the hook, by what the hook client says. False also when
        /// that is not known. An agent's hook can also run in a server that many terminals share, with the environment
        /// of the one that started it.
        own_process: bool,
    },
    /// Another terminal's monitor of the same adapter has named this session, which this one names too.
    SessionElsewhere(AgentSessionId),
    /// A periodic wake-up.
    Tick,
    /// The answer to [`AgentOutput::Find`].
    Found {
        /// The folder searched, exactly as asked.
        root: String,
        /// The file name looked for, exactly as asked.
        file_name: String,
        /// The files found: `<root>/<child folder>/<file_name>`, built on the normalised root,
        /// sorted by child folder. Empty when nothing was found or the Find was refused.
        paths: Vec<String>,
        /// Whether the search looked everywhere, so that `paths` names every such file. Not after a refusal, an
        /// error or a cap, nor when a child folder could not be looked into (a link is not followed, say).
        complete: bool,
    },
    /// The answer to [`AgentOutput::FindNested`].
    FoundNested {
        /// The folder searched, exactly as asked.
        root: String,
        /// The depth searched, exactly as asked.
        depth: u8,
        /// The file name ending, exactly as asked.
        suffix: String,
        /// Paths on the normalised root in discovery order. Empty on refusal or no match.
        paths: Vec<String>,
    },
}

/// A request or fact a monitor hands the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentOutput {
    /// The agent's name for this terminal.
    Title(String),
    /// The agent's session id.
    Session(AgentSessionId),
    /// The previous session can no longer be identified.
    SessionCleared,
    /// Whether the session `session` has a conversation, which the agent can resume. One that nothing was said in has
    /// none. Until a monitor says so, a session counts as having one.
    Conversation {
        /// The session.
        session: AgentSessionId,
        /// Whether it has one.
        exists: bool,
    },
    /// Whether the agent itself says that it does nothing: no turn runs and nothing is asked of its user. Until a
    /// monitor says so, it may be at work. One that had a turn
    /// between two looks says both, first false.
    Idle(bool),
    /// An activity event.
    Activity(ActivityEvent),
    /// Clear the activity log (the transcript restarted).
    ActivityReset,
    /// Read a file once; the answer is `FileRead` or `FileMissing`.
    Read {
        /// The file.
        path: String,
        /// The most bytes wanted: a larger file answers `FileMissing`. The host applies its own
        /// cap too.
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
    /// Find the regular files named `file_name` in the folders directly inside `root`; the
    /// answer is `Found`. A `root` outside the adapter's file roots, or a `file_name` that is not
    /// one component (empty, holding `/` or NUL, `.` or `..`), finds nothing. The host's caps
    /// apply: it reads a bounded number of `root`'s entries and names a bounded number of files.
    /// Neither a symlink nor anything but a regular file is ever found.
    Find {
        /// The folder whose child folders are searched: absolute.
        root: String,
        /// The file looked for in each child folder: one component.
        file_name: String,
    },
    /// Find regular files whose names end with `suffix` exactly `depth` folders below `root`.
    /// The host visits child folders in descending name order at every level (newest dates
    /// first), without following symlinks. It stops at `MAX_FIND_ENTRIES` (16,384 entries
    /// across the whole tree, including nonmatches) or `MAX_FOUND` (8 paths).
    /// [`AgentInput::FoundNested`] returns paths in discovery order, or none if `root` is
    /// relative or outside the adapter's file roots, `depth` is outside `1..=4`, or `suffix`
    /// is empty or contains `/` or NUL.
    FindNested {
        /// The absolute folder to search.
        root: String,
        /// The exact number of folders between the root and the file.
        depth: u8,
        /// The ending of the file name to match.
        suffix: String,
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
