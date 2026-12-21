//! Bounded working-copy actions and commit composer data.
//! `tests` checks stale handles, action groups and draft privacy.

use crate::{
    WireText, WireVec,
    review::{PathKey, Selections},
};
use serde::{Deserialize, Serialize};
use std::fmt;
use witty_core::git::{
    MAX_FILES, MAX_PATH,
    stage::{self as core, MAX_IDENT, MAX_MESSAGE, MAX_PICKS, MAX_RECENT},
    write::{Basis, Problem},
};

#[cfg(test)]
mod tests;

/// Exact change requested by the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    /// Add changes to the index.
    Stage,
    /// Remove changes from the index.
    Unstage,
    /// Revert unstaged tracked edits.
    Discard,
    /// Remove identified untracked files.
    Delete,
    /// Delete exact untracked rows and empty directories down to this component depth.
    DeleteFolder(u16),
}

impl From<Action> for core::Action {
    fn from(value: Action) -> Self {
        match value {
            Action::Stage => Self::Stage,
            Action::Unstage => Self::Unstage,
            Action::Discard => Self::Discard,
            Action::Delete => Self::Delete,
            Action::DeleteFolder(depth) => Self::DeleteFolder(depth),
        }
    }
}

/// A selection can only name rows within a specific displayed diff.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Selection {
    /// One hunk header.
    Hunk(u32),
    /// Changed lines in increasing patch order.
    Lines(WireVec<u32, MAX_PICKS>),
}

/// Per-commit author and committer override.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Author {
    /// Person's name.
    pub name: WireText<MAX_IDENT>,
    /// One address without brackets.
    pub email: WireText<MAX_IDENT>,
}

/// Message supplied at preview time. Never persisted in the workspace.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Commit {
    /// Complete subject and body.
    pub message: WireText<MAX_MESSAGE>,
    /// Replace the reviewed HEAD.
    pub amend: bool,
    /// Add the Signed-off-by trailer.
    pub sign_off: bool,
    /// Sign using Git's configured mechanism.
    pub sign: bool,
    /// Optional one-use identity.
    pub identity: Option<Author>,
}

/// Working-copy intent. All file handles must be server-issued.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    /// Read defaults or load a previously displayed template.
    Compose {
        /// Git must still report this exact configured location.
        template: Option<WireText<MAX_PATH>>,
    },
    /// Change one or more files.
    Files {
        /// Direction and target of the change.
        action: Action,
        /// Status row handles, ordered and unique.
        paths: WireVec<PathKey, MAX_FILES>,
    },
    /// Change selected lines in one reviewed patch.
    Partial {
        /// Direction of the change.
        action: Action,
        /// Published working diff request.
        review: u64,
        /// Hunk or changed lines.
        selection: Selection,
    },
    /// Review a proposed commit.
    Commit(Box<Commit>),
    /// Move exactly one untracked nested repository to desktop Trash.
    TrashRepository(PathKey),
}

/// Commit composer data requested by this tab only.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Details {
    /// Default Git author.
    pub author: WireText<1024>,
    /// Default Git committer.
    pub committer: WireText<1024>,
    /// HEAD's original author, preserved by amend.
    pub previous_author: Option<WireText<1024>>,
    /// HEAD message if it fits without loss.
    pub previous_message: Option<WireText<MAX_MESSAGE>>,
    /// The current branch disallows rewriting HEAD.
    pub protected: bool,
    /// Repository signing preference.
    pub sign: bool,
    /// Location offered for explicit template loading.
    pub template: Option<WireText<MAX_PATH>>,
    /// Deliberately loaded template.
    pub loaded: Option<WireText<MAX_MESSAGE>>,
    /// Recently committed messages.
    pub recent: WireVec<WireText<MAX_MESSAGE>, MAX_RECENT>,
}

macro_rules! private_debug {
    ($($ty:ident),+) => {
        $(impl fmt::Debug for $ty {
            fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{
                f.write_str(concat!(stringify!($ty)," { .. }"))
            }
        })+
    };
}
private_debug!(Author, Commit, Details);

