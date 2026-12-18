//! Trust the common Git directory, never a restored string. Opening from the picker or a
//! restored layout checks the administrative links without running Git in the candidate.
//! Disk access occurs on a worker. A failed update leaves the previous decisions intact.

use crate::identity;
use std::sync::Mutex;
use witty_core::git::{
    Failure, Identity, Location,
    trust::{Access, Grant, RECENT, Store},
};

#[derive(Default)]
pub(super) struct Book {
    pub store: Option<Box<dyn Store>>,
    grants: Mutex<Option<Vec<Grant>>>,
}

pub(super) fn created(common: &Location) -> Option<(u64, u32)> {
    let time = std::fs::metadata(&common.path).ok()?.created().ok()?;
    let age = time.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some((age.as_secs(), age.subsec_nanos()))
}

impl Book {
    fn with<T>(&self, f: impl FnOnce(&mut Vec<Grant>) -> Result<T, Failure>) -> Result<T, Failure> {
        let mut lock = self.grants.lock().map_err(|_| Failure::Trust)?;
        if lock.is_none() {
            let entries = self
                .store
                .as_ref()
                .map(|s| s.load())
                .transpose()
                .map_err(|_| Failure::Trust)?;
            *lock = Some(entries.unwrap_or_default());
        }
        f(lock.as_mut().ok_or(Failure::Trust)?)
    }

    fn update(&self, change: impl FnOnce(&mut Vec<Grant>)) -> Result<(), Failure> {
        self.with(|grants| {
            let mut next = grants.clone();
            change(&mut next);
            if next != *grants {
                if let Some(store) = &self.store {
                    store.save(&next).map_err(|_| Failure::Trust)?;
                }
                *grants = next;
            }
            Ok(())
        })
    }

    pub(super) fn remember(&self, folder: &str, id: &Identity) -> Result<(), Failure> {
        let approved = Grant {
            folder: folder.to_owned(),
            id: id.clone(),
            created: created(&id.common),
        };
        self.update(|entries| {
            // Several approved spellings can name the same repository. Retire
            // earlier grants at this common path only if the repository changed.
            entries.retain(|e| {
                e.folder != folder
                    && (e.id.common.path != id.common.path
                        || e.id.common == id.common && e.created == approved.created)
            });
            entries.insert(0, approved);
        })
    }

    pub(super) fn check(&self, id: &Identity) -> Result<(), Failure> {
        let stamp = created(&id.common);
        if self.with(|entries| {
            Ok(entries
                .iter()
                .any(|e| e.id.common == id.common && e.created == stamp))
        })? {
            Ok(())
        } else {
            Err(Failure::Replaced)
        }
    }

    pub(super) fn access(
        &self,
        folder: &str,
        forget: Option<&Identity>,
    ) -> Result<Access, Failure> {
        if let Some(pin) = forget {
            self.update(|entries| entries.retain(|e| e.id.common != pin.common))?;
        }
        let recent = self.with(|entries| {
            Ok(entries
                .iter()
                .take(RECENT)
                .map(|e| e.folder.clone())
                .collect())
        })?;
        let mut answer = Access { id: None, recent };
        if forget.is_some() || !witty_core::git::valid_folder(folder) {
            return Ok(answer);
        }
        // An explicitly approved spelling must still identify its original checkout.
        let direct = self.with(|entries| {
            Ok(entries
                .iter()
                .find(|e| e.folder == folder || e.id.root.path == folder)
                .map(|e| e.id.clone()))
        })?;
        let id = if let Some(pin) = direct {
            pin
        } else {
            let Some(common) = identity::registered(folder) else {
                return Ok(answer);
            };
            if !self.with(|entries| Ok(entries.iter().any(|e| e.id.common == common)))? {
                return Ok(answer);
            }
            let Some(pin) = identity::sibling(&common, folder) else {
                return Ok(answer);
            };
            pin
        };
        if identity::check(folder, &id).is_ok() && self.check(&id).is_ok() {
            answer.id = Some(id);
        }
        Ok(answer)
    }
}
