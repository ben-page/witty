//! Operations Git can resume in a worktree and the guarded steps of a three-way resolution.
//! The `tests` module covers action availability, immutable selections and private drafts.

use std::fmt;

/// Limits the ordered cherry-pick or revert queue.
pub const MAX_SEQUENCE: usize = 64;
/// Largest editable text or individual source pane, in bytes.
pub const MAX_RESULT: usize = 512 * 1024;

/// The operation whose state the worktree records.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// A normal merge with `MERGE_HEAD`.
    Merge,
    /// Either of the two rebase backends.
    Rebase,
    /// One or more commits being replayed.
    CherryPick,
    /// One or more commits being undone.
    Revert,
    /// A squash leaves a message and a pending index but no merge to continue.
    Squash,
    /// An unmerged path matches both sides of a saved stash change.
    Stash,
    /// An unmerged index without a known operation.
    #[default]
    Unmerged,
    /// Unrecognized or incomplete sequencer state. Leave it to Git.
    Unsupported,
}

/// The state Git will use to finish or abort a rebase. Kept in the server's
/// worktree snapshot while HEAD is detached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rebase {
    /// Exact ref name, absent when the rebase started with detached HEAD.
    pub branch: Option<Vec<u8>>,
    /// Commit at the beginning of the rebase.
    pub original: String,
    /// Commit onto which changes are being replayed.
    pub onto: String,
}

/// Worktree-local progress, derived from Git's current administrative files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ongoing {
    /// Determines the names of the sides and supported commands.
    pub kind: Kind,
    /// Full object name of the incoming or replayed revision, if known.
    pub target: Option<String>,
    /// Current rebase step and total.
    pub progress: Option<(u32, u32)>,
    /// Number of sequencer entries still pending, including the current one.
    pub remaining: Option<u32>,
    /// Whether any unmerged entries remain.
    pub unresolved: bool,
    /// Server-only recovery information checked before a sequencer transition.
    pub rebase: Option<Box<Rebase>>,
    /// Server-only metadata identifying the operation between review and execution.
    pub stamp: Vec<u8>,
}

impl Ongoing {
    /// Only expose Git commands that apply to this operation.
    #[must_use]
    pub fn permits(&self, action: Action) -> bool {
        let sequenced = matches!(self.kind, Kind::CherryPick | Kind::Revert | Kind::Rebase);
        match action {
            Action::Skip => sequenced,
            Action::Abort => sequenced || self.kind == Kind::Merge,
            Action::Continue => !self.unresolved && (sequenced || self.kind == Kind::Merge),
        }
    }
}

/// A transition on an existing operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Resume after marking all affected paths resolved.
    Continue,
    /// Discard the current step and try the next.
    Skip,
    /// Ask Git to return to the pre-operation state.
    Abort,
}

/// Ways to integrate one or more immutable commit selections.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Allow fast-forward or a merge commit.
    Merge,
    /// Refuse a merge commit.
    FastForward,
    /// Leave a combined change staged for review.
    Squash,
    /// Replay this branch onto another commit.
    Rebase,
    /// Apply the selected changes in order.
    CherryPick,
    /// Invert the selected changes in order.
    Revert,
}

/// A reviewed, ordered list of full commit IDs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Start {
    /// Kind of integration to start.
    pub mode: Mode,
    /// Exact commit IDs in execution order.
    pub targets: Vec<String>,
    /// For changes to merge commits, the one-based parent to treat as mainline.
    pub mainline: Option<u16>,
}

impl Start {
    /// Reject shorthand revisions, duplicates and options that would change command shape.
    #[must_use]
    pub fn valid(&self) -> bool {
        let sequence = matches!(self.mode, Mode::CherryPick | Mode::Revert);
        let limit = if sequence { MAX_SEQUENCE } else { 1 };
        (1..=limit).contains(&self.targets.len())
            && self.mainline.is_none_or(|parent| sequence && parent != 0)
            && self.targets.iter().enumerate().all(|(i, oid)| {
                matches!(oid.len(), 40 | 64)
                    && oid
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                    && !self.targets[..i].contains(oid)
            })
    }
}

/// An exact unmerged path and its server-only read evidence.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Ticket {
    /// Literal worktree-relative path.
    pub path: Vec<u8>,
    /// The operation, stage and working file identities. Never sent to the window.
    pub proof: Vec<u8>,
}

impl fmt::Debug for Ticket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Ticket(..)")
    }
}

/// The two index stages the user can take as a whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Stage two, including the new base during a rebase.
    Current,
    /// Stage three, including the replayed commit during a rebase.
    Incoming,
}

/// One explicitly confirmed consequence for an unmerged path.
#[derive(Clone, PartialEq, Eq)]
pub enum Resolution {
    /// Replace only the working file with this edited result.
    Save(String),
    /// Replace the working file or remove it for a deleted side.
    Take(Side),
    /// Stage the current result or its deletion.
    Mark,
    /// Choose a gitlink in the index without switching the nested worktree.
    MarkLink(Side),
    /// Run a configured merge tool on a private copy and save its output.
    Tool,
}

impl fmt::Debug for Resolution {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Save(_) => f.write_str("Save(..)"),
            Self::Take(side) => f.debug_tuple("Take").field(side).finish(),
            Self::Mark => f.write_str("Mark"),
            Self::MarkLink(side) => f.debug_tuple("MarkLink").field(side).finish(),
            Self::Tool => f.write_str("Tool"),
        }
    }
}

/// A read, a new operation or one guarded step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Read the three stages and the actual working result.
    Open(Vec<u8>),
    /// Start an integration.
    Start(Start),
    /// Act on the operation from the reviewed status.
    Transition(Action),
    /// Save or stage a previously inspected conflict.
    Resolve(Box<Ticket>, Resolution),
}

/// A bounded pane of the resolver. Missing stages are represented by absent sources.
#[derive(Clone, PartialEq, Eq)]
pub enum Body {
    /// Full editable UTF-8 with the original line endings.
    Text(String),
    /// Binary or non-UTF-8.
    Binary,
    /// Over the per-pane limit.
    Large,
    /// Submodule pointer.
    Gitlink,
    /// Link contents are never followed.
    Symlink,
    /// No working file exists at the selected path.
    Deleted,
}

impl fmt::Debug for Body {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Text(_) => "Text(..)",
            Self::Binary => "Binary",
            Self::Large => "Large",
            Self::Gitlink => "Gitlink",
            Self::Symlink => "Symlink",
            Self::Deleted => "Deleted",
        })
    }
}

/// An exact index stage.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    /// Blob or submodule commit.
    pub oid: String,
    /// File type and executable bit in Git's octal mode format.
    pub mode: u32,
    /// Complete text where safe.
    pub body: Body,
}

/// Resolver read result, including the identity kept only by the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Details {
    /// File and index evidence used to reject stale edits.
    pub guard: Ticket,
    /// Safe display name, never used as an argument.
    pub label: String,
    /// Current commit if the branch is born.
    pub head: Option<String>,
    /// Source roles and revisions.
    pub ongoing: Ongoing,
    /// Common ancestor, current and incoming, in index order.
    pub stages: [Option<Source>; 3],
    /// Current working file. It may already have been edited outside Witty.
    pub working: Body,
}

impl Details {
    /// The server retains this separately from the wire result.
    #[must_use]
    pub fn ticket(&self) -> Option<&Ticket> {
        Some(&self.guard)
    }
}

#[cfg(test)]
mod tests;
