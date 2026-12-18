//! Persistent approvals are separate from layout and terminal context. Only the
//! server records an entry, after a successful read of an explicitly approved target.
use super::{Identity, valid_folder};
use crate::StoreError;

/// A short list to show in the picker. Older approvals remain valid.
pub const RECENT: usize = 16;

/// The approved checkout and the exact common directory shared by its linked worktrees.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    /// User-chosen spelling, which can be a symlink.
    pub folder: String,
    /// Canonical locations with filesystem identifiers.
    pub id: Identity,
    /// Additional protection against a recycled file number, when available.
    pub created: Option<(u64, u32)>,
}

impl Grant {
    /// Recheck all strings when restoring data from disk.
    #[must_use]
    pub fn valid(&self) -> bool {
        valid_folder(&self.folder)
            && [&self.id.root, &self.id.git_dir, &self.id.common]
                .iter()
                .all(|l| valid_folder(&l.path))
            && self
                .id
                .marker
                .as_ref()
                .is_none_or(|l| valid_folder(&l.path))
            && self.created.is_none_or(|(_, n)| n < 1_000_000_000)
    }
}

/// Private, versioned state. One server at a time owns the state directory.
pub trait Store: Send + Sync {
    /// Most recently approved first. Never execute commands while loading.
    ///
    /// # Errors
    /// Return an error for an inaccessible or invalid approval list.
    fn load(&self) -> Result<Vec<Grant>, StoreError>;
    /// Replace the complete list atomically.
    ///
    /// # Errors
    /// Return an error if the complete update could not be saved.
    fn save(&self, grants: &[Grant]) -> Result<(), StoreError>;
}

/// A checked identity or a list for the picker. Never a command target from the client.
#[derive(Default)]
pub struct Access {
    /// Found a matching, still-valid approval.
    pub id: Option<Identity>,
    /// Recent display paths. Each still requires a fresh identity check.
    pub recent: Vec<String>,
}
