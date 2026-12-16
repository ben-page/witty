//! A store kept beside a file from a newer version ([`JsonFormat::SAVES_BESIDE`]), so that a build put back for a
//! while keeps what it saves, and a newer build put back finds it.
//!
//! # Names, for a store at `layouts.json`
//!
//! - `layouts.json` is the name every build reads. A build writes it unless it holds a newer version.
//! - `layouts.v<N>.json` is what a build of version `N` writes while `layouts.json` is newer than `N`: `N` in decimal,
//!   from 1, with no leading zero. No other name is read or removed.
//! - `layouts.superseded.json` is the last file a save set aside because an older build had saved later.
//! - `<file name>.unread-<secs>` is a file that `load` could not read (its permissions, a failing disk), set aside by the
//!   next `save`. The number is the time in seconds, or the next one that is free.
//!
//! Nothing reads the last two; they are there for a person.
//!
//! # Which file is later
//!
//! Each save writes a `generation` beside `version`, one past the highest in any of the store's files, and the file
//! with the highest is the latest. It is not a time: a clock set back, a restored backup or a copied file changes
//! times, never generations. A file with none, or one that is not a whole number, has generation 0.
//!
//! Every build reads the generation of every file, a newer one's too, so its key and meaning are the same in every
//! version, as `version`'s are. A format that starts to write it needs no version bump, and a bump would stop every
//! build without this module from saving. A build that drops it writes `layouts.json` only when it can read it, and no
//! file is beside it then. The exception: a crash between steps 4 and 5 of a save leaves no `layouts.json`, so such a
//! build writes one without a generation, and the file beside it wins over that later save.
//!
//! # What `load` gives
//!
//! "Beside" is every `layouts.v<N>.json` with `N` up to this build's version. A file is readable when this build
//! reads its version and its body parses.
//!
//! | `layouts.json` | Readable files beside it | Result |
//! |---|---|---|
//! | Readable | None, or none with a higher generation | `layouts.json` |
//! | Readable | One with a higher generation | The highest |
//! | Newer | Some / none | The highest / nothing; one `warn` |
//! | Corrupt | Some / none | Moved aside, and the highest with a `warn` / [`StoreError::Corrupt`] |
//! | Missing | Some / none | The highest / nothing |
//! | Cannot be read | Any | [`StoreError::Io`] |
//!
//! On equal generations `layouts.json` wins, then the higher `N`. A file beside it that is corrupt is moved aside, and
//! one that cannot be read is skipped, each with a `warn`. A body is parsed only when its file would win. The files
//! beside it are tried by name, so a folder that cannot be listed hides none. `load` changes nothing else, so a server
//! that ends before its first save loses nothing.
//!
//! `load` remembers, until the next `load`, each file beside `layouts.json` that it could not read; when that was
//! `layouts.json` itself, it and every file beside it.
//!
//! # What `save` does, in order
//!
//! | Step | What | Why in this order |
//! |---|---|---|
//! | 1 | Renames each file `load` remembered to its `.unread-` name, with a `warn`, and forgets it | What was never loaded is not in what is saved: later steps must neither remove it, nor write over it, nor leave it to win over this save |
//! | 2 | Reads the version and generation of every file of the store | The new generation is past them all |
//! | 3 | Picks `layouts.json`, or this build's own file beside it when that is newer | A newer file is never written over: a pick that is newer itself is refused |
//! | 4 | Renames the pick to `layouts.superseded.json` when a file beside it is later | It may hold what only this build reads, and the later file never had it |
//! | 5 | Writes the pick, and syncs the folder when step 6 removes something | The new name is durable before an older one goes |
//! | 6 | Removes the files beside it up to this build's version | `load` read each of them, and what is saved goes on from the latest |
//!
//! Step 1 leaves `layouts.json` alone when it can be read by then and is newer. A file it cannot rename fails the save
//! when it is the pick; another is left out of the later steps and tried again by the next save.
//!
//! A crash between two steps leaves the later content in the file with the highest generation. Step 4 sets aside only
//! a file whose version it could read: a torn one would replace the good copy there. Step 6 leaves alone what step 2
//! could not read, and every file of a newer build. `load` comes before the first `save`.

use super::{JsonFormat, Stamp, VersionedJsonFile, newer, parse, read, stamp_of, write};
use crate::atomic::{io_err, quarantine, unix_seconds, with_suffix};
use jetty_core::StoreError;
use jetty_platform::remove_stale_temps;
use std::cmp::Reverse;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{MutexGuard, PoisonError};
use std::time::SystemTime;

/// A file `load` can choose.
struct Candidate {
    path: PathBuf,
    bytes: Vec<u8>,
    stamp: Stamp,
    /// The order on equal generations: the file's `N`, and [`MAIN`] for the store's own file.
    rank: u64,
}

/// The rank of the store's own file, above every file beside it.
const MAIN: u64 = u64::MAX;

