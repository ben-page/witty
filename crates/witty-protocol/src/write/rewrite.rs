//! Bounded interactive rebase drafts. The server resolves the endpoints against
//! the tab and re-enumerates every intervening object before showing a preview.
//! The `tests` cover bounded input and private diagnostics.
use crate::{
    WireText, WireVec,
    review::{Oid, Selections},
};
pub use core::{Action, MESSAGE_BYTES};
use serde::{Deserialize, Serialize};
use std::fmt;
use witty_core::git::{
    integration::MAX_SEQUENCE,
    rewrite as core,
    write::{Basis, Problem},
};

/// A complete message, never a truncated edit.
pub type Message = WireText<MESSAGE_BYTES>;

#[derive(Serialize, Deserialize)]
#[serde(remote = "Action")]
enum WireAction {
    Pick,
    Edit,
    Reword,
    Squash,
    Fixup,
    Drop,
}

/// Only typed choices can reach Git.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    /// Full original object name, matched to the range server-side.
    pub oid: Oid,
    /// Treatment of this row.
    #[serde(with = "WireAction")]
    pub action: Action,
    /// Replacement for squash and reword, empty otherwise.
    pub message: Message,
}

/// Editor lookup or confirmation request.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    /// Load the range starting at this published object.
    Inspect(Oid),
    /// Propose the reviewed instruction list.
    Start {
        /// Oldest selected commit, inclusive.
        first: Oid,
        /// Branch tip at inspection.
        head: Oid,
        /// New base, if moving to a different parent.
        onto: Option<Oid>,
        /// Every row in order.
        steps: WireVec<Step, MAX_SEQUENCE>,
    },
}

/// A single editable commit.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Commit {
    /// Original object name.
    pub oid: Oid,
    /// Original ordered parents, used to show the shape of merges.
    pub parents: WireVec<Oid, 2>,
    /// Original full text.
    pub message: Message,
}

/// Authoritative range from the adapter.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Details {
    /// Parent of the selection, if any.
    pub base: Option<Oid>,
    /// Rows in execution order.
    pub commits: WireVec<Commit, MAX_SEQUENCE>,
}

impl fmt::Debug for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Git rewrite (private)")
    }
}

impl fmt::Debug for Details {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Git rewrite details (private)")
    }
}

fn id(oid: &Oid) -> bool {
    matches!(oid.len(), 40 | 64) && oid.bytes().all(|b| b.is_ascii_hexdigit())
}

impl Request {
    pub(crate) fn valid(&self) -> bool {
        match self {
            Self::Inspect(first) => id(first),
            Self::Start {
                first,
                head,
                onto,
                steps,
            } => {
                id(first)
                    && id(head)
                    && onto.as_ref().is_none_or(id)
                    && !steps.is_empty()
                    && steps.iter().all(|s| {
                        id(&s.oid)
                            && if s.action.needs_message() {
                                witty_core::git::stage::valid_text(&s.message)
                            } else {
                                s.message.is_empty()
                            }
                    })
            }
        }
    }

    pub(crate) fn resolve(
        &self,
        basis: &Basis,
        selection: &impl Selections,
    ) -> Result<core::Request, Problem> {
        if !self.valid() {
            return Err(Problem::invalid());
        }
        Ok(match self {
            Self::Inspect(first) => core::Request::Inspect(selection.oid(first)?),
            Self::Start {
                first,
                head,
                onto,
                steps,
            } => {
                if basis.board.head.as_deref() != Some(head.as_str()) {
                    return Err(Problem::stale());
                }
                core::Request::Start(core::Plan {
                    first: selection.oid(first)?,
                    head: head.to_string(),
                    onto: onto.as_ref().map(|oid| selection.oid(oid)).transpose()?,
                    // Rows may span history pages. The Git adapter reconstructs
                    // the exact range and requires a permutation of its IDs.
                    steps: steps
                        .iter()
                        .map(|s| core::Step {
                            oid: s.oid.to_string(),
                            action: s.action,
                            message: s.message.to_string(),
                        })
                        .collect(),
                })
            }
        })
    }
}

impl From<&core::Details> for Details {
    fn from(value: &core::Details) -> Self {
        Self {
            base: value.base.as_ref().map(Oid::cut),
            commits: WireVec::cut(
                value
                    .commits
                    .iter()
                    .map(|row| Commit {
                        oid: Oid::cut(&row.oid),
                        parents: WireVec::cut(row.parents.iter().map(Oid::cut).collect()),
                        message: Message::cut(&row.message),
                    })
                    .collect(),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_bounded_messages_and_full_ids_are_accepted() {
        let oid = Oid::cut("d".repeat(64));
        let draft = |message| Request::Start {
            first: oid.clone(),
            head: oid.clone(),
            onto: None,
            steps: [Step {
                oid: oid.clone(),
                action: Action::Reword,
                message: Message::cut(message),
            }]
            .into(),
        };
        assert!(!Request::Inspect(Oid::cut("--help")).valid());
        assert!(!draft("  ").valid());
        assert!(!draft("a\0b").valid());
        assert!(Message::try_new("a".repeat(MESSAGE_BYTES + 1)).is_err());
        let request = draft("private contents");
        assert!(request.valid());
        assert!(!format!("{request:?}").contains("private contents"));
    }
}
