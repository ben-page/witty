//! A store kept beside a file from a newer version ([`JsonFormat::SAVES_BESIDE`]), so that a build put back for a
//! while keeps what it saves, and a newer build put back finds it.
//!
//! # Names, for a store at `layouts.json`
//!
//! - `layouts.json` is the name every build reads. A build writes it unless it holds a newer version.
//! - `layouts.v<N>.json` is what a build of version `N` writes while `layouts.json` is newer than `N`: `N` in decimal,
//!   from 1, with no leading zero. No other name is read or removed.
//! - `layouts.superseded.json` is the last file a save set aside because an older build had saved later. Nothing reads
//!   it; it is there for a person.
//!
//! # Which file is later
//!
//! Each save writes a `generation` beside `version`, one past the highest in any of the store's files, and the file
//! with the highest is the latest. It is not a time: a clock set back, a restored backup or a copied file changes
//! times, never generations. A file with none, or one that is not a whole number, has generation 0.
//!
//! Every build reads the generation of every file, a newer one's too, so its key and meaning are the same in every
//! version, as `version`'s are. A format that starts to write it needs no version bump, and a bump would stop every
//! build without this module from saving. A build that drops it loses nothing: it writes `layouts.json` only when it
//! can read it, and no file is beside it then.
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
//! one that cannot be read is skipped, each with a `warn`. A body is parsed only when its file would win. `load`
//! changes nothing else, so a server that ends before its first save loses nothing.
//!
//! # What `save` does, in order
//!
//! | Step | What | Why in this order |
//! |---|---|---|
//! | 1 | Reads the version and generation of every file of the store | The new generation is past them all |
//! | 2 | Picks `layouts.json`, or this build's own file beside it when that is newer | A newer file is never written over: a pick that is newer itself is refused |
//! | 3 | Renames the pick to `layouts.superseded.json` when a file beside it is later | It may hold what only this build reads, and the later file never had it |
//! | 4 | Writes the pick, and syncs the folder when step 5 removes something | The new name is durable before an older one goes |
//! | 5 | Removes the files beside it up to this build's version | Their content was loaded and is in the pick |
//!
//! A crash between two steps leaves the later content in the file with the highest generation. Step 3 sets aside only
//! a file whose version it could read: a torn one would replace the good copy there. Step 5 leaves alone what step 1
//! could not read, and every file of a newer build. `load` comes before the first `save`.

use super::{JsonFormat, Stamp, VersionedJsonFile, newer, parse, read, stamp_of, write};
use crate::atomic::{io_err, quarantine};
use jetty_core::StoreError;
use jetty_platform::remove_stale_temps;
use std::cmp::Reverse;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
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
        for n in 1..=u64::from(F::VERSION) {
            remove_stale_temps(&self.numbered(n), now);
        }

        let mut main_corrupt = None;
        let mut candidates = Vec::new();
        if let Some(bytes) = read(&self.path)? {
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
        candidates.extend(self.candidates_beside());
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

    /// The files beside the store's own whose version this build reads; the others are moved aside or skipped.
    fn candidates_beside(&self) -> Vec<Candidate> {
        let names = self.names_beside().unwrap_or_else(|e| {
            tracing::warn!(error = %e, "cannot look for store files beside the main one");
            Vec::new()
        });
        let mut found = Vec::new();
        for (n, path) in names {
            if n > u64::from(F::VERSION) {
                continue;
            }
            let bytes = match read(&path) {
                Ok(Some(bytes)) => bytes,
                Ok(None) => continue,
                Err(e) => {
                    tracing::warn!(error = %e, "skipped a store file beside the main one");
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
        let main = stamp_at(&self.path)?;
        let main_is_newer = main.is_some_and(|stamp| !reads::<F>(stamp));
        let target = if main_is_newer {
            self.numbered(F::VERSION.into())
        } else {
            self.path.clone()
        };
        let mut beside = Vec::new();
        for (n, path) in self.names_beside()? {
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

        let replaced = if main_is_newer {
            beside.iter().find(|b| b.path == target).map(|b| b.stamp)
        } else {
            main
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

fn warn_corrupt(e: &StoreError) {
    tracing::warn!(error = %e, "skipped a corrupt store file");
}

#[cfg(test)]
mod tests;
