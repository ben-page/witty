//! The files' facts and their desktop checks, kept by path for [`FACTS_TTL`], so a pointer that moves along a link asks
//! about its file once. A child of [`link_worker`](super).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use jetty_preview::FileFacts;

use crate::links::DesktopCheck;

/// How long a file's facts are reused: a file written after a check becomes a link this soon.
pub(super) const FACTS_TTL: Duration = Duration::from_secs(2);

/// Past this many cached files, expired entries are pruned on the next insert.
const FACTS_PRUNE_AT: usize = 64;

/// The most files cached, fresh or not.
pub(super) const FACTS_CAP: usize = 256;

/// A file's facts as the worker cached them.
struct CachedFile {
    /// When they were read.
    at: Instant,
    /// What was found.
    facts: Option<FileFacts>,
    /// The desktop check a hover asked for, once made.
    desktop: DesktopCheck,
}

/// Each file's facts, when they were read and their desktop check, by path: at most [`FACTS_CAP`] files.
#[derive(Default)]
pub(super) struct FactsCache(HashMap<String, CachedFile>);

impl FactsCache {
    /// What was found at `path`, while that is younger than [`FACTS_TTL`] at `now`; `None` to look again.
    pub(super) fn get(&self, path: &str, now: Instant) -> Option<&Option<FileFacts>> {
        self.0
            .get(path)
            .filter(|c| now.saturating_duration_since(c.at) < FACTS_TTL)
            .map(|c| &c.facts)
    }

    /// Keeps `facts` for `path` as read at `now`, with no desktop check made yet.
    pub(super) fn insert(&mut self, path: String, facts: Option<FileFacts>, now: Instant) {
        if self.0.len() >= FACTS_PRUNE_AT {
            self.0
                .retain(|_, c| now.saturating_duration_since(c.at) < FACTS_TTL);
        }
        if self.0.len() >= FACTS_CAP {
            // All fresh (a pointer sweeping many files within 2 s): the oldest makes room.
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
                facts,
                desktop: DesktopCheck::NotAsked,
            },
        );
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

    /// How many files are kept.
    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.0.len()
    }
}
