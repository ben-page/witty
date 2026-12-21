//! Directory, changed path and annotated file views. Only handles return from a window.

use serde::{Deserialize, Serialize};
use witty_core::git::{Failure, MAX_FILES, explore as domain};

use super::{Comparison, NamedPath, Oid, PathKey, Selections};
use crate::{WireText, WireVec};
use domain::{MAX_LINE, PAGE_LINES, TreeSort};

#[derive(Serialize, Deserialize)]
#[serde(remote = "TreeSort")]
struct TreeSortDto {
    ignore_case: bool,
    folders_first: bool,
    reverse: bool,
}

/// Select historical content from an approved tab.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    /// Browse one level of a committed tree.
    Tree {
        /// Published commit ID.
        at: Oid,
        /// None for the root.
        folder: Option<PathKey>,
        /// Zero-based directory page.
        page: u16,
        /// Order applied before selecting this page.
        #[serde(with = "TreeSortDto")]
        sort: TreeSort,
    },
    /// Changed paths between the selected revisions.
    Files {
        /// Revisions and comparison rule.
        range: Comparison,
        /// Zero-based page of changed paths.
        page: u16,
    },
    /// Display a file at a commit.
    Content {
        /// Published commit ID.
        at: Oid,
        /// Published path.
        path: PathKey,
        /// Annotate each source line.
        blame: bool,
        /// One-based line to reveal.
        line: u32,
        /// Use the enlarged byte budget.
        expanded: bool,
    },
    /// Open blame before a change, using both versions to map the line.
    Parent {
        /// Parent commit.
        at: Oid,
        /// Name in the parent.
        path: PathKey,
        /// Introducing commit.
        source: Oid,
        /// Name at introduction.
        source_path: PathKey,
        /// One-based line at introduction.
        line: u32,
        /// Use the larger byte budget.
        expanded: bool,
    },
}

impl Request {
    /// Browse a folder or the root of a commit.
    #[must_use]
    pub fn tree(at: Oid, folder: Option<NamedPath>) -> Self {
        Self::Tree {
            at,
            folder: folder.map(|p| p.key),
            page: 0,
            sort: TreeSort::default(),
        }
    }

    /// Inspect the changed paths in a comparison.
    #[must_use]
    pub fn files(range: Comparison) -> Self {
        Self::Files { range, page: 0 }
    }

    /// Open a file with line attribution.
    #[must_use]
    pub fn blame(at: Oid, path: &NamedPath) -> Self {
        Self::Content {
            at,
            path: path.key,
            blame: true,
            line: 1,
            expanded: false,
        }
    }

    /// Open a file at the given commit.
    #[must_use]
    pub fn blob(at: Oid, path: &NamedPath) -> Self {
        Self::Content {
            at,
            path: path.key,
            blame: false,
            line: 1,
            expanded: false,
        }
    }

    /// Commit to highlight in history.
    #[must_use]
    pub fn focus_oid(&self) -> &Oid {
        match self {
            Self::Tree { at, .. } | Self::Content { at, .. } | Self::Parent { at, .. } => at,
            Self::Files { range, .. } => &range.to,
        }
    }

    /// Resolve all IDs and path handles within one attachment.
    ///
    /// # Errors
    /// Refuses expired or unknown selections.
    pub fn resolve(&self, a: &impl Selections) -> Result<domain::Request, Failure> {
        Ok(match self {
            Self::Tree {
                at,
                folder,
                page,
                sort,
            } => domain::Request::Tree {
                sort: *sort,
                page: *page,
                at: a.oid(at)?,
                folder: folder.map(|key| a.path(key)).transpose()?,
            },
            Self::Files { range, page } => domain::Request::Files {
                range: range.resolve(a)?,
                page: *page,
            },
            Self::Parent {
                at,
                path,
                source,
                source_path,
                line,
                expanded,
            } => domain::Request::Parent {
                previous: domain::Version {
                    at: a.oid(at)?,
                    path: a.path(*path)?,
                },
                source: domain::Version {
                    at: a.oid(source)?,
                    path: a.path(*source_path)?,
                },
                line: *line,
                expanded: *expanded,
            },
            Self::Content {
                at,
                path,
                blame,
                line,
                expanded,
            } => domain::Request::Content(domain::ContentRequest {
                at: a.oid(at)?,
                path: a.path(*path)?,
                blame: *blame,
                line: *line,
                expanded: *expanded,
            }),
        })
    }
}

