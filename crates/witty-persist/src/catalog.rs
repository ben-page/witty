//! The global workspace manager's versioned index. The directory walk lives in `scan`.
//! Each root owns its own results so overlapping roots and direct entries can be removed independently.

mod scan;
mod templates;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use witty_core::{CatalogRequest, StoreError, WorkspaceCatalog, WorkspaceId};

use crate::atomic::io_err;
use crate::versioned::{JsonFormat, VersionedJsonFile, no_older_version};

#[derive(Default, Serialize, Deserialize)]
struct Index {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    layouts: BTreeMap<String, Vec<templates::Node>>,
    roots: BTreeMap<String, BTreeSet<String>>,
    manual: BTreeSet<String>,
    hidden: BTreeSet<String>,
    hidden_ids: BTreeSet<u64>,
}

impl Index {
    fn snapshot(mut self, warning: Option<String>) -> WorkspaceCatalog {
        for entries in self.roots.values_mut() {
            self.manual.append(entries);
        }
        WorkspaceCatalog {
            layouts: self
                .layouts
                .into_iter()
                .map(|(name, nodes)| (name, nodes.into_iter().map(Into::into).collect()))
                .collect(),
            roots: self.roots.into_keys().collect(),
            folders: self.manual,
            hidden: self.hidden,
            hidden_ids: self.hidden_ids.into_iter().map(WorkspaceId::from).collect(),
            warning,
        }
    }
}

impl JsonFormat for Index {
    const VERSION: u32 = 1;
    type Body = Self;

    fn migrate(from: u32, _: Value) -> Result<Value, serde_json::Error> {
        Err(no_older_version(from))
    }
}

/// Independent of the windows' frequently saved layout preferences.
pub struct JsonWorkspaceCatalog {
    file: VersionedJsonFile<Index>,
}

impl JsonWorkspaceCatalog {
    /// Keep the manager in the user's Witty state directory.
    #[must_use]
    pub fn new(dir: &Path) -> Self {
        Self {
            file: VersionedJsonFile::new(dir.join("workspace-manager.json")),
        }
    }

    fn lock(&self) -> Result<witty_platform::FileLock, StoreError> {
        let dir = self.file.path().parent().unwrap_or(Path::new("."));
        witty_platform::create_private_dir_all(dir).map_err(|e| io_err("create", dir, e))?;
        let path = dir.join("workspace-manager.lock");
        witty_platform::lock_file(&path, Duration::from_secs(2)).map_err(|e| StoreError::Io {
            action: "lock",
            path: path.display().to_string(),
            source: Box::new(e),
        })
    }

    fn load(&self) -> Result<Index, StoreError> {
        let _held = self.lock()?;
        Ok(self.file.load()?.unwrap_or_default())
    }

    fn update(&self, edit: impl FnOnce(&mut Index)) -> Result<Index, StoreError> {
        let _held = self.lock()?;
        let mut index = self.file.load()?.unwrap_or_default();
        edit(&mut index);
        self.file.save(&index)?;
        Ok(index)
    }

    /// Apply one blocking request. Directory walks take place outside the write lock.
    ///
    /// # Errors
    /// Returns a store error for an invalid addition or a failed load, lock or save.
    /// A failed rescan keeps the old results and reports a warning in the snapshot.
    pub fn apply(&self, request: CatalogRequest) -> Result<WorkspaceCatalog, StoreError> {
        use CatalogRequest as Request;
        let mut warning = None;
        let index = match request {
            Request::Load => self.load()?,
            Request::SaveLayout(name, nodes) => self.save_layout(name, nodes)?,
            Request::AddRoot(path) => {
                let root = scan::directory(&path)?;
                let previous = self.load()?;
                if previous.roots.contains_key(&root) {
                    return Ok(previous.snapshot(None));
                }
                let folders = scan::discover(&root, &mut warning)?;
                self.update(|i| {
                    i.roots.entry(root).or_insert(folders);
                })?
            }
            Request::Rescan(root) => self.rescan(root.as_deref(), &mut warning)?,
            Request::AddFolder(path) => {
                let folder = scan::directory(&path)?;
                self.update(|i| {
                    i.hidden.remove(&folder);
                    i.manual.insert(folder);
                })?
            }
            Request::RemoveRoot(root) => self.update(|i| {
                i.roots.remove(&root);
            })?,
            Request::HideFolder(path) => self.update(|i| {
                i.hidden.insert(path);
            })?,
            Request::RestoreFolder(path) => self.update(|i| {
                i.hidden.remove(&path);
            })?,
            Request::HideWorkspace(id) => self.update(|i| {
                i.hidden_ids.insert(id.get());
            })?,
            Request::RestoreWorkspace(id) => self.update(|i| {
                i.hidden_ids.remove(&id.get());
            })?,
        };
        Ok(index.snapshot(warning))
    }

    fn rescan(
        &self,
        target: Option<&str>,
        warning: &mut Option<String>,
    ) -> Result<Index, StoreError> {
        let mut changes = BTreeMap::new();
        for (root, old) in self.load()?.roots {
            if target.is_some_and(|path| path != root) {
                continue;
            }
            let mut partial = None;
            match scan::discover(&root, &mut partial) {
                Ok(mut folders) => {
                    if let Some(problem) = partial {
                        // Don't discard previous entries on an incomplete walk.
                        folders.extend(old);
                        warning.get_or_insert(problem);
                    }
                    changes.insert(root, folders);
                }
                Err(error) => {
                    warning.get_or_insert_with(|| error.to_string());
                }
            }
        }
        self.update(|index| {
            for (root, folders) in changes {
                // Another window may have removed a root during the scan.
                if let Some(saved) = index.roots.get_mut(&root) {
                    *saved = folders;
                }
            }
        })
    }
}
