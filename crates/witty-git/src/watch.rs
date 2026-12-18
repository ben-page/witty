//! Directory notifications accelerate focused refreshes. Each visible checkout gets a
//! bounded sample so a large generated tree cannot consume all the user's watches.
//! Missed events and directories beyond the sample use the normal polling path.
use notify::{Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher as _};
use std::{
    collections::{BTreeSet, VecDeque},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
use witty_core::git::Identity;

const VIEWS: usize = 8;
const DIRECTORIES: usize = 64;

#[derive(Default)]
pub(super) struct Budget(Arc<AtomicUsize>);

struct Slot(Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Budget {
    fn take(&self) -> Option<Slot> {
        self.0
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                (n < VIEWS).then_some(n + 1)
            })
            .ok()?;
        Some(Slot(self.0.clone()))
    }

    pub fn install(&self, id: &Identity, changed: Box<dyn Fn() + Send>) -> Option<Box<dyn Send>> {
        let slot = self.take()?;
        let mut watcher = RecommendedWatcher::new(
            move |result: notify::Result<Event>| {
                // In particular, opening a watched file for a read must never cause
                // Git's own status or history command to request another refresh.
                if result.is_err()
                    || result
                        .is_ok_and(|e| e.need_rescan() || !matches!(e.kind, EventKind::Access(_)))
                {
                    changed();
                }
            },
            Config::default().with_follow_symlinks(false),
        )
        .ok()?;
        let mut any = false;
        for path in targets(id) {
            if path.canonicalize().as_ref().ok() == Some(&path) && path.is_dir() {
                any |= watcher.watch(&path, RecursiveMode::NonRecursive).is_ok();
            }
        }
        any.then(|| Box::new((watcher, slot)) as Box<dyn Send>)
    }
}

fn targets(id: &Identity) -> BTreeSet<PathBuf> {
    let common = Path::new(&id.common.path);
    let admin = Path::new(&id.git_dir.path);
    let root = Path::new(&id.root.path);
    let mut paths = BTreeSet::from([
        root.to_owned(),
        admin.to_owned(),
        common.to_owned(),
        common.join("worktrees"),
        common.join("refs/heads"),
        common.join("refs/remotes"),
        common.join("refs/tags"),
    ]);
    sample(&mut paths, &common.join("refs"), 24);
    if root != common && root != admin {
        sample(&mut paths, root, DIRECTORIES);
    }
    paths
}

fn sample(paths: &mut BTreeSet<PathBuf>, root: &Path, limit: usize) {
    let mut queue = VecDeque::from([root.to_owned()]);
    let mut remaining = 512;
    while let Some(dir) = queue.pop_front() {
        if dir.canonicalize().as_ref().ok() != Some(&dir) {
            continue;
        }
        paths.insert(dir.clone());
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.take(remaining) {
            remaining -= 1;
            let Ok(e) = entry else { continue };
            if e.file_name() == ".git" || !e.file_type().is_ok_and(|f| f.is_dir()) {
                continue;
            }
            let child = e.path();
            if !matches!(child.join(".git").symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
            {
                continue;
            }
            if paths.insert(child.clone()) && paths.len() >= limit {
                return;
            }
            queue.push_back(child);
        }
        if remaining == 0 {
            return;
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn observer_slots_are_bounded_and_reusable() {
        let budget = Budget::default();
        let mut slots: Vec<_> = (0..VIEWS).map(|_| budget.take().unwrap()).collect();
        assert!(budget.take().is_none());
        slots.pop();
        assert!(budget.take().is_some());
    }

    #[test]
    fn no_recursive_watch_of_objects_nested_repositories_or_symlinked_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        for folder in [".git/objects", "submodule/.git", "src/nested"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        std::os::unix::fs::symlink(root.join("src"), root.join("alias")).unwrap();
        let mut dirs = BTreeSet::new();
        sample(&mut dirs, &root, DIRECTORIES);
        assert_eq!(
            dirs,
            BTreeSet::from([root.clone(), root.join("src"), root.join("src/nested")])
        );
        for n in 0..DIRECTORIES * 2 {
            std::fs::create_dir(root.join(n.to_string())).unwrap();
        }
        sample(&mut dirs, &root, DIRECTORIES);
        assert_eq!(dirs.len(), DIRECTORIES);
    }
}
