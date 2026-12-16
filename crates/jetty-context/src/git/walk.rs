//! The `.git` walk: what lies between a folder and its worktree root that git skipped, so that a repo made there later
//! is seen without running git.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// A `.git` entry (or its `HEAD`) whose modification time is this close to now
/// is not trusted: a change in the same timestamp tick as the snapshot, or
/// between git's run and the walk, could go unseen.
const RACY_WINDOW: Duration = Duration::from_secs(2);

/// What `symlink_metadata` says about a file or folder.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Stamp {
    is_dir: bool,
    len: u64,
    modified: SystemTime,
}

/// A `.git` entry between a folder and its worktree root, which git skipped
/// (it is not a valid repo): the entry's stamp and, for a folder, its `HEAD`'s
/// (`None` when absent).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct GitEntry {
    path: PathBuf,
    stamp: Stamp,
    head: Option<Stamp>,
}

/// The walk at discovery: the canonical `cwd` when it lies strictly under
/// `top` (the worktree as git printed it), and the `.git` entries between
/// them, judged against `before_git`, the time just before git ran. Both are
/// `None` otherwise (nothing to walk).
pub(super) fn walk_at_discovery(
    cwd: &str,
    top: Option<&str>,
    before_git: SystemTime,
) -> (Option<String>, Option<Vec<GitEntry>>) {
    let Some(top) = top else {
        return (None, None);
    };
    let Some(canonical) = walk_start(cwd, top) else {
        return (None, None);
    };
    let entries = git_entries_between(&canonical, top, before_git);
    (Some(canonical), entries)
}

/// The canonical `cwd`, when it lies strictly under `top` (the worktree as
/// git printed it, which is canonical); else `None`.
fn walk_start(cwd: &str, top: &str) -> Option<String> {
    let canonical = std::fs::canonicalize(cwd)
        .ok()?
        .into_os_string()
        .into_string()
        .ok()?;
    let under = canonical
        .strip_prefix(top)
        .is_some_and(|rest| rest.starts_with('/'));
    under.then_some(canonical)
}

/// The stamp of `meta`; `None` when its modification time cannot be read,
/// is later than now or is within [`RACY_WINDOW`] of it.
fn stamp(meta: &std::fs::Metadata, now: SystemTime) -> Option<Stamp> {
    let modified = meta.modified().ok()?;
    let age = now.duration_since(modified).ok()?;
    (age >= RACY_WINDOW).then_some(Stamp {
        is_dir: meta.is_dir(),
        len: meta.len(),
        modified,
    })
}

/// The `.git` entries (and the `HEAD` of each folder) in every folder from
/// `from` up to `top` (excluded), nearest first. `None` when the walk cannot be
/// trusted: an error other than `NotFound`, a modification time that cannot be
/// read or is racy (see [`RACY_WINDOW`]), or a symlink, whose target can change
/// unseen. A stamp is racy when its time is within [`RACY_WINDOW`] of `now`.
pub(super) fn git_entries_between(from: &str, top: &str, now: SystemTime) -> Option<Vec<GitEntry>> {
    let mut entries = Vec::new();
    let mut dir = Path::new(from);
    let top = Path::new(top);
    while dir != top {
        let path = dir.join(".git");
        match std::fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return None,
            Ok(meta) if meta.file_type().is_symlink() => return None,
            Ok(meta) => {
                let entry = stamp(&meta, now)?;
                let head = if entry.is_dir {
                    match std::fs::symlink_metadata(path.join("HEAD")) {
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                        Err(_) => return None,
                        Ok(h) => Some(stamp(&h, now)?),
                    }
                } else {
                    None
                };
                entries.push(GitEntry {
                    path,
                    stamp: entry,
                    head,
                });
            }
        }
        dir = dir.parent()?;
    }
    Some(entries)
}
