//! Bounded management requests. Only new names and new destinations cross as literal text.
//! The `tests` pin the messages and exercise the limits.

use crate::review::{Oid, Selections};
use crate::{WirePath, WireText, WireVec};
use serde::{Deserialize, Serialize};
use std::fmt;
use witty_core::git::{
    MAX_EXPANDED_PATCH, MAX_FILES, RefKind, manage as core,
    write::{Basis, Problem},
};

/// A proposed short name, or a worktree lock reason.
pub type Name = WireText<{ core::NAME_BYTES }>;
/// A typed annotation or stash message.
pub type Message = WireText<{ core::MESSAGE_BYTES }>;

/// A request to prepare an edit or inspect a selected object.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    /// Create a local branch at a reviewed commit.
    Branch {
        /// New short name.
        name: Name,
        /// Server-selected commit.
        at: Oid,
        /// Also check out the new branch.
        switch: bool,
    },
    /// Change a local branch name.
    Rename {
        /// Local branch row.
        row: u32,
        /// New short branch name.
        name: Name,
    },
    /// Check out a local branch.
    Switch(u32),
    /// Switch to an exact commit without attaching a branch.
    Detach(Oid),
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
        name: Name,
    },
    /// Create an immutable tag ref.
    Tag {
        /// New short tag name.
        name: Name,
        /// Server-selected commit.
        at: Oid,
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
    /// Save the selected working files and their index changes.
    Save {
        /// Optional stash name.
        message: Message,
        /// Explicit consent to include selected untracked files.
        untracked: bool,
        /// Nonempty rows in the reviewed status snapshot.
        files: WireVec<u32, MAX_FILES>,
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
        path: WirePath,
        /// New local branch from this base. Tracks its source only for a remote branch.
        local: Option<Name>,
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
    /// Stash only these files, isolating any other staged edits.
    SelectedStash {
        /// Optional stash name.
        message: Message,
        /// Exact rows in the current status.
        files: WireVec<u32, MAX_FILES>,
    },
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
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tag {
    /// Direct ref to a commit.
    Lightweight,
    /// Unsigned tag object and message.
    Annotated(Message),
    /// Signed tag object and message.
    Signed(Message),
}

/// An operation on an existing stash.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stash {
    /// Preview the exact object, including untracked files.
    Inspect(crate::review::Options),
    /// Permanently forget this entry.
    Drop,
    /// Apply, optionally restoring the index as well.
    Apply(bool),
    /// Drop only after a clean application. Optionally restore the index.
    Pop(bool),
    /// Restore the original base and index on a new branch.
    Branch(Name),
}

/// An operation on an existing linked worktree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tree {
    /// Optional lock reason.
    Lock(Name),
    /// Release a Git worktree lock.
    Unlock,
    /// Move to this new absolute path.
    Move(WirePath),
    /// Delete the clean, idle checkout.
    Remove,
}

