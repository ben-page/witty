//! Historical trees and changed paths, plus bounded windows into committed files.

use super::Comparison;

/// Explicitly enlarged byte budget. Larger blobs never go through blame.
pub const MAX_BLOB: usize = 2 * 1024 * 1024;
/// Maximum display bytes in one line.
pub const MAX_LINE: usize = 4096;
/// Number of source lines in one request.
pub const PAGE_LINES: usize = 1024;
/// Directory in a Git tree.
pub const DIRECTORY: u32 = 0o040_000;
/// A symlink, whose blob contains the target spelling.
pub const SYMLINK: u32 = 0o120_000;
/// A commit pointer into another repository.
pub const GITLINK: u32 = 0o160_000;

/// A read against commits and paths selected from an approved repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// One directory level, starting at the root if no folder was selected.
    Tree {
        /// Full commit ID.
        at: String,
        /// Raw repository-relative path.
        folder: Option<Vec<u8>>,
        /// Zero-based directory page.
        page: u16,
    },
    /// Changed files in a commit or between two revisions.
    Files {
        /// Revisions and comparison rule.
        range: Comparison,
        /// Zero-based page of changed paths.
        page: u16,
    },
    /// Part of one committed file, optionally with line attribution.
    Content(ContentRequest),
    /// Follow one attributed line to the file before this change.
    Parent {
        /// File before the change.
        previous: Version,
        /// File at the introducing commit.
        source: Version,
        /// One-based line in the introducing commit.
        line: u32,
        /// Use the larger byte budget.
        expanded: bool,
    },
}

/// Select a line and nearby text in a committed file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentRequest {
    /// Full commit ID.
    pub at: String,
    /// Repository-relative path at this commit.
    pub path: Vec<u8>,
    /// Include author and parent metadata.
    pub blame: bool,
    /// One-based line to reveal, clamped when the file has changed.
    pub line: u32,
    /// Use the larger byte budget.
    pub expanded: bool,
}

impl ContentRequest {
    /// Zero-based range of rows to publish, clamped to the available text.
    #[must_use]
    pub fn window(&self, total: usize) -> std::ops::Range<usize> {
        let target = (self.line.saturating_sub(1) as usize).min(total.saturating_sub(1));
        let start = target / PAGE_LINES * PAGE_LINES;
        start..(start + PAGE_LINES).min(total)
    }
}

/// Answer to one historical read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Page {
    /// Single directory.
    Tree(Tree),
    /// Changed paths.
    Files(Files),
    /// Lines, or information about a binary file.
    Content(Content),
}

/// One level of the committed tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tree {
    /// Full commit ID.
    pub at: String,
    /// None at the root.
    pub folder: Option<Vec<u8>>,
    /// Entries in Git's order.
    pub entries: Vec<Entry>,
    /// Zero-based page within this listing.
    pub page: u16,
    /// Another page is available within the Git output limit.
    pub more: bool,
    /// Some entries were too large or the list was cut.
    pub incomplete: bool,
}

/// A child of the selected folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Exact repository-relative path.
    pub path: Vec<u8>,
    /// Git tree mode, including the object kind.
    pub mode: u32,
    /// Entry object ID. A gitlink belongs to the submodule.
    pub oid: String,
    /// Size in bytes for blobs.
    pub size: Option<u64>,
}

/// Comparison with its resolved base.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Files {
    /// The originally selected commits and comparison rule.
    pub range: Comparison,
    /// Actual older commit, absent when comparing to the empty tree.
    pub base: Option<String>,
    /// Paths changed, including both names of a rename.
    pub changes: Vec<Change>,
    /// Zero-based page within this listing.
    pub page: u16,
    /// Another page is available within the Git output limit.
    pub more: bool,
    /// Some files were too large or the list was cut.
    pub incomplete: bool,
}

/// One changed file in a commit or a range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// Raw Git status letter.
    pub status: u8,
    /// Previous tree mode, zero for additions.
    pub before: u32,
    /// New tree mode, zero for deletions.
    pub after: u32,
    /// Repository-relative path. Deletions retain the old path.
    pub path: Vec<u8>,
    /// Source of a rename or copy.
    pub original: Option<Vec<u8>>,
}

/// What can safely be displayed from this blob.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// Source lines.
    Text,
    /// Opaque bytes.
    Binary,
    /// Recognized image signature. No decoding is attempted.
    Image,
}

/// How the initial line was selected in a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

/// A view of a blob, without applying checkout filters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Content {
    /// Selected revision, path, options and line.
    pub request: ContentRequest,
    /// Git mode, including symlink and executable bits.
    pub mode: u32,
    /// Total blob bytes.
    pub size: u64,
    /// Display kind.
    pub format: Format,
    /// First one-based line in this window.
    pub first: u32,
    /// Lines available within the read budget.
    pub total: u32,
    /// Lines in file order.
    pub lines: Vec<Line>,
    /// Some text or attribution was omitted because of a limit.
    pub incomplete: bool,
    /// Accuracy of the starting line.
    pub anchor: Anchor,
}

/// A single display line without its trailing line ending.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// Display text.
    pub text: String,
    /// Optional blame details.
    pub origin: Option<Box<Origin>>,
}

/// Commit, line and path that introduced a line, accounting for file renames.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Origin {
    /// Introducing commit.
    pub at: String,
    /// Name at that commit.
    pub path: Vec<u8>,
    /// One-based line at that commit.
    pub line: u32,
    /// Author's display name.
    pub author: String,
    /// First line of the commit message.
    pub summary: String,
    /// Previous version supplied by Git. Absent for a new file or boundary.
    pub previous: Option<Version>,
}

/// One historical version of a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    /// Commit identified by blame.
    pub at: String,
    /// Name in that revision.
    pub path: Vec<u8>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requested_line_chooses_a_page_and_stays_in_bounds_after_an_edit() {
        let mut query = ContentRequest {
            at: "a".repeat(40),
            path: b"path".to_vec(),
            blame: true,
            line: 1,
            expanded: false,
        };
        assert_eq!(query.window(0), 0..0);
        assert_eq!(query.window(3000), 0..1024);
        query.line = 1025;
        assert_eq!(query.window(3000), 1024..2048);
        query.line = u32::MAX;
        assert_eq!(query.window(2001), 1024..2001);
        query.line = 0;
        assert_eq!(query.window(9), 0..9);
    }
}
