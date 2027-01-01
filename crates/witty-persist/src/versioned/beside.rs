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
//!   next `save`. The number is the time in seconds, or the next one that is free, as for `.corrupt-<secs>`.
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
//! build without this module from saving. A build that drops it writes `layouts.json` only when it can read it, and then
//! usually no file is beside it. But a save that is interrupted, or that cannot remove a file, can leave a stale one
//! beside it, which then wins over what such a build saves.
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
//! `layouts.json` itself, it and every file beside it. A corrupt file that could not be moved aside counts as one it
//! could not read. It also remembers the highest generation it saw.
//!
//! # Stores that merge
//!
//! Recently closed and agent consent retain independent histories. Start at the highest version and work down.
//! Every successful save already includes the older versions it could read. Only a strictly later generation
//! from a lower version can add anything. A newer file this build cannot read also counts for this comparison,
//! so a second downgrade cannot revive a leftover file after interrupted cleanup. Checking intermediate
//! versions above this build needs a readable folder listing.
//!
//! # What `save` does, in order
//!
//! | Step | What | Why in this order |
//! |---|---|---|
//! | 1 | Gives each file `load` remembered its `.unread-` name, with a `warn`, and forgets it | What was never loaded is not in what is saved: later steps must not lose it, nor leave it to win over this save |
//! | 2 | Reads the version and generation of every file of the store | The new generation is past them all, and past those loaded or saved before, for a file that cannot be read now |
//! | 3 | Picks `layouts.json`, or this build's own file beside it when that is newer | A newer file is never written over: a pick that is newer itself is refused |
//! | 4 | Renames the pick to `layouts.superseded.json` when a file beside it is later | It may hold what only this build reads, and the later file never had it |
//! | 5 | Writes the pick, and syncs the folder when step 6 removes something | The new name is durable before an older one goes |
//! | 6 | Removes the files beside it up to this build's version | `load` read each of them, and what is saved goes on from the latest |
//!
//! In step 4 a merging store and client state copy the target atomically instead of moving it. Both sources
//! must still load together if the subsequent write fails, and other windows can read during replacement.
//!
//! Step 1 leaves `layouts.json` alone when it can be read by then and is newer. The pick of step 3 gets its name as a
//! second one (a hard link, or a copy where there are none) and keeps its place until step 5 replaces it, so a write
//! that fails loses nothing; step 4 does not apply to it. When permissions refuse it one (another user's file, which can
//! be neither linked nor read), it is renamed as the other files are, which needs only the folder's permission; if the
//! write then fails too, it has only its `.unread-` name. If it can get neither, the save fails. The other files are
//! renamed; one that cannot be is left out of the later steps and tried again by the next save.
//!
//! A crash between two steps leaves the later content, of what could be loaded, in the file with the highest
//! generation; a file that `load` could not read may by then have only its `.unread-` name. Step 4 sets aside only
//! a file whose version it could read: a torn one would replace the good copy there. Step 6 leaves alone what step 2
//! could not read, and every file of a newer build. `load` comes before the first `save`.

use super::{JsonFormat, Stamp, VersionedJsonFile, newer, parse, read, stamp_of, write};
use crate::atomic::{free_name, io_err, quarantine, unix_seconds};
use std::cmp::Reverse;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{MutexGuard, PoisonError};
use std::time::SystemTime;
use witty_core::StoreError;
use witty_platform::remove_stale_temps;

/// What a store knows of its files from one call to the next.
#[derive(Default)]
pub(super) struct Memory {
    /// What the last `load` found and could not read.
    pub(super) unread: Vec<PathBuf>,
    /// The file a save was to write over, unread but with its `.unread-` name: it may be written over without reading
    /// it. Kept until a write replaces it, so that one that fails each time makes no second copy.
    pub(super) replaceable: Option<PathBuf>,
    /// The highest generation that `load` saw or `save` wrote, for a file that cannot be read at some save.
    generation: u64,
}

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

impl Memory {
    /// A `load` starts: what an earlier one could not read is of no interest any more.
    pub(super) fn start_load(&mut self) {
        self.unread.clear();
        self.replaceable = None;
    }

    /// Whether the file at `path` has another name too, so that a write loses nothing of it.
    pub(super) fn may_replace(&self, path: &Path) -> bool {
        self.replaceable.as_deref() == Some(path)
    }

    /// Counts the generation of a file `load` read, and gives its stamp back.
    fn saw(&mut self, stamp: Result<Stamp, String>) -> Result<Stamp, String> {
        stamp.inspect(|s| self.generation = self.generation.max(s.generation))
    }

    /// Moves the corrupt file at `path` aside. One that stays where it is counts as unread, so that the next save keeps
    /// it under another name or fails.
    pub(super) fn quarantine(&mut self, path: &Path, why: &str) -> StoreError {
        let e = quarantine(path, why);
        if fs::symlink_metadata(path).is_ok() {
            self.unread.push(path.to_path_buf());
        }
        e
    }
}