/// Additional information requested by the management dialog.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Details {
    /// Effective local branch protection.
    Protection {
        /// Confirm the exact name in the form.
        name: Name,
        /// Current setting.
        enabled: bool,
    },
    /// Bounded stash preview including its third parent.
    Stash {
        /// Object ID.
        at: Oid,
        /// Safe display text.
        text: WireText<MAX_EXPANDED_PATCH>,
        /// The diff exceeded its display budget.
        truncated: bool,
    },
    /// The original tag object or a lightweight tag description.
    Tag {
        /// Selected tag row.
        row: u32,
        /// Bounded display text.
        text: Message,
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

fn reference(basis: &Basis, row: u32, kinds: &[RefKind]) -> Result<u32, Problem> {
    let r = basis
        .board
        .references
        .get(row as usize)
        .ok_or_else(Problem::stale)?;
    if !kinds.contains(&r.kind)
        || !matches!(basis.board.manage.refs.get(row as usize), Some(Some(_)))
    {
        return Err(Problem::invalid());
    }
    Ok(row)
}

impl Request {
    /// Bind this operation to the displayed snapshot and resolve published commit identities.
    ///
    /// # Errors
    /// Reject unknown commits, expired rows and selections in the wrong group.
    pub fn resolve(
        &self,
        basis: &Basis,
        selections: &impl Selections,
    ) -> Result<core::Request, Problem> {
        use RefKind::{Branch, RemoteBranch, Stash as StashRef, Tag as TagRef};
        use core::Request as R;
        Ok(match self {
            Self::Branch { name, at, switch } => R::Branch {
                name: name.to_string(),
                at: selections.oid(at)?,
                switch: *switch,
            },
            Self::Rename { row, name } => R::Rename {
                row: reference(basis, *row, &[Branch])?,
                name: name.to_string(),
            },
            Self::Switch(row) => R::Switch(reference(basis, *row, &[Branch])?),
            Self::Detach(oid) => R::Detach(selections.oid(oid)?),
            Self::InspectTag(row) => R::InspectTag(reference(basis, *row, &[TagRef])?),
            Self::FastForward { local, remote } => R::FastForward {
                local: reference(basis, *local, &[Branch])?,
                remote: reference(basis, *remote, &[RemoteBranch])?,
            },
            Self::Track { local, remote } => R::Track {
                local: reference(basis, *local, &[Branch])?,
                remote: reference(basis, *remote, &[RemoteBranch])?,
            },
            Self::Checkout { remote, name } => R::Checkout {
                remote: reference(basis, *remote, &[RemoteBranch])?,
                name: name.to_string(),
            },
            Self::Tag { name, at, tag } => R::Tag {
                name: name.to_string(),
                at: selections.oid(at)?,
                tag: tag.resolve(),
            },
            Self::Delete(row) => {
                R::Delete(reference(basis, *row, &[Branch, RemoteBranch, TagRef])?)
            }
            Self::Protect { row, enabled } => R::Protect {
                row: reference(basis, *row, &[Branch])?,
                enabled: *enabled,
            },
            Self::SelectedStash { message, files } => {
                if files.is_empty()
                    || !files.windows(2).all(|p| p[0] < p[1])
                    || files.iter().any(|i| *i as usize >= basis.board.files.len())
                {
                    return Err(Problem::invalid());
                }
                R::SelectedStash {
                    message: message.to_string(),
                    files: files.to_vec(),
                }
            }
            Self::Save {
                message,
                untracked,
                files,
            } => {
                if files.is_empty() || files.iter().any(|i| *i as usize >= basis.board.files.len())
                {
                    return Err(Problem::invalid());
                }
                R::Save {
                    message: message.to_string(),
                    untracked: *untracked,
                    files: files.to_vec(),
                }
            }
            Self::Stash { row, action } => R::Stash {
                row: reference(basis, *row, &[StashRef])?,
                action: action.resolve(),
            },
            Self::Add { row, path, local } => R::Add {
                row: reference(
                    basis,
                    *row,
                    if local.is_some() {
                        &[Branch, RemoteBranch]
                    } else {
                        &[Branch]
                    },
                )?,
                path: path.to_string(),
                local: local.as_ref().map(ToString::to_string),
            },
            Self::Tree { row, action } => {
                if *row as usize >= basis.board.worktrees.len() {
                    return Err(Problem::invalid());
                }
                R::Tree {
                    row: *row,
                    action: action.resolve(),
                }
            }
            Self::Prune => R::Prune,
        })
    }
}

impl Tag {
    fn resolve(&self) -> core::Tag {
        match self {
            Self::Lightweight => core::Tag::Lightweight,
            Self::Annotated(message) => core::Tag::Annotated(message.to_string()),
            Self::Signed(message) => core::Tag::Signed(message.to_string()),
        }
    }
}

impl Stash {
    fn resolve(&self) -> core::Stash {
        match self {
            Self::Inspect(options) => core::Stash::Inspect((*options).into()),
            Self::Drop => core::Stash::Drop,
            Self::Apply(index) => core::Stash::Apply(*index),
            Self::Pop(index) => core::Stash::Pop(*index),
            Self::Branch(name) => core::Stash::Branch(name.to_string()),
        }
    }
}

impl Tree {
    fn resolve(&self) -> core::Tree {
        match self {
            Self::Lock(reason) => core::Tree::Lock(reason.to_string()),
            Self::Unlock => core::Tree::Unlock,
            Self::Move(path) => core::Tree::Move(path.to_string()),
            Self::Remove => core::Tree::Remove,
        }
    }
}

impl From<&core::Details> for Details {
    fn from(details: &core::Details) -> Self {
        match details {
            core::Details::Tag { row, text } => Self::Tag {
                row: *row,
                text: Message::cut(text),
            },
            core::Details::Protection { name, enabled } => Self::Protection {
                name: Name::cut(name),
                enabled: *enabled,
            },
            core::Details::Stash {
                at,
                text,
                truncated,
            } => Self::Stash {
                at: Oid::cut(at),
                text: WireText::cut(text),
                truncated: *truncated || text.len() > MAX_EXPANDED_PATCH,
            },
        }
    }
}

#[cfg(test)]
mod tests;
