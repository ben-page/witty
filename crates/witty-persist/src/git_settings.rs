//! Server-private per-repository preferences.
use crate::versioned::{JsonFormat, VersionedJsonFile, no_older_version};
use serde::{Deserialize, Serialize};
use witty_core::{
    StoreError,
    git::{
        Location,
        local::{Record, Store},
    },
};

/// Atomic repository settings file in Witty's private state directory.
pub struct JsonGitSettings(VersionedJsonFile<Format>);
impl JsonGitSettings {
    /// Defer reading the file until a worker needs repository preferences.
    #[must_use]
    pub fn new(dir: &std::path::Path) -> Self {
        Self(VersionedJsonFile::new(dir.join("git-settings.json")))
    }
}
struct Format;
impl JsonFormat for Format {
    const VERSION: u32 = 1;
    type Body = Records;
    fn migrate(from: u32, _: serde_json::Value) -> Result<serde_json::Value, serde_json::Error> {
        Err(no_older_version(from))
    }
}
#[derive(Serialize, Deserialize)]
struct Records {
    repositories: Vec<Entry>,
}
#[derive(Serialize, Deserialize)]
struct Entry {
    path: String,
    key: (u64, u64),
    created: Option<(u64, u32)>,
    body: String,
}
impl Store for JsonGitSettings {
    fn load(&self) -> Result<Vec<Record>, StoreError> {
        Ok(self
            .0
            .load()?
            .into_iter()
            .flat_map(|r| r.repositories)
            .map(|e| Record {
                common: Location {
                    path: e.path,
                    key: e.key,
                },
                created: e.created,
                body: e.body,
            })
            .collect())
    }
    fn save(&self, records: &[Record]) -> Result<(), StoreError> {
        self.0.save(&Records {
            repositories: records
                .iter()
                .map(|r| Entry {
                    path: r.common.path.clone(),
                    key: r.common.key,
                    created: r.created,
                    body: r.body.clone(),
                })
                .collect(),
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings_survive_restart_with_exact_common_directory() {
        let dir = tempfile::tempdir().unwrap();
        let store = JsonGitSettings::new(dir.path());
        assert!(store.load().unwrap().is_empty());
        let records = [Record {
            common: Location {
                path: "/shared".into(),
                key: (2, 3),
            },
            created: Some((42, 0)),
            body: "profile\tMe\tme@example.invalid".into(),
        }];
        store.save(&records).unwrap();
        assert!(JsonGitSettings::new(dir.path()).load().unwrap() == records);
    }
}