impl<F: JsonFormat> VersionedJsonFile<F> {
    /// [`load`](Self::load) for a format that saves beside.
    pub(super) fn load_latest(&self) -> Result<Option<F::Body>, StoreError> {
        let now = SystemTime::now();
        remove_stale_temps(&self.path, now);
        for (_, path) in self.up_to_this_version() {
            remove_stale_temps(&path, now);
        }
        let mut memory = self.memory();
        memory.start_load();

        let mut main_corrupt = None;
        let mut consumed = None;
        let mut candidates = Vec::new();
        let main = read(&self.path).inspect_err(|_| {
            memory.unread.push(self.path.clone());
            memory
                .unread
                .extend(self.up_to_this_version().map(|(_, path)| path));
        })?;
        if let Some(bytes) = main {
            match memory.saw(stamp_of::<F>(&bytes)) {
                Ok(stamp) if reads::<F>(stamp) => candidates.push(Candidate {
                    path: self.path.clone(),
                    bytes,
                    stamp,
                    rank: MAIN,
                }),
                Ok(stamp) => {
                    consumed = Some(stamp.generation);
                    tracing::warn!(
                        file = %self.path.display(),
                        version = stamp.version,
                        saves_to = %self.numbered(F::VERSION.into()).display(),
                        "the store file is from a newer version; this build keeps its own beside it"
                    );
                }
                Err(why) => main_corrupt = Some(memory.quarantine(&self.path, &why)),
            }
        }
        candidates.extend(self.candidates_beside(&mut memory));
        self.resolve_candidates(&mut memory, candidates, main_corrupt, consumed)
    }

