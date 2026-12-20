//! Server-private non-secret hosting preferences (`hosting-prefs.json`).

use crate::versioned::{JsonFormat, VersionedJsonFile, no_older_version};
use serde::{Deserialize, Serialize};
use tracing::warn;
use witty_core::{
    StoreError,
    git::Location,
    hosting::{
        AccountId, HostName, HostingPrefs, HostingPrefsStore, ProviderKind, RepoHostingPref,
    },
};

/// Atomic hosting preferences file in Witty's private state directory.
/// Stores only preferred account selections; never stores tokens or repository trust.
pub struct JsonHostingPrefs(VersionedJsonFile<Format>);

impl JsonHostingPrefs {
    /// Defer reading the file until the hosting service needs preferences.
    #[must_use]
    pub fn new(dir: &std::path::Path) -> Self {
        Self(VersionedJsonFile::new(dir.join("hosting-prefs.json")))
    }
}

struct Format;

impl JsonFormat for Format {
    const VERSION: u32 = 1;
    type Body = StoredPrefs;

    fn migrate(from: u32, _: serde_json::Value) -> Result<serde_json::Value, serde_json::Error> {
        Err(no_older_version(from))
    }
}

#[derive(Default, Serialize, Deserialize)]
struct StoredPrefs {
    #[serde(default)]
    host_accounts: Vec<StoredAccount>,
    #[serde(default)]
    repo_prefs: Vec<StoredRepoPref>,
}

#[derive(Serialize, Deserialize)]
struct StoredAccount {
    provider: String,
    host: String,
    login: String,
}

#[derive(Serialize, Deserialize)]
struct StoredRepoPref {
    path: String,
    key: (u64, u64),
    created: Option<(u64, u32)>,
    remote_name: String,
    account: StoredAccount,
}

impl StoredAccount {
    fn from_core(account: &AccountId) -> Self {
        Self {
            provider: account.provider.as_str().to_owned(),
            host: account.host.as_str().to_owned(),
            login: account.login.clone(),
        }
    }

    fn into_core(self) -> Option<AccountId> {
        let provider = ProviderKind::from_str_id(&self.provider)?;
        let host = HostName::parse(&self.host).ok()?;
        if self.login.is_empty() || self.login.chars().any(char::is_control) {
            return None;
        }
        Some(AccountId {
            provider,
            host,
            login: self.login,
        })
    }
}

impl HostingPrefsStore for JsonHostingPrefs {
    fn load(&self) -> Result<HostingPrefs, StoreError> {
        let Some(stored) = self.0.load()? else {
            return Ok(HostingPrefs::default());
        };
        let mut host_accounts = Vec::with_capacity(stored.host_accounts.len());
        for entry in stored.host_accounts {
            if let Some(account) = entry.into_core() {
                host_accounts.push(account);
            } else {
                warn!("ignoring invalid host account entry in hosting-prefs.json");
            }
        }
        let mut repo_prefs = Vec::with_capacity(stored.repo_prefs.len());
        for entry in stored.repo_prefs {
            let Some(account) = entry.account.into_core() else {
                warn!("ignoring invalid repo account entry in hosting-prefs.json");
                continue;
            };
            if entry.path.is_empty() || entry.remote_name.is_empty() {
                warn!("ignoring incomplete repo preference entry in hosting-prefs.json");
                continue;
            }
            repo_prefs.push(RepoHostingPref {
                common: Location {
                    path: entry.path,
                    key: entry.key,
                },
                created: entry.created,
                remote_name: entry.remote_name,
                account,
            });
        }
        Ok(HostingPrefs {
            host_accounts,
            repo_prefs,
        })
    }

    fn save(&self, prefs: &HostingPrefs) -> Result<(), StoreError> {
        let stored = StoredPrefs {
            host_accounts: prefs
                .host_accounts
                .iter()
                .map(StoredAccount::from_core)
                .collect(),
            repo_prefs: prefs
                .repo_prefs
                .iter()
                .map(|r| StoredRepoPref {
                    path: r.common.path.clone(),
                    key: r.common.key,
                    created: r.created,
                    remote_name: r.remote_name.clone(),
                    account: StoredAccount::from_core(&r.account),
                })
                .collect(),
        };
        self.0.save(&stored)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use witty_core::git::Location;
    use witty_core::hosting::{AccountId, HostName, ProviderKind, RepoHostingPref};

    #[test]
    fn hosting_prefs_survive_restart_and_refuse_newer_version() {
        let dir = tempfile::tempdir().unwrap();
        let store = JsonHostingPrefs::new(dir.path());
        assert_eq!(store.load().unwrap(), HostingPrefs::default());

        let prefs = HostingPrefs {
            host_accounts: vec![
                AccountId {
                    provider: ProviderKind::GitHub,
                    host: HostName::parse("github.com").unwrap(),
                    login: "alice".into(),
                },
                AccountId {
                    provider: ProviderKind::GitLab,
                    host: HostName::parse("gitlab.example:8443").unwrap(),
                    login: "bob".into(),
                },
            ],
            repo_prefs: vec![RepoHostingPref {
                common: Location {
                    path: "/srv/repo/.git".into(),
                    key: (7, 9),
                },
                created: Some((123, 456)),
                remote_name: "origin".into(),
                account: AccountId {
                    provider: ProviderKind::GitHub,
                    host: HostName::parse("github.com").unwrap(),
                    login: "alice".into(),
                },
            }],
        };

        store.save(&prefs).unwrap();
        let reloaded = JsonHostingPrefs::new(dir.path()).load().unwrap();
        assert_eq!(reloaded, prefs);

        // A file written by version 2 must be refused without overwriting.
        let path = dir.path().join("hosting-prefs.json");
        std::fs::write(&path, r#"{"version":2,"host_accounts":[],"repo_prefs":[]}"#).unwrap();
        assert!(matches!(
            JsonHostingPrefs::new(dir.path()).load(),
            Err(StoreError::Newer {
                found: 2,
                supported: 1,
                ..
            })
        ));
        assert!(matches!(
            JsonHostingPrefs::new(dir.path()).save(&prefs),
            Err(StoreError::Newer {
                found: 2,
                supported: 1,
                ..
            })
        ));
    }
}
