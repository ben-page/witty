//! Interactive Git operations. Terminal context supplies hints, never an authorization.
//! The server pins the identity in memory for one attached view only.

pub mod explore;
pub mod extensions;
pub mod history;
pub mod integration;
pub mod local;
pub mod manage;
pub mod recovery;
pub mod remote;
mod review;
pub mod rewrite;
pub mod stage;
pub mod trust;
mod version;
pub mod write;
pub use review::{Comparison, DiffOptions, MAX_EXPANDED_PATCH, display_path};
pub use version::Version;

/// Maximum number of entries sent per status snapshot.
pub const MAX_FILES: usize = 1024;
/// Maximum number of worktrees per snapshot.
pub const MAX_WORKTREES: usize = 128;
/// Maximum number of names in the branch, remote, tag and stash lists together.
pub const MAX_REFS: usize = 4096;
/// Maximum number of indexed submodule paths.
pub const MAX_SUBMODULES: usize = 128;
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
        /// Hunk and size settings.
        options: DiffOptions,
    },
    /// Select a bounded history page from this view's frozen tips.
    History(Box<history::Request>),
    /// Poll live revision tips without replacing a frozen page.
    CheckWalk(Box<history::Walk>),
    /// Inspect immutable tree entries, changed paths, file contents or authorship.
    Explore(Box<explore::Request>),
    /// A revision comparison, optionally limited to one changed file.
    Compare {
        /// Authoritative revision pair.
        range: Comparison,
        /// Exact relative bytes.
        path: Option<Vec<u8>>,
        /// Source of a copy or rename.
        original: Option<Vec<u8>>,
        /// Hunk and size settings.
        options: DiffOptions,
    },
    /// Verify the current working file for an explicit editor request.
    Editor(Vec<u8>),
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

/// Repository names in the sidebar. A configured remote might have no fetched branches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefKind {
    /// A local branch.
    Branch,
    /// A configured remote name, without its URL.
    Remote,
    /// A remote-tracking branch.
    RemoteBranch,
    /// A lightweight or annotated tag.
    Tag,
    /// A stash reflog entry.
    Stash,
}

/// A display name and, when applicable, the commit to inspect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    /// Which list this entry belongs to.
    pub kind: RefKind,
    /// Never parsed as a revision or sent to a subprocess.
    pub name: String,
    /// Peeled commit ID. Absent for remote names and tags of non-commit objects.
    pub oid: Option<String>,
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
    /// Shared fetch defaults and override. Unavailable settings disable scheduling.
    pub fetch: Option<remote::Preferences>,
    /// Checked effective addresses, private to the server.
    pub peers: Vec<remote::Peer>,
    /// Reciprocally verified worktrees of this repository, never accepted from a client.
    pub linked: Vec<Identity>,
    /// Private file and index evidence for a later review.
    pub stage: stage::Facts,
    /// Exact ref names and unpeeled tips for this board.
    pub manage: manage::Facts,
    /// Current sequencer or unresolved operation for this checkout.
    pub ongoing: Option<integration::Ongoing>,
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
    /// Configured upstream whose tracking ref is missing.
    pub gone: Option<String>,
    /// Changed paths, including untracked and unmerged files.
    pub files: Vec<File>,
    /// Main and linked worktrees.
    pub worktrees: Vec<Worktree>,
    /// Branches, remote names and refs, tags and stash entries.
    pub references: Vec<Reference>,
    /// Absolute candidate folders from the indexed .gitmodules, never approved by discovery.
    pub submodules: Vec<String>,
    /// Server-owned revision tips and lane state for paging this snapshot.
    pub walk: history::Walk,
    /// Topologically ordered commits with refs.
    pub commits: Vec<Commit>,
    /// Some repository entries could not be included.
    pub incomplete: bool,
    /// More history exists beyond this page.
    pub more_commits: bool,
    /// Remote name and branch from each local remote-tracking HEAD, for display only.
    pub remote_heads: Vec<(String, String)>,
}

/// A plain-text comparison, never interpreted as terminal output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    /// Server-only evidence for exact hunk and line selection.
    pub evidence: Option<Box<stage::Receipt>>,
    /// Commit details and patch, or just the selected file's patch.
    pub text: String,
    /// Only the beginning of the patch fit the preview budget.
    pub truncated: bool,
}