    /// Read the latest body, adding independent histories for the formats that keep them.
    fn resolve_candidates(
        &self,
        memory: &mut Memory,
        mut candidates: Vec<Candidate>,
        mut main_corrupt: Option<StoreError>,
        mut consumed: Option<u64>,
    ) -> Result<Option<F::Body>, StoreError> {
        if F::MERGE.is_some() {
            if let Some(generation) = consumed {
                consumed = Some(self.consumed_by_newer(generation));
            }
            candidates.sort_by_key(|c| Reverse(c.rank));
        } else {
            consumed = None;
            candidates.sort_by_key(|c| Reverse((c.stamp.generation, c.rank)));
        }

        let mut latest = None;
        for c in candidates {
            if consumed.is_some_and(|generation| c.stamp.generation <= generation) {
                continue;
            }
            match parse::<F>(&c.bytes, c.stamp.version) {
                Ok(body) => {
                    let Some(merge) = F::MERGE else {
                        latest = Some(body);
                        break;
                    };
                    consumed = Some(c.stamp.generation);
                    latest = Some(match latest {
                        Some(earlier) => merge(earlier, body),
                        None => body,
                    });
                }
                Err(why) if c.rank == MAIN => {
                    main_corrupt = Some(memory.quarantine(&c.path, &why));
                }
                Err(why) => warn_corrupt(&memory.quarantine(&c.path, &why)),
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

    /// With three or more versions an intermediate build might have consumed our file while
    /// keeping its own beside the main one. Only its envelope is needed.
    fn consumed_by_newer(&self, generation: u64) -> u64 {
        let Ok(beside) = self.names_beside() else {
            return generation;
        };
        beside
            .into_iter()
            .filter(|(n, _)| *n > u64::from(F::VERSION))
            .filter_map(|(_, path)| stamp_at::<F>(&path).ok().flatten())
            .map(|stamp| stamp.generation)
            .fold(generation, u64::max)
    }

    /// The files beside the store's own whose version this build reads; the others are moved aside or skipped, and
    /// those that could not be read are remembered.
    fn candidates_beside(&self, memory: &mut Memory) -> Vec<Candidate> {
        let mut found = Vec::new();
        for (n, path) in self.up_to_this_version() {
            let bytes = match read(&path) {
                Ok(Some(bytes)) => bytes,
                Ok(None) => continue,
                Err(e) => {
                    tracing::warn!(error = %e, "skipped a store file beside the main one");
                    memory.unread.push(path);
                    continue;
                }
            };
            match memory.saw(stamp_of::<F>(&bytes)) {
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
                Err(why) => warn_corrupt(&memory.quarantine(&path, &why)),
            }
        }
        found
    }

    /// What the last `load` gave is not used: the next `save` sets the files it read aside, as unread ones.
    pub(crate) fn keep_unused(&self) {
        let mut memory = self.memory();
        memory.unread = self.up_to_this_version().map(|(_, path)| path).collect();
        memory.unread.push(self.path.clone());
    }

    /// [`save`](Self::save) for a format that saves beside.
    pub(super) fn save_latest(&self, body: &F::Body) -> Result<(), StoreError> {
        let mut memory = self.memory();
        self.set_unread_aside(&mut memory, |from, to| fs::hard_link(from, to))?;
        let replaceable = |path: &Path| memory.may_replace(path);
        let main = match stamp_at::<F>(&self.path) {
            Err(_) if replaceable(&self.path) => None,
            main => main?,
        };
        let target = self.target(main);
        let mut beside = Vec::new();
        for (n, path) in self.names_beside()? {
            if memory.unread.contains(&path) {
                continue;
            }
            match stamp_at::<F>(&path) {
                Ok(Some(stamp)) => beside.push(Beside { n, path, stamp }),
                Ok(None) => {}
                // Unread, the target could be newer, so it is not written over.
                Err(e) if path == target && !replaceable(&path) => return Err(e),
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
            .fold(memory.generation, u64::max)
            .saturating_add(1);

        let replaced = if replaceable(&target) {
            // All of it is kept under its other name, whatever it is.
            None
        } else if target == self.path {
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
            if F::COPY_SUPERSEDED {
                private_copy(&target, &aside).map_err(|e| io_err("set aside", &target, e))?;
            } else {
                fs::rename(&target, &aside).map_err(|e| io_err("set aside", &target, e))?;
            }
            tracing::info!(
                file = %target.display(),
                kept_as = %aside.display(),
                "set a store file aside: an older build saved after it was written"
            );
        }

        write::<F>(&target, body, Some(generation), !beside.is_empty())?;
        memory.generation = generation;
        memory.replaceable = None;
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

    /// Gives each file `load` remembered its `.unread-` name, but a newer main file that can be read by now, and forgets
    /// it. The file this build writes next gets that name with `link` or as a copy, and keeps its place too, for the
    /// write to replace; it is renamed only when permissions allow neither. The others lose their places. One that could
    /// not be renamed is still remembered.
    ///
    /// # Errors
    ///
    /// [`StoreError::Io`] when the file this build writes could not be given its `.unread-` name; nothing is changed
    /// then.
    pub(super) fn set_unread_aside(
        &self,
        memory: &mut Memory,
        link: impl FnOnce(&Path, &Path) -> io::Result<()>,
    ) -> Result<(), StoreError> {
        if memory.unread.is_empty() {
            return Ok(());
        }
        // A main file that still cannot be read is the target: whether it is newer is not known.
        let target = self.target(stamp_at::<F>(&self.path).unwrap_or_default());
        if target != self.path {
            memory.unread.retain(|path| *path != self.path);
        }
        if memory.unread.contains(&target) {
            let aside = unread_name(&target, unix_seconds());
            match second_name(&target, &aside, link) {
                Ok(()) => {
                    warn_unread(&target, &aside);
                    memory.replaceable = Some(target.clone());
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                // Another user's file: it can be neither linked nor read, but renaming it needs only the folder.
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                    fs::rename(&target, &aside).map_err(|e| io_err("set aside", &target, e))?;
                    warn_unread(&target, &aside);
                }
                Err(e) => return Err(io_err("set aside", &target, e)),
            }
            memory.unread.retain(|path| *path != target);
        }
        memory.unread.retain(|path| {
            let aside = unread_name(path, unix_seconds());
            match fs::rename(path, &aside) {
                Ok(()) => {
                    warn_unread(path, &aside);
                    false
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => false,
                Err(e) => {
                    tracing::debug!(file = %path.display(), error = %e, "could not set an unread store file aside");
                    true
                }
            }
        });
        Ok(())
    }

    pub(super) fn memory(&self) -> MutexGuard<'_, Memory> {
        // Each field is whole whatever panicked while it was held.
        self.memory.lock().unwrap_or_else(PoisonError::into_inner)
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
fn stamp_at<F: JsonFormat>(path: &Path) -> Result<Option<Stamp>, StoreError> {
    Ok(read(path)?.and_then(|bytes| stamp_of::<F>(&bytes).ok()))
}

/// A free name to set the unread file at `path` aside under at `secs`.
fn unread_name(path: &Path, secs: u64) -> PathBuf {
    free_name(path, "unread", secs)
}

/// Gives the file at `path` the name `aside` too, with `link`, or as a private copy where there are no links.
fn second_name(
    path: &Path,
    aside: &Path,
    link: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    if link(path, aside).is_ok() {
        return Ok(());
    }
    private_copy(path, aside)
}

/// Atomically keep a private copy while the source stays readable at its original name.
fn private_copy(path: &Path, aside: &Path) -> io::Result<()> {
    let options = witty_platform::ReplaceOptions {
        mode: witty_platform::FileMode::Private,
        symlink: witty_platform::OnSymlink::ReplaceLink,
        sync_dir: false,
        unless_changed: None,
    };
    Ok(witty_platform::replace_file(
        aside,
        &fs::read(path)?,
        &options,
    )?)
}

fn warn_unread(path: &Path, aside: &Path) {
    tracing::warn!(
        file = %path.display(),
        kept_as = %aside.display(),
        "kept a store file that could not be read at start"
    );
}

fn warn_corrupt(e: &StoreError) {
    tracing::warn!(error = %e, "skipped a corrupt store file");
}

#[cfg(test)]
mod tests;
