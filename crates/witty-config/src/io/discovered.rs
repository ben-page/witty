//! Applying the server's scan on the client's settings thread. A state lock
//! serializes windows from the first read of the record through its replacement.
//! The normal config lock and stamp check protect edits by other writers.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use witty_platform::{FileMode, OnSymlink, ReplaceOptions, create_new_private_file, replace_file};

use super::write::{LOCK_WAIT, Saved, update_settings};
use crate::schema::parse;
use crate::{ConfigError, Installed, Profile, ProfileWrite, SettingEdit, Settings, edit_text};

const STATE: &str = "discovered-profiles.json";

#[derive(Serialize, Deserialize)]
struct Record {
    version: u32,
    programs: HashSet<String>,
}

impl Record {
    fn read(path: &Path) -> io::Result<Self> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Ok(Self {
                    version: 1,
                    programs: HashSet::new(),
                });
            }
            Err(e) => return Err(e),
        };
        let record: Self = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
        if record.version != 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unsupported discovered profile record version",
            ));
        }
        Ok(record)
    }

    fn save(&self, path: &Path) -> io::Result<()> {
        let bytes = serde_json::to_vec(self).map_err(io::Error::other)?;
        replace_file(
            path,
            &bytes,
            &ReplaceOptions {
                mode: FileMode::Private,
                symlink: OnSymlink::ReplaceLink,
                sync_dir: true,
                unless_changed: None,
            },
        )
        .map_err(io::Error::other)
    }
}

struct Lock(PathBuf);

impl Lock {
    fn acquire(dir: &Path) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let path = dir.join("discovered-profiles.json.lock");
        let end = Instant::now() + LOCK_WAIT;
        loop {
            match create_new_private_file(&path) {
                Ok(_) => return Ok(Self(path)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && Instant::now() < end => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(e) => return Err(e),
            }
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        if let Err(e) = fs::remove_file(&self.0) {
            tracing::warn!(error=%e,"could not release discovered profiles lock");
        }
    }
}

fn same_shell(profile: &Profile, path: &str) -> bool {
    let Some(command) = profile.command.as_ref().and_then(|args| args.first()) else {
        return false;
    };
    command == path
        || (Path::new(command).is_absolute()
            && fs::canonicalize(command)
                .is_ok_and(|p| fs::canonicalize(path).is_ok_and(|other| p == other)))
}

fn to_append(
    installed: &Installed,
    profiles: &[Profile],
    recorded: &HashSet<String>,
) -> Vec<(String, Profile)> {
    installed
        .profiles()
        .filter(|(key, new)| {
            !recorded.contains(key)
                && !profiles.iter().any(|p| match &new.agent {
                    Some(id) => p.agent.as_ref() == Some(id),
                    None => new
                        .command
                        .as_ref()
                        .and_then(|args| args.first())
                        .is_some_and(|path| same_shell(p, path)),
                })
        })
        .collect()
}

/// An invalid list can load as defaults. Never repair it by writing those defaults back.
fn configured(path: &Path, text: &str) -> Option<Vec<Profile>> {
    let loaded = parse(path, text, &Settings::default());
    if loaded
        .errors
        .iter()
        .any(|e| matches!(e.key(), None | Some("profiles")))
    {
        return None;
    }
    (!loaded.uses_builtin_profiles).then_some(loaded.settings.profiles)
}

pub(super) fn discover(
    path: &Path,
    dir: &Path,
    installed: &Installed,
) -> Result<Vec<String>, ConfigError> {
    let state = dir.join(STATE);
    let io_err = |source| ConfigError::Io {
        path: state.clone(),
        source,
    };
    if installed.profiles().next().is_none()
        || !fs::read_to_string(path).is_ok_and(|t| configured(path, &t).is_some())
    {
        return Ok(Vec::new());
    }
    let reservation = Reservation::acquire(dir).map_err(io_err)?;
    let mut added = Vec::new();
    let mut valid = false;
    let saved = update_settings(
        path,
        LOCK_WAIT,
        || {},
        |text| {
            added.clear();
            let profiles = configured(path, text);
            valid = profiles.is_some();
            let Some(profiles) = profiles else {
                return Ok(text.to_owned());
            };
            let append = to_append(installed, &profiles, &reservation.record.programs);
            if append.is_empty() {
                return Ok(text.to_owned());
            }
            let mut writes: Vec<_> = profiles
                .into_iter()
                .map(|p| ProfileWrite::new(Some(p.clone()), p))
                .collect();
            for (_, mut p) in append {
                // A user can already have an unrelated profile with this display name.
                let base = p.name.clone();
                let mut n = 2;
                while writes.iter().any(|w| w.now.name == p.name) {
                    p.name = format!("{base} ({n})");
                    n += 1;
                }
                added.push(p.name.clone());
                writes.push(ProfileWrite::new(None, p));
            }
            edit_text(path, text, &[SettingEdit::profiles(writes)])
        },
    )?;
    if let Saved::Unlocked(reason) = saved {
        tracing::warn!(%reason,"discovered profiles written without config lock");
    }
    if valid {
        reservation.remember(installed);
    }
    Ok(added)
}

/// Both discovery and the first manual profile save acquire this before the
/// config lock. Other windows cannot see the saved list without its record.
pub(super) struct Reservation {
    _lock: Lock,
    path: PathBuf,
    record: Record,
}

impl Reservation {
    pub(super) fn acquire(dir: &Path) -> io::Result<Self> {
        let lock = Lock::acquire(dir)?;
        let path = dir.join(STATE);
        let record = Record::read(&path)?;
        Ok(Self {
            _lock: lock,
            path,
            record,
        })
    }

    pub(super) fn remember(mut self, installed: &Installed) {
        let record = &mut self.record;
        let state = &self.path;
        let before = record.programs.len();
        record
            .programs
            .extend(installed.profiles().map(|(key, _)| key));
        if before != record.programs.len()
            && let Err(e) = record.save(state)
        {
            tracing::warn!(error=%e,path=%state.display(),"could not remember discovered profiles");
        }
    }
}

#[cfg(test)]
mod tests;