/// Reply to a historical file read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Page {
    /// Directory listing.
    Tree(Tree),
    /// Changes relative to the displayed base.
    Files(Files),
    /// File content or binary summary.
    Content(Content),
}

/// One level of a commit's tree.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tree {
    /// Commit being browsed.
    pub at: Oid,
    /// None for the root.
    pub folder: Option<NamedPath>,
    /// Name for Up. None to return to the root.
    pub parent: Option<NamedPath>,
    /// Immediate children.
    pub entries: WireVec<Entry, MAX_FILES>,
    /// Zero-based page within this listing.
    pub page: u16,
    /// Another page is available within the Git output limit.
    pub more: bool,
    /// Some children could not be included.
    pub incomplete: bool,
    /// Order used to select this page.
    #[serde(with = "TreeSortDto")]
    pub sort: TreeSort,
}

/// One tree entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Repository-relative path.
    pub path: NamedPath,
    /// Git mode including object kind.
    pub mode: u32,
    /// Display-only ID of the blob, directory or submodule commit.
    pub oid: Oid,
    /// Bytes for blobs.
    pub size: Option<u64>,
}

/// A list of changes including its actual comparison base.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Files {
    /// Original selection.
    pub range: Comparison,
    /// Resolved base. None for the empty tree.
    pub base: Option<Oid>,
    /// Changes selected by this comparison.
    pub changes: WireVec<Change, MAX_FILES>,
    /// Zero-based page within this listing.
    pub page: u16,
    /// Another page is available within the Git output limit.
    pub more: bool,
    /// Some changes could not be included.
    pub incomplete: bool,
}

/// A changed path, including the old name for renames and copies.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    /// Git change letter.
    pub status: u8,
    /// Original mode or zero.
    pub before: u32,
    /// New mode or zero.
    pub after: u32,
    /// Destination, or original name for a deletion.
    pub path: NamedPath,
    /// Source of a rename or copy.
    pub original: Option<NamedPath>,
}

/// File content classification.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Format {
    /// Display text.
    Text,
    /// Binary file.
    Binary,
    /// Recognized image signature.
    Image,
}

/// How the initial line was selected in a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Anchor {
    /// Direct line selection.
    Requested,
    /// Git matched this line across revisions.
    Matched,
    /// Nearest position in the parent of an insertion or replacement.
    Nearest,
    /// The comparison exceeded its byte budget.
    Limited,
}

/// One window into the selected file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Content {
    /// Selected revision.
    pub at: Oid,
    /// Name at the selected revision.
    pub path: NamedPath,
    /// Attribution requested.
    pub blame: bool,
    /// One-based line to reveal.
    pub line: u32,
    /// Enlarged read budget.
    pub expanded: bool,
    /// Git mode.
    pub mode: u32,
    /// Full size in bytes.
    pub size: u64,
    /// Content classification.
    pub format: Format,
    /// First one-based line in this page.
    pub first: u32,
    /// Available lines across pages.
    pub total: u32,
    /// Lines in file order.
    pub lines: WireVec<Line, PAGE_LINES>,
    /// Some content or attribution was omitted.
    pub incomplete: bool,
    /// Accuracy of the starting line.
    pub anchor: Anchor,
}

/// File text with optional blame metadata.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    /// Display text.
    pub text: WireText<MAX_LINE>,
    /// Attribution if requested and available.
    pub origin: Option<Box<Origin>>,
}

/// Provenance for one line, accounting for changes in file name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    /// Introducing commit.
    pub at: Oid,
    /// Name at that commit.
    pub path: NamedPath,
    /// One-based line at that commit.
    pub line: u32,
    /// Author's display name.
    pub author: WireText<256>,
    /// Commit subject.
    pub summary: WireText<1024>,
    /// Parent supplied by blame, absent for a boundary or new file.
    pub previous: Option<Previous>,
}

/// The file immediately before a change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Previous {
    /// Parent commit.
    pub at: Oid,
    /// File name at the parent.
    pub path: NamedPath,
}

impl Page {
    /// Commit to highlight in history.
    #[must_use]
    pub fn focus_oid(&self) -> &Oid {
        match self {
            Self::Tree(t) => &t.at,
            Self::Files(f) => &f.range.to,
            Self::Content(c) => &c.at,
        }
    }
}

mod publish;
#[cfg(test)]
mod tests;
