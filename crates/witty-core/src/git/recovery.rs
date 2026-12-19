//! Requests for tip edits, patch exchange, commit recovery and regression searches.

/// Largest number of changed paths available for one split.
pub const SPLIT_PATHS: usize = 512;
/// Maximum number of recovery candidates in a reply.
pub const CANDIDATES: usize = 512;

/// Which local state to replace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Move HEAD only.
    Soft,
    /// Reset the index too.
    Mixed,
    /// Reset both index and tracked working files.
    Hard,
}

/// How to advance the current bisect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// The bug is absent.
    Good,
    /// The bug is present.
    Bad,
    /// The current revision cannot be tested.
    Skip,
    /// End the search and restore the starting checkout.
    Reset,
}

/// One side of a binary-capable patch export.
#[derive(Clone, PartialEq, Eq)]
pub enum Source {
    /// Tracked changes relative to the index.
    Working,
    /// Staged changes relative to HEAD.
    Staged,
    /// Exact status rows from one pane.
    Files {
        /// Index relative to HEAD or worktree relative to index.
        staged: bool,
        /// Increasing status row numbers.
        rows: Vec<u32>,
    },
    /// Directed comparison of two published revisions.
    Range(super::Comparison),
    /// One root or single-parent commit.
    Commit(String),
}

/// Operations scoped to a checked checkout and one snapshot.
#[derive(Clone, PartialEq, Eq)]
pub enum Request {
    /// Prepare a reset to a published commit.
    Reset {
        /// Exact target commit.
        at: String,
        /// Local files to update.
        mode: Mode,
    },
    /// List changes in HEAD.
    InspectSplit,
    /// Replace HEAD with two commits preserving the original final tree.
    Split {
        /// Rows contributing to the first commit.
        rows: Vec<u32>,
        /// Message for the first commit.
        first: String,
        /// Message for the second commit.
        second: String,
    },
    /// Export a reviewed patch into a new file.
    Export {
        /// Changes to include.
        source: Source,
        /// New absolute file name.
        path: String,
    },
    /// Apply a checked patch to working files and index.
    Import {
        /// Existing absolute file name.
        path: String,
    },
    /// List saved tips and recent reflog entries.
    Log,
    /// Look for commits no longer reachable from any ref.
    Lost,
    /// Create a branch at an exact recovery candidate.
    Recover {
        /// Full candidate ID, checked against the current recovery list.
        at: String,
        /// New branch name.
        name: String,
    },
    /// Inspect the current bisect.
    Status,
    /// Begin a search between two published commits.
    Start {
        /// Known good commit.
        good: String,
        /// Known bad commit.
        bad: String,
    },
    /// Advance or end the search.
    Bisect(Mark),
}

/// A reflog entry, saved tip or unreachable commit.
#[derive(Clone, PartialEq, Eq)]
pub struct Entry {
    /// Full object identity.
    pub oid: String,
    /// Source and subject, without raw reflog messages.
    pub label: String,
}

/// Bounded results of recovery lookups.
#[derive(Clone, PartialEq, Eq)]
pub enum Details {
    /// Files in the single-parent commit at HEAD.
    Split {
        /// Display labels in stable raw diff order.
        paths: Vec<String>,
        /// Original commit subject.
        subject: String,
    },
    /// Candidate commits to recover.
    Log(Vec<Entry>),
    /// Current bisect, including progress after reopening a checkout.
    Bisect {
        /// Whether a search is active.
        active: bool,
        /// Whether the search has concluded.
        done: bool,
        /// Current revision, progress and any final result.
        text: String,
    },
}
