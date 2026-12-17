//! The second watch, on the directory of a symlinked config file's target,
//! and the filter that picks out the events concerning the config file.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher as _};

/// The directory watch a [`Target`] moves.
pub(super) trait DirWatch {
    /// Watches `dir`, not its subdirectories; true if `dir` is now watched.
    fn watch_dir(&mut self, dir: &Path) -> bool;
    /// Stops watching `dir`. A failure is ignored: it leaves a stale watch,
    /// whose events for a file named like the config file or its current
    /// target still pass the filter and cause at most an extra reload.
    fn unwatch_dir(&mut self, dir: &Path);
}

/// The system's file watch.
impl DirWatch for RecommendedWatcher {
    fn watch_dir(&mut self, dir: &Path) -> bool {
        self.watch(dir, RecursiveMode::NonRecursive)
            .inspect_err(|e| {
                tracing::warn!(dir = %dir.display(), error = %e, "cannot watch the settings link target directory");
            })
            .is_ok()
    }

    fn unwatch_dir(&mut self, dir: &Path) {
        let _ = self.unwatch(dir);
    }
}

/// The second watch: the directory holding a symlinked config file's target.
#[derive(Default)]
pub(super) struct Target {
    dir: Option<PathBuf>,
}

impl Target {
    /// Re-resolves `path` and moves the second watch to the target's
    /// directory. A dangling link, or a target in the link's own directory,
    /// leaves no second watch. Never unwatches `own_dir`.
    pub(super) fn follow(
        &mut self,
        watcher: &mut impl DirWatch,
        path: &Path,
        own_dir: &Path,
        name: &Mutex<Option<OsString>>,
    ) {
        let resolved = std::fs::canonicalize(path).ok();
        let new_dir = resolved
            .as_deref()
            .and_then(Path::parent)
            .filter(|d| std::fs::canonicalize(own_dir).ok().as_deref() != Some(*d))
            .map(Path::to_owned);
        if let Ok(mut n) = name.lock() {
            *n = resolved
                .as_deref()
                .and_then(Path::file_name)
                .map(OsString::from);
        }
        if new_dir == self.dir {
            return;
        }
        if let Some(old) = self.dir.take() {
            watcher.unwatch_dir(&old);
        }
        if let Some(d) = new_dir
            && watcher.watch_dir(&d)
        {
            self.dir = Some(d);
        }
    }
}

/// Whether `event` concerns the config file: it changes (an access does
/// not) a file named `name`, or `target`, the name of the link's target
/// while the config file is a symlink.
pub(super) fn concerns(event: &notify::Event, name: &OsStr, target: Option<&OsStr>) -> bool {
    !matches!(event.kind, EventKind::Access(_))
        && event.paths.iter().any(|p| {
            let n = p.file_name();
            n == Some(name) || (n.is_some() && n == target)
        })
}

#[cfg(test)]
pub(super) mod tests;
