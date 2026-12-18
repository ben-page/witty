//! Bounded, ticket-scoped conflict resolution and sequencer controls.
//! The `tests` module covers stale paths, expired tickets and wire limits.

use crate::review::{Oid, PathKey, Selections};
use crate::{WireText, WireVec};
use serde::{Deserialize, Serialize};
use std::fmt;
use witty_core::git::integration as domain;
use witty_core::git::write::{Basis, Problem};

pub use domain::{Action, Kind, MAX_RESULT, MAX_SEQUENCE, Mode, Side};

#[derive(Serialize, Deserialize)]
#[serde(remote = "Kind")]
enum WireKind {
    Merge,
    Rebase,
    CherryPick,
    Revert,
    Squash,
    Stash,
    Unmerged,
    Unsupported,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Action")]
enum WireAction {
    Continue,
    Skip,
    Abort,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Mode")]
enum WireMode {
    Merge,
    FastForward,
    Squash,
    Rebase,
    CherryPick,
    Revert,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Side")]
enum WireSide {
    Current,
    Incoming,
}

/// The public part of this worktree's sequencer state.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ongoing {
    /// Which commands are available.
    #[serde(with = "WireKind")]
    pub kind: Kind,
    /// Incoming commit or stash ID, where known.
    pub target: Option<Oid>,
    /// Rebase position and total.
    pub progress: Option<(u32, u32)>,
    /// Entries in the pending cherry-pick or revert sequence.
    pub remaining: Option<u32>,
    /// Whether any unmerged paths remain.
    pub unresolved: bool,
}

impl From<&domain::Ongoing> for Ongoing {
    fn from(value: &domain::Ongoing) -> Self {
        Self {
            kind: value.kind,
            target: value.target.as_ref().map(Oid::cut),
            progress: value.progress,
            remaining: value.remaining,
            unresolved: value.unresolved,
        }
    }
}

impl Ongoing {
    /// Short progress indicator for the status bar.
    #[must_use]
    pub fn label(&self) -> String {
        let name = match self.kind {
            Kind::Merge => "Merge",
            Kind::Rebase => "Rebase",
            Kind::CherryPick => "Cherry-pick",
            Kind::Revert => "Revert",
            Kind::Squash => "Squash merge",
            Kind::Stash => "Stash conflicts",
            Kind::Unmerged => "Unmerged files",
            Kind::Unsupported => "Git operation · inspect in terminal",
        };
        if let Some((step, total)) = self.progress {
            format!("{name} · {step}/{total}")
        } else if let Some(left) = self.remaining {
            format!("{name} · {left} remaining")
        } else {
            name.to_owned()
        }
    }