/// The result of a single read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Data {
    /// Lightweight repository information.
    Snapshot(Box<Snapshot>),
    /// A commit graph page and the lane state to resume the walk.
    History(Box<history::Page>),
    /// The visible walk diverged from local revisions.
    Moved(bool),
    /// Historical file information.
    Explore(Box<explore::Page>),
    /// A comparison.
    Preview(Preview),
    /// Approved absolute path of an existing working file.
    Editor(String),
}

/// Failures safe to report to a window. Never include child output or environment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// Missing executable, or one that refuses an option.
    Unavailable,
    /// The Git found is older than [`Version::REQUIRED`].
    TooOld(Version),
    /// Missing, unsafe or inaccessible repository.
    Repository,
    /// The worktree or its Git directory has changed since approval.
    Replaced,
    /// A malformed input or unsupported object.
    Invalid,
    /// No common ancestor or several equally valid merge bases.
    Base,
    /// The current working file is absent or unavailable to an editor.
    Editor,
    /// The read took too long.
    Timeout,
    /// The server could not read or update its repository approvals.
    Trust,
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
    /// Check or revoke an existing repository approval without invoking Git.
    ///
    /// # Errors
    /// Fails if the approval store cannot be read or updated.
    fn access(&self, _folder: &str, _forget: Option<&Identity>) -> Result<trust::Access, Failure> {
        Ok(trust::Access::default())
    }

    /// On a read worker, optionally watch a verified snapshot while its rows are live.
    /// Call `changed` from a background thread for a possible change. It must not block.
    /// The opaque handle stops the watch on drop without waiting for filesystem I/O.
    /// Events may be coalesced or missed, so readers must still resync periodically.
    fn observe(&self, _pin: &Identity, _changed: Box<dyn Fn() + Send>) -> Option<Box<dyn Send>> {
        None
    }

    /// Optional separate command surface. Read-only adapters cannot execute writes.
    fn writer(&self) -> Option<&dyn write::Writer> {
        None
    }

    /// List configured remotes for a verified repository pin without contacting any network peer.
    /// Credentials are never returned.
    ///
    /// # Errors
    /// Fails if the repository identity changed, was revoked, or Git cannot be read.
    fn remotes(
        &self,
        _pin: &Identity,
        _cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<remote::Peer>, Failure> {
        Ok(Vec::new())
    }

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

/// Recently approved paths for one Git tab in one attached window. The server stores
/// the validated identity. A window keeps only hints about where it can try a refresh.
/// Switching tabs or worktrees never gives a different path access to an identity.
pub struct WorktreePins<T>(Vec<(String, T)>);

impl<T> Default for WorktreePins<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> WorktreePins<T> {
    /// Return the pin for this exact path, including its spelling through symlinks.
    #[must_use]
    pub fn get(&self, folder: &str) -> Option<&T> {
        self.0
            .iter()
            .find(|(path, _)| path == folder)
            .map(|(_, pin)| pin)
    }

    /// Exact return path if the next worktree is declined at its approval prompt.
    #[must_use]
    pub fn latest(&self) -> Option<&str> {
        self.0.last().map(|(path, _)| path.as_str())
    }

    /// Keep the last eight targets so all the tabs in a window have a bounded cost.
    pub fn remember(&mut self, folder: &str, pin: T) {
        if let Some((path, last)) = self.0.last_mut()
            && path == folder
        {
            *last = pin;
            return;
        }
        self.forget(folder);
        if self.0.len() == 8 {
            self.0.remove(0);
        }
        self.0.push((folder.to_owned(), pin));
    }

    /// Invalidate only this target when its checkout is replaced or approval restarts.
    pub fn forget(&mut self, folder: &str) {
        self.0.retain(|(path, _)| path != folder);
    }
}

#[test]
fn only_recent_worktree_targets_in_a_tab_can_be_reused() {
    let mut pins = WorktreePins::default();
    for i in 0..8 {
        pins.remember(&format!("/root/{i}"), i);
    }
    pins.remember("/root/0", 99);
    pins.remember("/new", 8);
    assert_eq!(pins.get("/root/0"), Some(&99));
    assert_eq!(pins.get("/root/1"), None);
    assert_eq!(pins.get("/root/2"), Some(&2));
    assert_eq!(pins.get("/root/2/alias"), None);
    pins.forget("/root/0");
    assert_eq!(pins.get("/root/0"), None);
    assert_eq!(pins.get("/new"), Some(&8));
}
