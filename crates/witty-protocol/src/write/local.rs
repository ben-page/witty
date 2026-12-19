//! Local tools use published commit and path handles. Settings and drafts remain private.
use crate::{
    WirePath, WireText, WireVec,
    review::{Oid, PathKey, Selections},
};
use serde::{Deserialize, Serialize};
use witty_core::git::{
    MAX_FILES, local as core,
    write::{Basis, Problem},
};
/// One bounded UTF-8 document.
pub type Text = WireText<{ core::MAX_TEXT }>;

/// Repository preferences or a tracked root file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Document {
    /// Witty state, independent of tracked files.
    Settings,
    /// Root .gitignore.
    Ignore,
    /// Root .gitattributes.
    Attributes,
}
/// Selection from a published review.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Target {
    /// Worktree root.
    Repository,
    /// Published commit.
    Commit(Oid),
    /// Working copy row.
    Working {
        /// Snapshot index.
        row: u32,
        /// HEAD to index.
        staged: bool,
    },
    /// Compared historical file.
    History {
        /// Published comparison.
        range: crate::review::Comparison,
        /// Target path bytes.
        path: PathKey,
        /// Old name for a rename.
        original: Option<PathKey>,
    },
}
/// Pattern proposed for the root ignore file.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ignore {
    /// Anchored paths.
    Paths,
    /// Immediate parent directories.
    Folders,
    /// Matching file extensions anywhere in the tree.
    Extensions,
}

/// A local lookup or reviewed change.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    /// Open an editor.
    Read(Document),
    /// Compare and replace the exact previous contents.
    Save {
        /// Fixed destination.
        doc: Document,
        /// None if missing.
        before: Option<Text>,
        /// Proposed text.
        after: Text,
    },
    /// Run one saved definition.
    Run {
        /// Exact definition list to recheck.
        settings: Text,
        /// Index in tools.
        index: u32,
        /// Argument source.
        target: Target,
    },
    /// Read both image sides.
    Images(Target),
    /// Create a ZIP snapshot.
    Archive {
        /// Published revision.
        commit: Oid,
        /// New absolute file.
        path: WirePath,
    },
    /// Propose editable rules for selected files.
    Ignore {
        /// Status rows.
        rows: WireVec<u32, MAX_FILES>,
        /// Pattern scope.
        kind: Ignore,
    },
    /// Resolve a status row's containing directory.
    Folder(u32),
}
/// Decoded preview plus original dimensions.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Image {
    /// Original pixel dimensions.
    pub size: [u32; 2],
    /// Thumbnail pixel dimensions.
    pub thumb: [u32; 2],
    /// Unmultiplied RGBA.
    pub rgba: WireVec<u8, { core::PIXELS }>,
}
/// Read-only results.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Details {
    /// Exact contents or absent.
    Document(Document, Option<Text>),
    /// Before and after.
    Images([Option<Image>; 2]),
    /// Root ignore contents and proposed text.
    Ignore(Option<Text>, Text),
    /// Checked worktree directory.
    Folder(Option<WirePath>),
}
impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Private local action")
    }
}
impl std::fmt::Debug for Details {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Private local result")
    }
}
impl From<Document> for core::Document {
    fn from(doc: Document) -> Self {
        match doc {
            Document::Settings => Self::Settings,
            Document::Ignore => Self::Ignore,
            Document::Attributes => Self::Attributes,
        }
    }
}
impl From<core::Document> for Document {
    fn from(doc: core::Document) -> Self {
        match doc {
            core::Document::Settings => Self::Settings,
            core::Document::Ignore => Self::Ignore,
            core::Document::Attributes => Self::Attributes,
        }
    }
}
impl Target {
    fn resolve(&self, basis: &Basis, sel: &impl Selections) -> Result<core::Target, Problem> {
        use core::Target as T;
        Ok(match self {
            Self::Repository => T::Repository,
            Self::Commit(oid) => T::Commit(sel.oid(oid)?),
            Self::Working { row, staged } => {
                basis
                    .board
                    .files
                    .get(*row as usize)
                    .ok_or_else(Problem::stale)?;
                T::Working {
                    row: *row,
                    staged: *staged,
                }
            }
            Self::History {
                range,
                path,
                original,
            } => T::History {
                range: range.resolve(sel)?,
                path: sel.path(*path)?,
                original: original.map(|p| sel.path(p)).transpose()?,
            },
        })
    }
}
fn ordered(rows: &[u32]) -> bool {
    !rows.is_empty() && rows.windows(2).all(|p| p[0] < p[1])
}
impl Request {
    pub(crate) fn valid(&self) -> bool {
        match self {
            Self::Save { after, before, .. } => {
                !after.contains('\0') && !before.as_ref().is_some_and(|t| t.contains('\0'))
            }
            Self::Run {
                settings, index, ..
            } => *index < 32 && !settings.contains('\0'),
            Self::Ignore { rows, .. } => ordered(rows),
            Self::Archive { path, .. } => witty_core::git::valid_folder(path),
            Self::Images(target) => {
                matches!(target, Target::Working { .. } | Target::History { .. })
            }
            Self::Read(_) | Self::Folder(_) => true,
        }
    }
    pub(crate) fn resolve(
        &self,
        basis: &Basis,
        sel: &impl Selections,
    ) -> Result<core::Request, Problem> {
        use core::Request as R;
        if !self.valid() {
            return Err(Problem::invalid());
        }
        Ok(match self {
            Self::Ignore { kind, rows } => R::Ignore {
                rows: rows.to_vec(),
                kind: match kind {
                    Ignore::Paths => core::Ignore::Paths,
                    Ignore::Folders => core::Ignore::Folders,
                    Ignore::Extensions => core::Ignore::Extensions,
                },
            },
            Self::Folder(row) => R::Folder(*row),
            Self::Read(doc) => R::Read((*doc).into()),
            Self::Save { doc, before, after } => R::Save {
                doc: (*doc).into(),
                before: before.as_ref().map(ToString::to_string),
                after: after.to_string(),
            },
            Self::Images(t) => R::Images(t.resolve(basis, sel)?),
            Self::Run {
                settings,
                index,
                target,
            } => R::Run {
                settings: settings.to_string(),
                index: *index,
                target: target.resolve(basis, sel)?,
            },
            Self::Archive { commit, path } => R::Archive {
                commit: sel.oid(commit)?,
                path: path.to_string(),
            },
        })
    }
}
impl From<&core::Details> for Details {
    fn from(d: &core::Details) -> Self {
        match d {
            core::Details::Folder(path) => Self::Folder(WirePath::new(path.as_str())),
            core::Details::Ignore(before, after) => {
                Self::Ignore(before.as_deref().map(Text::cut), Text::cut(after))
            }
            core::Details::Document(doc, text) => {
                Self::Document((*doc).into(), text.as_deref().map(Text::cut))
            }
            core::Details::Images(pair) => Self::Images(pair.each_ref().map(|side| {
                side.as_ref().map(|im| Image {
                    size: im.size,
                    thumb: im.thumb,
                    rgba: WireVec::cut(im.rgba.clone()),
                })
            })),
        }
    }
}