/// A file beside the store's own, as `save` finds it.
struct Beside {
    n: u64,
    path: PathBuf,
    stamp: Stamp,
}

impl<F: JsonFormat> VersionedJsonFile<F> {
    /// [`load`](Self::load) for a format that saves beside.
    pub(super) fn load_latest(&self) -> Result<Option<F::Body>, StoreError> {
        let now = SystemTime::now();
        remove_stale_temps(&self.path, now);
        for (_, path) in self.up_to_this_version() {
            remove_stale_temps(&path, now);
        }
        let mut unread = self.unread();
        unread.clear();

        let mut main_corrupt = None;
        let mut candidates = Vec::new();
        let main = read(&self.path).inspect_err(|_| {
            unread.push(self.path.clone());
            unread.extend(self.up_to_this_version().map(|(_, path)| path));
        })?;
        if let Some(bytes) = main {
            match stamp_of(&bytes) {
                Ok(stamp) if reads::<F>(stamp) => candidates.push(Candidate {
                    path: self.path.clone(),
                    bytes,
                    stamp,
                    rank: MAIN,
                }),
                Ok(stamp) => tracing::warn!(
                    file = %self.path.display(),
                    version = stamp.version,
                    saves_to = %self.numbered(F::VERSION.into()).display(),
                    "the store file is from a newer version; this build keeps its own beside it"
                ),
                Err(why) => main_corrupt = Some(quarantine(&self.path, &why)),
            }
        }
        candidates.extend(self.candidates_beside(&mut unread));
        candidates.sort_by_key(|c| Reverse((c.stamp.generation, c.rank)));

        let mut latest = None;
        for c in candidates {
            match parse::<F>(&c.bytes, c.stamp.version) {
                Ok(body) => {
                    latest = Some(body);
                    break;
                }
                Err(why) if c.rank == MAIN => main_corrupt = Some(quarantine(&c.path, &why)),
                Err(why) => warn_corrupt(&quarantine(&c.path, &why)),
            }
        }
        match (latest, main_corrupt) {
            (None, Some(e)) => Err(e),
            (latest, corrupt) => {
                if let Some(e) = corrupt {
                    warn_corrupt(&e);
                }
                Ok(latest)
            }
        }
    }

    /// The files beside the store's own whose version this build reads; the others are moved aside or skipped, and
    /// those that could not be read added to `unread`.
    fn candidates_beside(&self, unread: &mut Vec<PathBuf>) -> Vec<Candidate> {
        let mut found = Vec::new();
        for (n, path) in self.up_to_this_version() {
            let bytes = match read(&path) {
                Ok(Some(bytes)) => bytes,
                Ok(None) => continue,
                Err(e) => {
                    tracing::warn!(error = %e, "skipped a store file beside the main one");
                    unread.push(path);
                    continue;
                }
            };
            match stamp_of(&bytes) {
                Ok(stamp) if reads::<F>(stamp) => found.push(Candidate {
                    path,
                    bytes,
                    stamp,
                    rank: n,
                }),
                Ok(stamp) => {
                    let e = newer::<F>(&path, stamp.version);
                    tracing::warn!(error = %e, "skipped a store file beside the main one");
                }
                Err(why) => warn_corrupt(&quarantine(&path, &why)),
            }
        }
        found
    }

    /// [`save`](Self::save) for a format that saves beside.
    pub(super) fn save_latest(&self, body: &F::Body) -> Result<(), StoreError> {
        let unread = self.set_unread_aside()?;
        let main = stamp_at(&self.path)?;
        let target = self.target(main);
        let mut beside = Vec::new();
        for (n, path) in self.names_beside()? {
            if unread.contains(&path) {
                continue;
            }
            match stamp_at(&path) {
                Ok(Some(stamp)) => beside.push(Beside { n, path, stamp }),
                Ok(None) => {}
                // Unread, the target could be newer, so it is not written over.
                Err(e) if path == target => return Err(e),
                Err(e) => {
                    tracing::debug!(error = %e, "skipped a store file beside the main one");
                }
            }
        }
        let generation = beside
            .iter()
            .map(|b| b.stamp)
            .chain(main)
            .map(|stamp| stamp.generation)
            .max()
            .unwrap_or(0)
            .saturating_add(1);

        let replaced = if target == self.path {
            main
        } else {
            beside.iter().find(|b| b.path == target).map(|b| b.stamp)
        };
        if let Some(stamp) = replaced
            && !reads::<F>(stamp)
        {
            return Err(newer::<F>(&target, stamp.version));
        }

        beside.retain(|b| b.n <= u64::from(F::VERSION) && reads::<F>(b.stamp) && b.path != target);
        if let Some(stamp) = replaced
            && beside.iter().any(|b| b.stamp.generation > stamp.generation)
        {
            let aside = self.path.with_extension("superseded.json");
            fs::rename(&target, &aside).map_err(|e| io_err("set aside", &target, e))?;
            tracing::info!(
                file = %target.display(),
                kept_as = %aside.display(),
                "set a store file aside: an older build saved after it was written"
            );
        }

        write::<F>(&target, body, Some(generation), !beside.is_empty())?;
        for b in beside {
            if let Err(e) = fs::remove_file(&b.path) {
                tracing::debug!(file = %b.path.display(), error = %e, "could not remove a stale store file");
            }
        }
        Ok(())
    }