    /// Whether a transition applies to the displayed operation.
    #[must_use]
    pub fn permits(&self, action: Action) -> bool {
        domain::Ongoing {
            kind: self.kind,
            unresolved: self.unresolved,
            ..domain::Ongoing::default()
        }
        .permits(action)
    }
}

/// Text passed only to the editor and the named write operation.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft(pub WireText<MAX_RESULT>);

impl fmt::Debug for Draft {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Draft(..)")
    }
}

/// One resolver action. Marking a result always takes a separate request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Resolution {
    /// Save a manual working result.
    Save(Draft),
    /// Take an entire side including its file mode or deletion.
    Take(#[serde(with = "WireSide")] Side),
    /// Add the reviewed working file or deletion to the index.
    Mark,
    /// Mark a submodule pointer without changing that checkout.
    MarkLink(#[serde(with = "WireSide")] Side),
    /// Open the configured merge tool in isolation.
    Tool,
}

/// All object and path selections refer to a server publication.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    /// Open a conflicted status row.
    Open(PathKey),
    /// Re-read the exact path after a save or external edit.
    Reload(u64),
    /// Start an integration using one or more immutable commits.
    Start {
        /// Integration command family.
        #[serde(with = "WireMode")]
        mode: Mode,
        /// Commit selections in the requested order.
        targets: WireVec<Oid, MAX_SEQUENCE>,
        /// Parent for merge changes.
        mainline: Option<u16>,
    },
    /// Continue, skip or abort the current operation.
    Transition(#[serde(with = "WireAction")] Action),
    /// Edit or mark a single reviewed path.
    Resolve {
        /// Request ID of the latest conflict response.
        ticket: u64,
        /// The selected action and any edited text.
        resolution: Resolution,
    },
}

fn guard(basis: &Basis, ticket: u64) -> Result<&domain::Ticket, Problem> {
    basis
        .ticket
        .as_ref()
        .filter(|(id, _)| *id == ticket)
        .map(|(_, data)| data.as_ref())
        .ok_or_else(Problem::stale)
}

impl Request {
    /// Resolve only published commits, current conflict rows and this tab's active ticket.
    ///
    /// # Errors
    /// Rejects stale, incomplete and unsupported selections.
    pub fn resolve(
        &self,
        basis: &Basis,
        selections: &impl Selections,
    ) -> Result<domain::Request, Problem> {
        Ok(match self {
            Self::Open(key) => {
                let (row, original) = key.status_row();
                if original || key.request != basis.generation {
                    return Err(Problem::stale());
                }
                let path = selections.path(*key)?;
                if !basis
                    .board
                    .files
                    .get(row)
                    .is_some_and(|file| file.conflict && file.path == path)
                {
                    return Err(Problem::stale());
                }
                domain::Request::Open(path)
            }
            Self::Reload(ticket) => domain::Request::Open(guard(basis, *ticket)?.path.clone()),
            Self::Start {
                mode,
                targets,
                mainline,
            } => {
                let start = domain::Start {
                    mode: *mode,
                    targets: targets
                        .iter()
                        .map(|id| selections.oid(id))
                        .collect::<Result<_, _>>()?,
                    mainline: *mainline,
                };
                if !start.valid() {
                    return Err(Problem::invalid());
                }
                domain::Request::Start(start)
            }
            Self::Transition(action) => {
                if !basis
                    .board
                    .ongoing
                    .as_ref()
                    .is_some_and(|state| state.permits(*action))
                {
                    return Err(Problem::stale());
                }
                domain::Request::Transition(*action)
            }
            Self::Resolve { ticket, resolution } => {
                let ticket = guard(basis, *ticket)?;
                let action = match resolution {
                    Resolution::Save(text) => domain::Resolution::Save(text.0.to_string()),
                    Resolution::Take(side) => domain::Resolution::Take(*side),
                    Resolution::Mark => domain::Resolution::Mark,
                    Resolution::MarkLink(side) => domain::Resolution::MarkLink(*side),
                    Resolution::Tool => domain::Resolution::Tool,
                };
                domain::Request::Resolve(Box::new(ticket.clone()), action)
            }
        })
    }
}

/// A single pane, never a partial result that could overwrite a full file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Body {
    /// Complete UTF-8 content.
    Text(Draft),
    /// Not editable as UTF-8.
    Binary,
    /// Larger than the text limit.
    Large,
    /// A submodule commit.
    Gitlink,
    /// A link, never followed.
    Symlink,
    /// No working file.
    Deleted,
}

impl From<&domain::Body> for Body {
    fn from(body: &domain::Body) -> Self {
        match body {
            domain::Body::Text(text) => {
                WireText::try_new(text).map_or(Self::Large, |t| Self::Text(Draft(t)))
            }
            domain::Body::Binary => Self::Binary,
            domain::Body::Large => Self::Large,
            domain::Body::Gitlink => Self::Gitlink,
            domain::Body::Symlink => Self::Symlink,
            domain::Body::Deleted => Self::Deleted,
        }
    }
}

/// One stage of an unmerged index entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    /// Blob or submodule object.
    pub oid: Oid,
    /// File mode.
    pub mode: u32,
    /// Text or type indication.
    pub body: Body,
}

/// Three-way view with safe path label and no authority to name other paths.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Details {
    /// Display-only, uniquely escaped path.
    pub label: WireText<16384>,
    /// Current commit.
    pub head: Option<Oid>,
    /// Operation for source labels.
    pub ongoing: Ongoing,
    /// Base, current and incoming.
    pub stages: [Option<Source>; 3],
    /// Working result at the last successful read.
    pub working: Body,
}

impl From<&domain::Details> for Details {
    fn from(value: &domain::Details) -> Self {
        Self {
            label: crate::convert::git::display(&value.guard.path),
            head: value.head.as_ref().map(Oid::cut),
            ongoing: Ongoing::from(&value.ongoing),
            stages: value.stages.each_ref().map(|stage| {
                stage.as_ref().map(|source| Source {
                    oid: Oid::cut(&source.oid),
                    mode: source.mode,
                    body: Body::from(&source.body),
                })
            }),
            working: Body::from(&value.working),
        }
    }
}

#[cfg(test)]
mod tests;
