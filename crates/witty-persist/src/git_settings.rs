//! Server-private per-repository preferences.
use crate::versioned::{JsonFormat, VersionedJsonFile, no_older_version};
use serde::{Deserialize, Serialize};
use witty_core::{
    StoreError,
    git::{
        Location,
        local::{FetchRecord, FetchSettings, Record, Store},
        remote::Fetch,
    },
};

/// Atomic repository settings file in Witty's private state directory.
pub struct JsonGitSettings(VersionedJsonFile<Format>, VersionedJsonFile<Polling>);
impl JsonGitSettings {
    /// Defer reading the file until a worker needs repository preferences.
    #[must_use]
    pub fn new(dir: &std::path::Path) -> Self {
        Self(
            VersionedJsonFile::new(dir.join("git-settings.json")),
            VersionedJsonFile::new(dir.join("git-fetch.json")),
        )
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
struct Polling;
impl JsonFormat for Polling {
    const VERSION: u32 = 1;
    type Body = Saved;
    fn migrate(from: u32, _: serde_json::Value) -> Result<serde_json::Value, serde_json::Error> {
        Err(no_older_version(from))
    }
}
#[derive(Serialize, Deserialize)]
#[serde(remote = "Fetch")]
struct Options {
    enabled: bool,
    on_open: bool,
    prune: bool,
    minutes: u16,
}
#[derive(Serialize, Deserialize)]
struct Saved {
    #[serde(with = "Options")]
    global: Fetch,
    repositories: Vec<Override>,
}
#[derive(Serialize, Deserialize)]
struct Override {
    path: String,
    key: (u64, u64),
    created: Option<(u64, u32)>,
    #[serde(with = "Options")]
    options: Fetch,
}
impl Store for JsonGitSettings {
    fn load_fetch(&self) -> Result<FetchSettings, StoreError> {
        let Some(saved) = self.1.load()? else {
            return Ok(FetchSettings::default());
        };
        Ok(FetchSettings {
            global: saved.global,
            overrides: saved
                .repositories
                .into_iter()
                .map(|r| FetchRecord {
                    common: Location {
                        path: r.path,
                        key: r.key,
                    },
                    created: r.created,
                    options: r.options,
                })
                .collect(),
        })
    }
    fn save_fetch(&self, settings: &FetchSettings) -> Result<(), StoreError> {
        self.1.save(&Saved {
            global: settings.global,
            repositories: settings
                .overrides
                .iter()
                .map(|r| Override {
                    path: r.common.path.clone(),
                    key: r.common.key,
                    created: r.created,
                    options: r.options,
                })
                .collect(),
        })
    }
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
        let mut fetch = store.load_fetch().unwrap();
        assert!(fetch.global.enabled && fetch.global.on_open && fetch.global.prune);
        assert_eq!(fetch.global.minutes, 5);
        fetch.global.minutes = 10;
        fetch.overrides.push(FetchRecord {
            common: records[0].common.clone(),
            created: records[0].created,
            options: Fetch {
                enabled: false,
                ..Fetch::default()
            },
        });
        store.save_fetch(&fetch).unwrap();
        assert_eq!(
            JsonGitSettings::new(dir.path()).load_fetch().unwrap(),
            fetch
        );
        store.save(&records).unwrap();
        assert!(JsonGitSettings::new(dir.path()).load().unwrap() == records);
    }
}