    /// The file this build writes while the store's own file is `main`.
    fn target(&self, main: Option<Stamp>) -> PathBuf {
        if main.is_some_and(|stamp| !reads::<F>(stamp)) {
            self.numbered(F::VERSION.into())
        } else {
            self.path.clone()
        }
    }

    /// Sets aside each file `load` remembered, but a newer main file that can be read by now, and forgets it. Gives
    /// those that could not be renamed, still remembered.
    ///
    /// # Errors
    ///
    /// [`StoreError::Io`] when one of those is the file this build writes.
    fn set_unread_aside(&self) -> Result<Vec<PathBuf>, StoreError> {
        let mut unread = self.unread();
        if unread.is_empty() {
            return Ok(Vec::new());
        }
        // A main file that still cannot be read is the target: whether it is newer is not known.
        let target = self.target(stamp_at(&self.path).unwrap_or_default());
        let mut failed = None;
        unread.retain(|path| {
            if *path == self.path && target != self.path {
                return false;
            }
            let aside = unread_name(path, unix_seconds());
            match fs::rename(path, &aside) {
                Ok(()) => {
                    tracing::warn!(
                        file = %path.display(),
                        kept_as = %aside.display(),
                        "set aside a store file that could not be read at start"
                    );
                    false
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => false,
                Err(e) if *path == target => {
                    failed = Some(io_err("set aside", path, e));
                    true
                }
                Err(e) => {
                    tracing::debug!(file = %path.display(), error = %e, "could not set an unread store file aside");
                    true
                }
            }
        });
        failed.map_or_else(|| Ok(unread.clone()), Err)
    }

    fn unread(&self) -> MutexGuard<'_, Vec<PathBuf>> {
        // A list of paths is whole whatever panicked while it was held.
        self.unread.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The names a build up to this version writes beside the store's own file, with their `n`, whether or not there is
    /// such a file. A folder with such a name is not one of ours.
    fn up_to_this_version(&self) -> impl Iterator<Item = (u64, PathBuf)> {
        (1..=u64::from(F::VERSION))
            .map(|n| (n, self.numbered(n)))
            .filter(|(_, path)| !path.is_dir())
    }

    /// The file a build of version `n` writes while the store's own file is newer.
    fn numbered(&self, n: u64) -> PathBuf {
        self.path.with_extension(format!("v{n}.json"))
    }

    /// Every file named as [`numbered`](Self::numbered) names one, with its `n`; none when there is no folder.
    fn names_beside(&self) -> Result<Vec<(u64, PathBuf)>, StoreError> {
        let dir = self.path.parent().unwrap_or(Path::new("."));
        let failed = |e| io_err("read", dir, e);
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(failed(e)),
        };
        let stem = self.path.file_stem().unwrap_or_default().to_string_lossy();
        let mut found = Vec::new();
        for entry in entries {
            let name = entry.map_err(failed)?.file_name();
            let n = name
                .to_str()
                .and_then(|name| name.strip_prefix(&*stem)?.strip_prefix(".v"))
                .and_then(|rest| rest.strip_suffix(".json"))
                .and_then(|digits| digits.parse::<u64>().ok())
                .filter(|&n| n >= 1);
            // The name is built again and compared, so `v03` and `v+3` are not taken for `v3`.
            if let Some(n) = n
                && let path = self.numbered(n)
                && path.file_name() == Some(&name)
                && !path.is_dir()
            {
                found.push((n, path));
            }
        }
        Ok(found)
    }
}

/// Whether this build reads a file of this version.
fn reads<F: JsonFormat>(stamp: Stamp) -> bool {
    stamp.version <= u64::from(F::VERSION)
}

/// The stamp of the file at `path`: `None` when there is no file, or it has no usable version.
fn stamp_at(path: &Path) -> Result<Option<Stamp>, StoreError> {
    Ok(read(path)?.and_then(|bytes| stamp_of(&bytes).ok()))
}

/// A free name to set the unread file at `path` aside under at `secs`.
fn unread_name(path: &Path, secs: u64) -> PathBuf {
    let mut secs = secs;
    loop {
        let aside = with_suffix(path, &format!(".unread-{secs}"));
        // A name that cannot be looked up counts as free: the rename then says why it fails.
        if fs::symlink_metadata(&aside).is_err() {
            return aside;
        }
        secs = secs.wrapping_add(1);
    }
}

fn warn_corrupt(e: &StoreError) {
    tracing::warn!(error = %e, "skipped a corrupt store file");
}

#[cfg(test)]
mod tests;
