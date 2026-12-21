//! User-owned settings and explicitly scoped local actions. The `settings` codec
//! is shared by the editor and worker. The `tests` cover round trips and invalid scopes.
mod settings;
#[cfg(test)]
mod tests;
use super::{Comparison, Location};
use crate::StoreError;
pub use settings::{Scope, Settings, Tool};

/// Bytes allowed for an editable document.
pub const MAX_TEXT: usize = 128 * 1024;
/// Maximum thumbnail edge.
pub const EDGE: u32 = 512;
/// Maximum unpacked bytes on either side.
pub const PIXELS: usize = EDGE as usize * EDGE as usize * 4;

/// Repository preferences or a tracked root file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Document {
    /// Witty state, independent of tracked files.
    Settings,
    /// Root .gitignore.
    Ignore,
    /// Root .gitattributes.
    Attributes,
}
/// Selection from a published review.
#[derive(Clone, PartialEq, Eq)]
pub enum Target {
    /// Worktree root.
    Repository,
    /// Published commit.
    Commit(String),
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
        range: Comparison,
        /// Target path bytes.
        path: Vec<u8>,
        /// Old name for a rename.
        original: Option<Vec<u8>>,
    },
}
/// Pattern proposed for the root ignore file.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Ignore {
    /// Anchored paths.
    Paths,
    /// Immediate parent directories.
    Folders,
    /// Matching file extensions anywhere in the tree.
    Extensions,
}

/// A local lookup or reviewed change.
#[derive(Clone, PartialEq, Eq)]
pub enum Request {
    /// Open an editor.
    Read(Document),
    /// Compare and replace the exact previous contents.
    Save {
        /// Fixed destination.
        doc: Document,
        /// None if missing.
        before: Option<String>,
        /// Proposed text.
        after: String,
    },
    /// Run one saved definition.
    Run {
        /// Exact definition list to recheck.
        settings: String,
        /// Index in tools.
        index: u32,
        /// Argument source.
        target: Target,
    },
    /// Read both image sides.
    Images(Target),
    /// Propose editable rules for selected files.
    Ignore {
        /// Status rows.
        rows: Vec<u32>,
        /// Pattern scope.
        kind: Ignore,
    },
    /// Resolve a status row's containing directory.
    Folder(u32),
    /// Create a ZIP snapshot.
    Archive {
        /// Published revision.
        commit: String,
        /// New absolute file.
        path: String,
    },
}
/// Decoded preview plus original dimensions.
#[derive(Clone, PartialEq, Eq)]
pub struct Image {
    /// Original pixel dimensions.
    pub size: [u32; 2],
    /// Thumbnail pixel dimensions.
    pub thumb: [u32; 2],
    /// Unmultiplied RGBA.
    pub rgba: Vec<u8>,
}
/// Read-only results.
#[derive(Clone, PartialEq, Eq)]
pub enum Details {
    /// Exact contents or absent.
    Document(Document, Option<String>),
    /// Root ignore contents and proposed text.
    Ignore(Option<String>, String),
    /// Checked worktree directory.
    Folder(String),
    /// Before and after.
    Images([Option<Image>; 2]),
}
/// One common directory and the settings recorded for its lifetime.
#[derive(Clone, PartialEq, Eq)]
pub struct Record {
    /// Shared administrative directory.
    pub common: Location,
    /// Directory creation time when available.
    pub created: Option<(u64, u32)>,
    /// Validated settings document.
    pub body: String,
}
/// Private per-repository polling override.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FetchRecord {
    /// Canonical administrative directory.
    pub common: Location,
    /// Filesystem creation time, if supported.
    pub created: Option<(u64, u32)>,
    /// Override for this repository.
    pub options: super::remote::Fetch,
}

/// Global defaults and shared checkout overrides.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FetchSettings {
    /// Global defaults.
    pub global: super::remote::Fetch,
    /// Common directory overrides.
    pub overrides: Vec<FetchRecord>,
}

/// Private storage owned by the server.
pub trait Store: Send + Sync {
    /// Load polling preferences on a Git worker.
    /// # Errors
    /// Reports corrupt state and I/O failures.
    fn load_fetch(&self) -> Result<FetchSettings, StoreError>;
    /// Atomically replace polling preferences.
    /// # Errors
    /// Reports I/O failures.
    fn save_fetch(&self, settings: &FetchSettings) -> Result<(), StoreError>;
    /// Read all settings.
    /// # Errors
    /// Reports corrupt state and I/O failures.
    fn load(&self) -> Result<Vec<Record>, StoreError>;
    /// Replace all settings atomically.
    /// # Errors
    /// Reports I/O failures.
    fn save(&self, records: &[Record]) -> Result<(), StoreError>;
}
