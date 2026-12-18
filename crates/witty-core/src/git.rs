//! Interactive Git reads. Terminal context supplies hints, never an authorization.
//! The server pins the identity in memory for one attached view only.

/// Maximum number of entries sent per status snapshot.
pub const MAX_FILES: usize = 1024;
/// Maximum number of worktrees per snapshot.
pub const MAX_WORKTREES: usize = 128;
/// First page size.
pub const MAX_COMMITS: usize = 128;
/// Maximum size in bytes of a preview, including its header.
pub const MAX_PATCH: usize = 512 * 1024;
/// Maximum byte length of a path. Longer paths cannot be selected.
pub const MAX_PATH: usize = 4096;

/// Control and direction markers cannot be shown literally in a single-line label.
#[must_use]
pub fn label_control(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061c}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

/// Only approve an absolute, unambiguous local path as displayed.
/// The adapter separately checks the actual filesystem location and repository identity.
#[must_use]
pub fn valid_folder(path: &str) -> bool {
    path.starts_with('/')
        && path.len() <= MAX_PATH
        && !path.chars().any(label_control)
        && !path.split('/').any(|part| matches!(part, "." | ".."))
}

/// Remove redundant trailing slashes without changing the root itself.
#[must_use]
pub fn folder_key(mut path: String) -> String {
    if path.ends_with('/') {
        path.truncate(path.trim_end_matches('/').len().max(1));
    }
    path
}

/// An existing filesystem object, identified independently of its spelling.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    /// Canonical absolute path.
    pub path: String,
    /// Device and file number.
    pub key: (u64, u64),
}

/// A validated target. Linked worktrees share only the common Git directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    /// Worktree root or bare repository.
    pub root: Location,
    /// Worktree-specific Git directory containing HEAD.
    pub git_dir: Location,
    /// Directory containing shared refs and objects.
    pub common: Location,
    /// Worktree's .git marker, if any.
    pub marker: Option<Location>,
}

/// Which side of a changed path the user selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// HEAD to index.
    Staged,
    /// Index to worktree.
    Unstaged,
    /// New file outside the index.
    Untracked,
    /// Combined diff against the unmerged index.
    Conflict,
}

/// An interactive read. No command line or revision expression comes from a client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Query {
    /// Refresh branch, status, worktrees and the first history page together.
    Snapshot,
    /// A patch at an exact path relative to the worktree.
    File {
        /// Comparison being requested.
        scope: Scope,
        /// Exact bytes from status.
        path: Vec<u8>,
        /// Pre-rename path, when part of this comparison.
        original: Option<Vec<u8>>,
    },
    /// Full hexadecimal object ID. A merge is shown against its first parent.
    Commit(String),
}

/// One status record. A file with both index and worktree edits appears in two groups.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    /// Index and worktree status letters. Unchanged is a dot.
    pub xy: [u8; 2],
    /// Worktree-relative bytes, including any non-UTF-8 sequences.
    pub path: Vec<u8>,
    /// Original path for a rename or copy.
    pub original: Option<Vec<u8>>,
    /// There are unresolved index stages.
    pub conflict: bool,
}

/// A repository's main or linked worktree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worktree {
    /// Absolute folder.
    pub path: String,
    /// Branch or abbreviated detached HEAD.
    pub branch: String,
    /// A missing entry still listed by Git.
    pub prunable: bool,
    /// A worktree locked against removal.
    pub locked: bool,
}

/// One topologically ordered history entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    /// Full hexadecimal object ID.
    pub oid: String,
    /// Parent object IDs in commit order.
    pub parents: Vec<String>,
    /// Author name.
    pub author: String,
    /// Author date, with local offset.
    pub date: String,
    /// First paragraph of the message as a single line.
    pub subject: String,
    /// Short ref decorations at this commit.
    pub refs: String,
}

/// A paused, worktree-specific Git operation. Advisory only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    /// Merge waiting for resolution or commit.
    Merge,
    /// Rebase paused at a commit.
    Rebase,
    /// Cherry-pick waiting for resolution.
    CherryPick,
    /// Revert waiting for resolution.
    Revert,
}

/// A shallow repository overview. Detailed patches travel separately.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// The resolved root, used for navigation back to a terminal.
    pub root: String,
    /// Canonical common Git directory. Used for a consistent repo tint across checkouts.
    pub repo: String,
    /// Repository without a working directory.
    pub bare: bool,
    /// An operation Git reports for this checkout.
    pub operation: Option<Operation>,
    /// Branch name or abbreviated detached HEAD.
    pub branch: String,
    /// Current commit. Absent before the first commit.
    pub head: Option<String>,
    /// Upstream and number of unpushed and incoming commits.
    pub upstream: Option<(String, u64, u64)>,
    /// Changed paths, including untracked and unmerged files.
    pub files: Vec<File>,
    /// Main and linked worktrees.
    pub worktrees: Vec<Worktree>,
    /// Topologically ordered commits with refs.
    pub commits: Vec<Commit>,
    /// Some files or worktrees could not be included.
    pub incomplete: bool,
    /// More history exists beyond this page.
    pub more_commits: bool,
}

/// A plain-text comparison, never interpreted as terminal output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    /// Commit details and patch, or just the selected file's patch.
    pub text: String,
    /// Only the beginning of the patch fit the preview budget.
    pub truncated: bool,
}

/// The result of a single read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Data {
    /// Lightweight repository information.
    Snapshot(Snapshot),
    /// A comparison.
    Preview(Preview),
}

/// Failures safe to report to a window. Never include child output or environment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// Missing executable.
    Unavailable,
    /// Missing, unsafe or inaccessible repository.
    Repository,
    /// The worktree or its Git directory has changed since approval.
    Replaced,
    /// A malformed input or unsupported object.
    Invalid,
    /// The read took too long.
    Timeout,
    /// The user left the view.
    Cancelled,
    /// No more read slots.
    Busy,
    /// A command failed or gave unrecognized output.
    Read,
}

/// Blocking, bounded repository reads for a trusted local target. Only called on server workers.
/// Independent reads may run concurrently and finish in any order. No mutation or interactive
/// prompts. Implementations check cancellation while waiting and never log repository contents.
pub trait Reader: Send + Sync {
    /// Returns the identity to pin and the answer to exactly this query.
    ///
    /// # Errors
    /// Refuse a changed identity before reading, invalid selectors, cancellation, timeout and
    /// command failures. An absent pin is valid only for an explicitly approved first snapshot.
    fn read(
        &self,
        folder: &str,
        pinned: Option<&Identity>,
        query: &Query,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(Identity, Data), Failure>;
}
