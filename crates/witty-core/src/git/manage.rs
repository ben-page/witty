//! Operations on repository refs, stash objects and linked checkouts.
//! Row numbers only have meaning against the server's matching status snapshot.

use std::fmt;

/// The sidebar can display this many bytes without eliding the target.
pub const NAME_BYTES: usize = 1024;
/// Limit annotation and stash names well below the command argument budget.
pub const MESSAGE_BYTES: usize = 16 * 1024;

/// Extra identities never included in the board sent to a window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    /// Parallel to references. A display-only name cannot become a command argument.
    pub refs: Vec<Option<Tip>>,
    /// Full HEAD for each listed worktree, absent in bare repositories.
    pub heads: Vec<Option<String>>,
}

/// A direct, unpeeled object ID. Recreating an annotated tag on the same commit changes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tip {
    /// Exact UTF-8 short name or the server-issued numeric stash selector.
    pub name: String,
    /// Original object ID before resolving a tag to a commit.
    pub oid: String,
}

/// A request to prepare an edit or inspect a selected object.
#[derive(Clone, PartialEq, Eq)]
pub enum Request {
    /// Create a local branch at a reviewed commit.
    Branch {
        /// New short name.
        name: String,
        /// Server-selected commit.
        at: String,
        /// Also check out the new branch.
        switch: bool,
    },
    /// Change a local branch name.
    Rename {
        /// Local branch row.
        row: u32,
        /// New short branch name.
        name: String,
    },
    /// Check out a local branch.
    Switch(u32),
    /// Switch to an exact commit without attaching a branch.
    Detach(String),
    /// Set an existing local branch's upstream.
    Track {
        /// Local branch row.
        local: u32,
        /// Remote-tracking branch row.
        remote: u32,
    },
    /// Create a tracking branch and switch to it.
    Checkout {
        /// Remote-tracking branch row.
        remote: u32,
        /// New local name.
        name: String,
    },
    /// Create an immutable tag ref.
    Tag {
        /// New short tag name.
        name: String,
        /// Server-selected commit.
        at: String,
        /// Annotation and signing preference.
        tag: Tag,
    },
    /// Delete an existing local, remote-tracking or tag ref.
    Delete(u32),
    /// Inspect or explicitly change protection of a named branch.
    Protect {
        /// Branch row.
        row: u32,
        /// None queries the current setting.
        enabled: Option<bool>,
    },
    /// Stash only these files, isolating any other staged edits.
    SelectedStash {
        /// Optional stash name.
        message: String,
        /// Exact rows in the current status.
        files: Vec<u32>,
    },
    /// Save the selected working files and their index changes.
    Save {
        /// Optional stash name.
        message: String,
        /// Explicit consent to include selected untracked files.
        untracked: bool,
        /// Nonempty rows in the reviewed status snapshot.
        files: Vec<u32>,
    },
    /// Inspect or use a reviewed stash.
    Stash {
        /// Stash row.
        row: u32,
        /// Requested operation.
        action: Stash,
    },
    /// Add a linked checkout.
    Add {
        /// Local or remote-tracking branch row.
        row: u32,
        /// New absolute folder.
        path: String,
        /// New local branch from this base. Tracks its source only for a remote branch.
        local: Option<String>,
    },
    /// Update a linked checkout.
    Tree {
        /// Index in the list of worktrees.
        row: u32,
        /// Requested operation.
        action: Tree,
    },
    /// Show a preview before pruning missing entries.
    Prune,
    /// Advance an unused branch to a remote-tracking tip without touching HEAD.
    FastForward {
        /// Local branch row.
        local: u32,
        /// Remote-tracking branch row.
        remote: u32,
    },
    /// Read the original tag object at this snapshot row.
    InspectTag(u32),
}

/// Tag format. Signed tags also carry an annotation.
#[derive(Clone, PartialEq, Eq)]
pub enum Tag {
    /// Direct ref to a commit.
    Lightweight,
    /// Unsigned tag object and message.
    Annotated(String),
    /// Signed tag object and message.
    Signed(String),
}

/// An operation on an existing stash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stash {
    /// Preview the exact object, including untracked files.
    Inspect(super::DiffOptions),
    /// Permanently forget this entry.
    Drop,
    /// Apply, optionally restoring the index as well.
    Apply(bool),
    /// Drop only after a clean application. Optionally restore the index.
    Pop(bool),
    /// Restore the original base and index on a new branch.
    Branch(String),
}

/// An operation on an existing linked worktree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tree {
    /// Optional lock reason.
    Lock(String),
    /// Release a Git worktree lock.
    Unlock,
    /// Move to this new absolute path.
    Move(String),
    /// Delete the clean, idle checkout.
    Remove,
}

/// Additional information requested by the management dialog.
#[derive(Clone, PartialEq, Eq)]
pub enum Details {
    /// Effective local branch protection.
    Protection {
        /// Confirm the exact name in the form.
        name: String,
        /// Current setting.
        enabled: bool,
    },
    /// Bounded stash preview including its third parent.
    Stash {
        /// Object ID.
        at: String,
        /// Safe display text.
        text: String,
        /// The diff exceeded its display budget.
        truncated: bool,
    },
    /// The original tag object or a lightweight tag description.
    Tag {
        /// Selected tag row.
        row: u32,
        /// Bounded display text.
        text: String,
    },
}

impl fmt::Debug for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Manage request")
    }
}
impl fmt::Debug for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Tag format")
    }
}
impl fmt::Debug for Details {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Manage details")
    }
}

/// Accept a single, unambiguous short ref name. The adapter also checks its namespace with Git.
#[must_use]
pub fn valid_name(name: &str) -> bool {
    let literal_oid = matches!(name.len(), 40 | 64) && name.bytes().all(|c| c.is_ascii_hexdigit());
    !name.is_empty()
        && name.len() <= NAME_BYTES
        && !name.starts_with(['-', '/'])
        && !name.starts_with("refs/")
        && !matches!(
            name,
            "@" | "HEAD"
                | "FETCH_HEAD"
                | "ORIG_HEAD"
                | "MERGE_HEAD"
                | "REBASE_HEAD"
                | "REVERT_HEAD"
                | "CHERRY_PICK_HEAD"
        )
        && !literal_oid
        && !name.ends_with('.')
        && !name.contains("..")
        && !name.contains("@{")
        && !name
            .chars()
            .any(|c| super::label_control(c) || " ~^:?*[\\\u{fffd}".contains(c))
        && name.split('/').all(|component| {
            !component.is_empty()
                && !component.starts_with('.')
                && !component.as_bytes().ends_with(b".lock")
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn safe_short_names_are_unambiguous() {
        for bad in [
            "",
            "@",
            "HEAD",
            "@{-1}",
            "refs/foo",
            "-D",
            "v1~",
            "bad:src",
            "bad..name",
            ".bad",
            "a.lock",
            "a//b",
            "foo\u{202e}bar",
            &"a".repeat(40),
        ] {
            assert!(!valid_name(bad), "{bad}");
        }
        for good in ["main", "issue/no-1", "éléphant", "a+b", "v1.0.0"] {
            assert!(valid_name(good), "{good}");
        }
    }
}
