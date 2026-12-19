//! Bounded recovery requests. Published commits resolve through the tab, while
//! reflog picks are matched to a fresh list by the worker. The `tests` cover caps.

use super::manage::{Message, Name};
use crate::{
    WirePath, WireText, WireVec,
    review::{Oid, Selections},
};
use serde::{Deserialize, Serialize};
use std::fmt;
use witty_core::git::{
    manage::valid_name,
    recovery as core,
    stage::valid_text,
    valid_folder,
    write::{Basis, Problem},
};
#[cfg(test)]
mod tests;

/// Which local state to replace.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Mode {
    /// Move HEAD only.
    Soft,
    /// Reset the index too.
    #[default]
    Mixed,
    /// Reset both index and tracked working files.
    Hard,
}

/// How to advance the current bisect.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Source {
    /// Tracked changes relative to the index.
    #[default]
    Working,
    /// Staged changes relative to HEAD.
    Staged,
    /// One root or single-parent commit.
    Commit(Oid),
    /// Exact status rows from one pane.
    Files {
        /// Index relative to HEAD or worktree relative to index.
        staged: bool,
        /// Increasing status row numbers.
        rows: WireVec<u32, { witty_core::git::MAX_FILES }>,
    },
    /// Directed comparison of two published revisions.
    Range(crate::review::Comparison),
}

/// Operations scoped to a checked checkout and one snapshot.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    /// Prepare a reset to a published commit.
    Reset {
        /// Exact target commit.
        at: Oid,
        /// Local files to update.
        mode: Mode,
    },
    /// List changes in HEAD.
    InspectSplit,
    /// Replace HEAD with two commits preserving the original final tree.
    Split {
        /// Rows contributing to the first commit.
        rows: WireVec<u32, { core::SPLIT_PATHS }>,
        /// Message for the first commit.
        first: Message,
        /// Message for the second commit.
        second: Message,
    },
    /// Export a reviewed patch into a new file.
    Export {
        /// Changes to include.
        source: Source,
        /// New absolute file name.
        path: WirePath,
    },
    /// Apply a checked patch to working files and index.
    Import {
        /// Existing absolute file name.
        path: WirePath,
    },
    /// List saved tips and recent reflog entries.
    Log,
    /// Look for commits no longer reachable from any ref.
    Lost,
    /// Create a branch at an exact recovery candidate.
    Recover {
        /// Full candidate ID, checked against the current recovery list.
        at: Oid,
        /// New branch name.
        name: Name,
    },
    /// Inspect the current bisect.
    Status,
    /// Begin a search between two published commits.
    Start {
        /// Known good commit.
        good: Oid,
        /// Known bad commit.
        bad: Oid,
    },
    /// Advance or end the search.
    Bisect(Mark),
}

/// A reflog entry, saved tip or unreachable commit.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Full object identity.
    pub oid: Oid,
    /// Source and subject, without raw reflog messages.
    pub label: WireText<1024>,
}

/// Bounded results of recovery lookups.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Details {
    /// Files in the single-parent commit at HEAD.
    Split {
        /// Display labels in stable raw diff order.
        paths: WireVec<WireText<16384>, { core::SPLIT_PATHS }>,
        /// Original commit subject.
        subject: Message,
    },
    /// Candidate commits to recover.
    Log(WireVec<Entry, { core::CANDIDATES }>),
    /// Current bisect, including progress after reopening a checkout.
    Bisect {
        /// Whether a search is active.
        active: bool,
        /// Whether the search has concluded.
        done: bool,
        /// Current revision, progress and any final result.
        text: WireText<196_608>,
    },
}

impl fmt::Debug for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Recovery request")
    }
}
impl fmt::Debug for Details {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Recovery details")
    }
}

impl Request {
    pub(crate) fn valid(&self) -> bool {
        let oid = |at: &Oid| {
            matches!(at.len(), 40 | 64) && at.as_bytes().iter().all(u8::is_ascii_hexdigit)
        };
        match self {
            Self::Recover { at, name } => oid(at) && valid_name(name),
            Self::Reset { at, .. } => oid(at),
            Self::Start { good, bad } => oid(good) && oid(bad) && good != bad,
            Self::Export { source, path } => {
                valid_folder(path)
                    && match source {
                        Source::Commit(at) => oid(at),
                        Source::Range(c) => oid(&c.to) && c.from.as_ref().is_some_and(oid),
                        Source::Files { rows, .. } => {
                            !rows.is_empty() && rows.windows(2).all(|p| p[0] < p[1])
                        }
                        Source::Working | Source::Staged => true,
                    }
            }
            Self::Import { path } => valid_folder(path),
            Self::Split {
                rows,
                first,
                second,
            } => !rows.is_empty() && valid_text(first) && valid_text(second),
            Self::InspectSplit | Self::Log | Self::Lost | Self::Status | Self::Bisect(_) => true,
        }
    }

    pub(crate) fn resolve(&self, _: &Basis, s: &impl Selections) -> Result<core::Request, Problem> {
        use core::Request as R;
        if !self.valid() {
            return Err(Problem::invalid());
        }
        Ok(match self {
            Self::Reset { at, mode } => R::Reset {
                at: s.oid(at)?,
                mode: match mode {
                    Mode::Soft => core::Mode::Soft,
                    Mode::Mixed => core::Mode::Mixed,
                    Mode::Hard => core::Mode::Hard,
                },
            },
            Self::InspectSplit => R::InspectSplit,
            Self::Split {
                rows,
                first,
                second,
            } => R::Split {
                rows: rows.to_vec(),
                first: first.to_string(),
                second: second.to_string(),
            },
            Self::Export { source, path } => R::Export {
                source: match source {
                    Source::Files { rows, staged } => core::Source::Files {
                        rows: rows.to_vec(),
                        staged: *staged,
                    },
                    Source::Range(c) => core::Source::Range(c.resolve(s)?),
                    Source::Working => core::Source::Working,
                    Source::Staged => core::Source::Staged,
                    Source::Commit(at) => core::Source::Commit(s.oid(at)?),
                },
                path: path.to_string(),
            },
            Self::Import { path } => R::Import {
                path: path.to_string(),
            },
            Self::Log => R::Log,
            Self::Lost => R::Lost,
            Self::Recover { at, name } => R::Recover {
                at: s.oid(at)?,
                name: name.to_string(),
            },
            Self::Status => R::Status,
            Self::Start { good, bad } => R::Start {
                good: s.oid(good)?,
                bad: s.oid(bad)?,
            },
            Self::Bisect(mark) => R::Bisect(match mark {
                Mark::Good => core::Mark::Good,
                Mark::Bad => core::Mark::Bad,
                Mark::Skip => core::Mark::Skip,
                Mark::Reset => core::Mark::Reset,
            }),
        })
    }
}

impl From<&core::Details> for Details {
    fn from(details: &core::Details) -> Self {
        match details {
            core::Details::Split { paths, subject } => Self::Split {
                paths: WireVec::cut(paths.iter().map(|s| WireText::cut(s.as_str())).collect()),
                subject: Message::cut(subject.as_str()),
            },
            core::Details::Log(entries) => Self::Log(WireVec::cut(
                entries
                    .iter()
                    .map(|e| Entry {
                        oid: Oid::cut(e.oid.as_str()),
                        label: WireText::cut(e.label.as_str()),
                    })
                    .collect(),
            )),
            core::Details::Bisect { active, done, text } => Self::Bisect {
                active: *active,
                done: *done,
                text: WireText::cut(text.as_str()),
            },
        }
    }
}