impl Commit {
    fn resolve(&self) -> Result<core::Request, Problem> {
        let draft = core::Commit {
            message: self.message.to_string(),
            amend: self.amend,
            sign_off: self.sign_off,
            sign: self.sign,
            identity: self.identity.as_ref().map(|id| core::Author {
                name: id.name.to_string(),
                email: id.email.to_string(),
            }),
        };
        if !draft.valid() {
            return Err(Problem::new(
                "Check the commit message, name and email address.",
            ));
        }
        Ok(core::Request::Commit(Box::new(draft)))
    }
}

fn files(
    basis: &Basis,
    selections: &impl Selections,
    action: core::Action,
    keys: &[PathKey],
) -> Result<core::Request, Problem> {
    let mut rows = Vec::with_capacity(keys.len());
    for &key in keys {
        let (row, original) = key.status_row();
        let item = basis.board.files.get(row).ok_or_else(Problem::stale)?;
        if key.request != basis.generation
            || original
            || rows.last().is_some_and(|r| *r >= row)
            || item.path.ends_with(b"/")
            || !action.accepts(item.xy, item.conflict)
            || item.path != selections.path(key)?
        {
            return Err(Problem::stale());
        }
        rows.push(row);
    }
    if rows.is_empty() {
        return Err(Problem::invalid());
    }
    Ok(core::Request::Files { action, rows })
}

impl Request {
    /// Resolve exact board and patch handles against the current view.
    ///
    /// # Errors
    /// Reject expired, mixed, oversized or ambiguous selections.
    pub fn resolve(
        &self,
        basis: &Basis,
        selections: &impl Selections,
    ) -> Result<core::Request, Problem> {
        match self {
            Self::Compose { template } => Ok(core::Request::Compose {
                template: template.as_ref().map(ToString::to_string),
            }),
            Self::Commit(commit) => commit.resolve(),
            Self::TrashRepository(key) => {
                let (row, original) = key.status_row();
                let file = basis.board.files.get(row).ok_or_else(Problem::stale)?;
                if original
                    || key.request != basis.generation
                    || file.xy != *b"??"
                    || file.conflict
                    || !file.path.ends_with(b"/")
                    || file.path != selections.path(*key)?
                {
                    return Err(Problem::stale());
                }
                Ok(core::Request::TrashRepository(row))
            }
            Self::Files { action, paths } => files(basis, selections, (*action).into(), paths),
            Self::Partial {
                action,
                review,
                selection,
            } => {
                if matches!(action, Action::Delete | Action::DeleteFolder(_))
                    || !basis
                        .patch
                        .as_ref()
                        .is_some_and(|(id, patch)| id == review && patch.evidence.is_some())
                {
                    return Err(Problem::stale());
                }
                let selection = match selection {
                    Selection::Hunk(row) => core::Selection::Hunk(*row),
                    Selection::Lines(lines) => {
                        if lines.is_empty() || !lines.windows(2).all(|w| w[0] < w[1]) {
                            return Err(Problem::invalid());
                        }
                        core::Selection::Lines(lines.to_vec())
                    }
                };
                Ok(core::Request::Partial {
                    action: (*action).into(),
                    review: *review,
                    selection,
                })
            }
        }
    }
}

impl From<&core::Details> for Details {
    fn from(data: &core::Details) -> Self {
        Self {
            author: WireText::cut(data.author.as_str()),
            committer: WireText::cut(data.committer.as_str()),
            previous_author: data.previous_author.as_deref().map(WireText::cut),
            previous_message: data
                .previous_message
                .as_deref()
                .and_then(|msg| WireText::try_new(msg).ok()),
            protected: data.protected,
            sign: data.sign,
            template: data
                .template
                .as_deref()
                .and_then(|path| WireText::try_new(path).ok()),
            loaded: data
                .loaded
                .as_deref()
                .and_then(|msg| WireText::try_new(msg).ok()),
            recent: WireVec::cut(
                data.recent
                    .iter()
                    .filter_map(|msg| WireText::try_new(msg.as_str()).ok())
                    .collect(),
            ),
        }
    }
}
