//! Persistent repository approvals, independent of workspace restoration.
use crate::versioned::{JsonFormat, VersionedJsonFile, no_older_version};
use serde::{Deserialize, Serialize};
use std::path::Path;
use witty_core::{
    StoreError,
    git::{
        Identity, Location,
        trust::{Grant, Store},
    },
};

/// The server's repository approvals in the private state directory.
pub struct JsonGitTrust {
    file: VersionedJsonFile<Format>,
}

impl JsonGitTrust {
    /// No file is read until the user opens a Git tab.
    #[must_use]
    pub fn new(dir: &Path) -> Self {
        Self {
            file: VersionedJsonFile::new(dir.join("git-trust.json")),
        }
    }
}

struct Format;
impl JsonFormat for Format {
    const VERSION: u32 = 1;
    type Body = Records;
    fn migrate(
        from: u32,
        _body: serde_json::Value,
    ) -> Result<serde_json::Value, serde_json::Error> {
        Err(no_older_version(from))
    }
}

#[derive(Serialize, Deserialize)]
struct Records {
    grants: Vec<Entry>,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    folder: String,
    #[serde(with = "Pin")]
    id: Identity,
    created: Option<(u64, u32)>,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Identity")]
struct Pin {
    #[serde(with = "Place")]
    root: Location,
    #[serde(with = "Place")]
    git_dir: Location,
    #[serde(with = "Place")]
    common: Location,
    #[serde(with = "marker")]
    marker: Option<Location>,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Location")]
struct Place {
    path: String,
    key: (u64, u64),
}

// The optional gitfile uses the same location format as the directories.
mod marker {
    use super::{Deserialize, Location, Place, Serialize};
    #[derive(Serialize, Deserialize)]
    #[serde(transparent)]
    struct File(#[serde(with = "Place")] Location);
    #[allow(clippy::ref_option)] // serde(with) passes a reference to the whole field.
    pub(super) fn serialize<S: serde::Serializer>(
        value: &Option<Location>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        value.clone().map(File).serialize(s)
    }
    pub(super) fn deserialize<'de, D: serde::Deserializer<'de>>(
        d: D,
    ) -> Result<Option<Location>, D::Error> {
        Ok(Option::<File>::deserialize(d)?.map(|f| f.0))
    }
}

impl Store for JsonGitTrust {
    fn load(&self) -> Result<Vec<Grant>, StoreError> {
        Ok(self
            .file
            .load()?
            .into_iter()
            .flat_map(|r| r.grants)
            .map(|e| Grant {
                folder: e.folder,
                id: e.id,
                created: e.created,
            })
            .filter(Grant::valid)
            .collect())
    }
    fn save(&self, grants: &[Grant]) -> Result<(), StoreError> {
        self.file.save(&Records {
            grants: grants
                .iter()
                .map(|g| Entry {
                    folder: g.folder.clone(),
                    id: g.id.clone(),
                    created: g.created,
                })
                .collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_or_corrupt_paths_never_grant_access() {
        let dir = tempfile::tempdir().unwrap();
        let store = JsonGitTrust::new(dir.path());
        assert_eq!(store.load().unwrap(), Vec::new());
        let root = Location {
            path: "/repo".into(),
            key: (4, 5),
        };
        let pin = Grant {
            folder: root.path.clone(),
            id: Identity {
                root: root.clone(),
                git_dir: root.clone(),
                common: root,
                marker: None,
            },
            created: Some((1, 2)),
        };
        let mut unsafe_pin = pin.clone();
        unsafe_pin.id.common.path = "/repo/../etc".into();
        store.save(&[unsafe_pin, pin.clone()]).unwrap();
        assert_eq!(store.load().unwrap(), vec![pin]);
        std::fs::write(dir.path().join("git-trust.json"), b"{").unwrap();
        assert!(matches!(store.load(), Err(StoreError::Corrupt(_))));
        assert_eq!(store.load().unwrap(), Vec::new());
    }
}
