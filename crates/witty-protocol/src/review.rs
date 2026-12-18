//! Bounded navigation between published Git objects. Paths never round-trip through a label.

pub mod explore;
pub mod history;

use crate::WireText;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use witty_core::git::{self, Failure};

/// A full SHA-1 or SHA-256 identity that a server reply authorized.
pub type Oid = WireText<64>;

/// Exact bytes are retained on the server for a bounded number of replies.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PathKey {
    /// The publishing request in this attached window.
    pub request: u64,
    /// Zero-based path in that reply's private list.
    pub index: u32,
}

impl PathKey {
    const ORIGINAL: u32 = 1 << 31;

    /// Each status row may represent both sides of a rename.
    #[must_use]
    pub fn status(request: u64, row: u32, original: bool) -> Self {
        Self {
            request,
            index: if original { row | Self::ORIGINAL } else { row },
        }
    }

    /// Decode a status row only after checking the publishing generation.
    #[must_use]
    pub fn status_row(self) -> (usize, bool) {
        (
            (self.index & !Self::ORIGINAL) as usize,
            self.index & Self::ORIGINAL != 0,
        )
    }
}

/// A selectable, safely displayed path. The server never interprets the label.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NamedPath {
    /// Row handle.
    pub key: PathKey,
    /// Escaped path for display.
    pub label: WireText<16384>,
}

/// The two revisions of a comparison. The first parent is implicit for a single commit.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comparison {
    /// Older revision.
    pub from: Option<Oid>,
    /// Newer revision.
    pub to: Oid,
    /// Start from the commits' merge base.
    pub merge_base: bool,
}

impl Comparison {
    /// Select one commit.
    #[must_use]
    pub fn commit(oid: Oid) -> Self {
        Self {
            to: oid,
            ..Self::default()
        }
    }

    /// Resolve both sides under the same snapshot.
    ///
    /// # Errors
    /// Returns an invalid selection if either side has expired or the comparison is incomplete.
    pub fn resolve(&self, a: &impl Selections) -> Result<git::Comparison, Failure> {
        if self.merge_base && self.from.is_none() {
            return Err(Failure::Invalid);
        }
        Ok(git::Comparison {
            from: self.from.as_ref().map(|id| a.oid(id)).transpose()?,
            to: a.oid(&self.to)?,
            merge_base: self.merge_base,
        })
    }
}

/// Only server-issued IDs and row handles in this generation may be selected.
pub trait Selections {
    /// Resolve a commit known to this tab.
    ///
    /// # Errors
    /// Reject unlisted and expired selections.
    fn oid(&self, id: &Oid) -> Result<String, Failure>;
    /// Resolve one exact relative path.
    ///
    /// # Errors
    /// Reject unlisted and expired selections.
    fn path(&self, key: PathKey) -> Result<Vec<u8>, Failure>;
}

/// Private reverse mapping produced alongside a reply. It never crosses the wire.
pub struct Publication {
    request: u64,
    oids: HashSet<String>,
    paths: Vec<Vec<u8>>,
}

impl Publication {
    /// Begin an empty mapping for this reply.
    #[must_use]
    pub fn new(request: u64) -> Self {
        Self {
            request,
            oids: HashSet::new(),
            paths: Vec::new(),
        }
    }

    /// Advertise an object ID and remember it for a subsequent read.
    pub fn oid(&mut self, oid: &str) -> Oid {
        self.oids.insert(oid.to_owned());
        WireText::cut(oid)
    }

    /// Expose an escaped display label and a handle scoped to this reply.
    pub fn path(&mut self, bytes: &[u8]) -> NamedPath {
        let index = u32::try_from(self.paths.len()).unwrap_or(u32::MAX);
        self.paths.push(bytes.to_vec());
        NamedPath {
            key: PathKey {
                request: self.request,
                index,
            },
            label: crate::convert::git::display(bytes),
        }
    }

    /// Is this one of the exact commits returned to the window?
    #[must_use]
    pub fn contains(&self, id: &str) -> bool {
        self.oids.contains(id)
    }

    /// Recover an exact path only in this mapping.
    #[must_use]
    pub fn lookup(&self, key: PathKey) -> Option<&[u8]> {
        if self.request != key.request {
            return None;
        }
        self.paths.get(key.index as usize).map(Vec::as_slice)
    }

    /// Cost of the retained selector data, including a conservative allowance per item.
    #[must_use]
    pub fn cost(&self) -> usize {
        self.paths.iter().map(|p| p.len() + 32).sum::<usize>() + self.oids.len() * 128
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opaque_paths_belong_to_one_publication() {
        let mut p = Publication::new(37);
        let first = p.path(b"\xfffile");
        let second = p.path(b"\\xfffile");
        assert_ne!(first.label, second.label);
        assert_eq!(p.lookup(first.key), Some(b"\xfffile".as_slice()));
        assert_eq!(p.lookup(second.key), Some(b"\\xfffile".as_slice()));
        assert!(
            p.lookup(PathKey {
                request: 38,
                index: 0
            })
            .is_none()
        );
        assert!(
            p.lookup(PathKey {
                request: 37,
                index: 3
            })
            .is_none()
        );
        let oid = p.oid(&"b".repeat(40));
        assert!(p.contains(&oid));
        assert!(!p.contains("HEAD"));
    }
}

/// Diff controls chosen by the user. Expanded previews have a fixed upper bound.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Options {
    /// Context lines to include.
    pub context: u16,
    /// Ignore whitespace when comparing lines.
    pub ignore_space: bool,
    /// Explicitly allow the larger preview limit.
    pub expanded: bool,
}

impl Default for Options {
    fn default() -> Self {
        git::DiffOptions::default().into()
    }
}

impl From<git::DiffOptions> for Options {
    fn from(o: git::DiffOptions) -> Self {
        Self {
            context: o.context,
            ignore_space: o.ignore_space,
            expanded: o.expanded,
        }
    }
}

impl From<Options> for git::DiffOptions {
    fn from(o: Options) -> Self {
        Self {
            context: o.context,
            ignore_space: o.ignore_space,
            expanded: o.expanded,
        }
    }
}

/// A complete or path-limited comparison of published revisions.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Patch {
    /// Which revisions to compare.
    pub range: Comparison,
    /// Restrict a comparison to this path.
    pub path: Option<PathKey>,
    /// Source of a rename or copy, when present.
    pub original: Option<PathKey>,
    /// How to produce the patch.
    pub options: Options,
}
