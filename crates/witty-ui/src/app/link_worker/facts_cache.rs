//! The files' facts and their desktop checks, kept by path. They are fresh for [`FACTS_TTL`], so a pointer that moves
//! along a link asks about its file once. Older ones stay until a prune, as the last known facts of a file whose path
//! cools down ([`FactsCache::last`]); a prune spares a late answer for as long as a cool-down can last. A child of
//! [`link_worker`](super).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use witty_platform::probe::COOL_DOWN_MAX;

use super::checks::Found;
use crate::links::DesktopCheck;

/// How long a file's facts are reused: a file written after a check becomes a link this soon.
pub(super) const FACTS_TTL: Duration = Duration::from_secs(2);

/// Past this many cached files, entries past their keep are pruned on the next insert.
const FACTS_PRUNE_AT: usize = 64;

/// The most files cached, fresh or not.
pub(super) const FACTS_CAP: usize = 256;

/// A file's facts as the worker cached them.
struct CachedFile {
    /// When they were read, or arrived late.
    at: Instant,
    /// How long after that a prune spares them.
    keep: Duration,
    /// What was found.
    found: Option<Found>,
    /// The desktop check a hover asked for, once made.
    desktop: DesktopCheck,
    /// The desktop's type for it, once asked.
    file_type: FileType,
}

/// What the desktop said of a file's type.
enum FileType {
    /// It was not asked.
    Unasked,
    /// Its answer; `None` when it has no type for the file.
    Known(Option<String>),
}

/// Each file's facts, when they were read and their desktop check, by path: at most [`FACTS_CAP`] files.
#[derive(Default)]
pub(super) struct FactsCache(HashMap<String, CachedFile>);

impl FactsCache {
    /// What was found at `path`, while that is younger than [`FACTS_TTL`] at `now`; `None` to look again.
    pub(super) fn get(&self, path: &str, now: Instant) -> Option<&Option<Found>> {
        self.0
            .get(path)
            .filter(|c| now.saturating_duration_since(c.at) < FACTS_TTL)
            .map(|c| &c.found)
    }

    /// Keeps `found` for `path` as read at `now`, with no desktop check made yet.
    pub(super) fn insert(&mut self, path: String, found: Option<Found>, now: Instant) {
        self.put(path, found, now, FACTS_TTL);
    }

    /// [`insert`](Self::insert) for an answer that came late, at `now`. Its path cools down from now on, so a prune
    /// spares it for the longest cool-down.
    pub(super) fn insert_late(&mut self, path: String, found: Option<Found>, now: Instant) {
        self.put(path, found, now, COOL_DOWN_MAX);
    }

    /// Keeps `found` for `path` as of `now`, spared by a prune for `keep`.
    fn put(&mut self, path: String, found: Option<Found>, now: Instant, keep: Duration) {
        if self.0.len() >= FACTS_PRUNE_AT {
            self.0
                .retain(|_, c| now.saturating_duration_since(c.at) < c.keep);
        }
        if self.0.len() >= FACTS_CAP {
            // None is past its keep (a pointer sweeping many files within 2 s): the oldest makes room.
            let oldest = self
                .0
                .iter()
                .min_by_key(|(_, c)| c.at)
                .map(|(path, _)| path.clone());
            if let Some(oldest) = oldest {
                self.0.remove(&oldest);
            }
        }
        self.0.insert(
            path,
            CachedFile {
                at: now,
                keep,
                found,
                desktop: DesktopCheck::NotAsked,
                file_type: FileType::Unasked,
            },
        );
    }

    /// What was last found at `path`, however old; `None` for no file or folder, or when nothing is kept.
    pub(super) fn last(&self, path: &str) -> Option<Found> {
        self.0.get(path).and_then(|c| c.found.clone())
    }

    /// Whether anything is kept for `path`.
    #[cfg(test)]
    pub(super) fn holds(&self, path: &str) -> bool {
        self.0.contains_key(path)
    }

    /// Forgets `path`.
    pub(super) fn remove(&mut self, path: &str) {
        self.0.remove(path);
    }

    /// The desktop check kept with `path`'s facts; `None` when no facts are kept.
    pub(super) fn desktop(&self, path: &str) -> Option<DesktopCheck> {
        self.0.get(path).map(|c| c.desktop)
    }

    /// Keeps the desktop check `check` with `path`'s facts, if those are kept.
    pub(super) fn set_desktop(&mut self, path: &str, check: DesktopCheck) {
        if let Some(c) = self.0.get_mut(path) {
            c.desktop = check;
        }
    }

    /// The desktop's type for `path`, if it was asked since the facts kept for it were read: `Some(None)` when it has
    /// none.
    pub(super) fn file_type(&self, path: &str) -> Option<&Option<String>> {
        match &self.0.get(path)?.file_type {
            FileType::Unasked => None,
            FileType::Known(file_type) => Some(file_type),
        }
    }

    /// Keeps the desktop's answer `file_type` with `path`'s facts, if those are kept.
    pub(super) fn set_file_type(&mut self, path: &str, file_type: Option<String>) {
        if let Some(c) = self.0.get_mut(path) {
            c.file_type = FileType::Known(file_type);
        }
    }

    /// How many files are kept.
    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.0.len()
    }
}
