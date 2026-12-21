//! Local changes, patch selections and commit drafts. Server-side evidence never goes on the wire.
//! Input checks and privacy cases are in `tests`.

use super::{DiffOptions, Scope};
use std::{collections::BTreeMap, fmt};

#[cfg(test)]
mod tests;

/// Maximum size of one UTF-8 commit message or template.
pub const MAX_MESSAGE: usize = 64 * 1024;
/// Limit for one line selection. A hunk only needs its header row.
pub const MAX_PICKS: usize = 65_536;
/// Number of recently used messages offered by the composer.
pub const MAX_RECENT: usize = 10;
/// Maximum size of an identity field.
pub const MAX_IDENT: usize = 512;

/// The destination is always implied by this operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Update the index from the working tree.
    Stage,
    /// Update the index from HEAD (or the empty tree on an unborn branch).
    Unstage,
    /// Replace only unstaged tracked edits with the indexed bytes.
    Discard,
    /// Remove the named untracked files, never a directory.
    Delete,
    /// Delete exact untracked rows and empty directories down to this component depth.
    DeleteFolder(u16),
}

impl Action {
    /// Check group membership using Git's X and Y status columns.
    #[must_use]
    pub fn accepts(self, xy: [u8; 2], conflict: bool) -> bool {
        if conflict {
            return false;
        }
        match self {
            Self::Stage => xy == *b"??" || matches!(xy[1], b'M' | b'T' | b'D' | b'A'),
            Self::Unstage => matches!(xy[0], b'M' | b'T' | b'D' | b'A' | b'R' | b'C'),
            Self::Discard => matches!(xy[1], b'M' | b'T' | b'D'),
            Self::Delete | Self::DeleteFolder(_) => xy == *b"??",
        }
    }
}

/// Zero-based row numbers into one reviewed unified patch, including metadata rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Selection {
    /// A hunk header, selecting that hunk's changed rows.
    Hunk(u32),
    /// Distinct addition or deletion rows, in increasing order.
    Lines(Vec<u32>),
}

/// Use this identity just for the requested commit.
#[derive(Clone, PartialEq, Eq)]
pub struct Author {
    /// Display name.
    pub name: String,
    /// One email address without brackets.
    pub email: String,
}

impl Author {
    pub(super) fn valid(&self) -> bool {
        [&self.name, &self.email].iter().all(|s| {
            !s.is_empty()
                && s.len() <= MAX_IDENT
                && s.trim() == s.as_str()
                && !s.contains(['<', '>'])
                && !s.chars().any(super::label_control)
        }) && !self.email.contains([',', ';'])
            && !self.email.chars().any(char::is_whitespace)
            && self.email.split_once('@').is_some_and(|(name, domain)| {
                !name.is_empty() && !domain.is_empty() && !domain.contains('@')
            })
    }
}

/// A submitted draft. The operation never accepts a shell command or editor.
#[derive(Clone, PartialEq, Eq)]
pub struct Commit {
    /// Subject and optional body.
    pub message: String,
    /// Replace the current commit.
    pub amend: bool,
    /// Request Git's Signed-off-by trailer.
    pub sign_off: bool,
    /// Enable Git's configured signature mechanism for this commit.
    pub sign: bool,
    /// Override the author and committer just for this commit.
    pub identity: Option<Author>,
}

impl Commit {
    /// Check bounds before asking Git to interpret the message or identity.
    #[must_use]
    pub fn valid(&self) -> bool {
        valid_text(&self.message) && self.identity.as_ref().is_none_or(Author::valid)
    }
}

/// Safe multiline text for the commit editor.
#[must_use]
pub fn valid_text(text: &str) -> bool {
    !text.trim().is_empty()
        && text.len() <= MAX_MESSAGE
        && !text
            .chars()
            .any(|c| !matches!(c, '\n' | '\t') && super::label_control(c))
}

/// Requests resolved against one immutable server-owned status and patch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Read identity and message history. An explicit template request echoes its prior location.
    Compose {
        /// Optional displayed location to recheck against Git configuration.
        template: Option<String>,
    },
    /// Exact file rows, in board order.
    Files {
        /// Change the index or working tree.
        action: Action,
        /// Status row numbers after validating wire path keys.
        rows: Vec<usize>,
    },
    /// Use changed lines from a server-owned working patch.
    Partial {
        /// Direction of application.
        action: Action,
        /// Successful patch request ID.
        review: u64,
        /// Line or hunk positions, never client-supplied patch bytes.
        selection: Selection,
    },
    /// Submit a draft for review.
    Commit(Box<Commit>),
    /// Move one standalone, untracked repository to the desktop Trash.
    TrashRepository(usize),
}

/// Read-only composer defaults. The template body is requested separately.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Details {
    /// Git's default author, empty when unavailable.
    pub author: String,
    /// Git's default committer.
    pub committer: String,
    /// Current commit's author when amending.
    pub previous_author: Option<String>,
    /// HEAD message if it fits the editor without loss.
    pub previous_message: Option<String>,
    /// The current branch disallows rewriting HEAD.
    pub protected: bool,
    /// Configured signing default.
    pub sign: bool,
    /// Configured template path as shown by Git.
    pub template: Option<String>,
    /// Loaded template text, only after an explicit request.
    pub loaded: Option<String>,
    /// Recent nonempty commit messages starting at HEAD.
    pub recent: Vec<String>,
}

/// The raw index and working file identities of reviewed names, bounded on read.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Facts {
    /// Full symbolic HEAD, empty when detached. None means inspection failed.
    pub branch: Option<Vec<u8>>,
    /// Complete raw staged delta, including blob IDs and modes, for commit validation.
    pub staged: Option<Vec<u8>>,
    /// Snapshot-specific evidence by exact relative path.
    pub paths: BTreeMap<Vec<u8>, Stamp>,
}

/// Full index entries and the working-copy evidence for one path.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Stamp {
    /// All stages, including unresolved entries. None means the read failed.
    pub index: Option<Vec<u8>>,
    /// Identity of the filesystem object including kind and mode.
    pub stat: Option<[u64; 8]>,
    /// Content digest, symlink target or absent marker. None for unsafe or oversized paths.
    pub content: Option<Vec<u8>>,
}

/// Private evidence retained alongside a working diff.
#[derive(Clone, PartialEq, Eq)]
pub struct Receipt {
    /// Original file query scope.
    pub scope: Scope,
    /// Exact path bytes.
    pub path: Vec<u8>,
    /// Original rename path, if used in the query.
    pub original: Option<Vec<u8>>,
    /// How Git built the displayed patch.
    pub options: DiffOptions,
    /// Relevant raw index and filesystem evidence at preview time.
    pub facts: Facts,
}

macro_rules! private_debug {
    ($($ty:ident),+) => {
        $(impl fmt::Debug for $ty {
            fn fmt(&self, f:&mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(concat!(stringify!($ty), " { .. }"))
            }
        })+
    };
}
private_debug!(Author, Commit, Details, Facts, Stamp, Receipt);
