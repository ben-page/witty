//! The `.git` walk: what lies between a folder and its worktree root that git skipped, so that a repo made there later
//! is seen without running git.
//!
//! The folders on the way may lie on several mounts, so the walk calls its `step` with each one's canonical path before
//! it looks in it: a walk that hangs is then known to hang there, and a folder that `step` refuses is not touched
//! (`Prober::run_walk`). A `.git` that is a mount point of its own counts as its folder's mount.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use jetty_platform::probe::{PathKind, ProbeError};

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

/// The walk at discovery: the canonical path of `cwd`, a path of this `kind`,
/// when it lies strictly under `top` (the worktree as git printed it), and the
/// `.git` entries between them, judged against `before_git`, the time just
/// before git ran. Both are `None` otherwise (nothing to walk). `step` is as in
/// [`git_entries_between`].
pub(super) fn walk_at_discovery(
    cwd: &str,
    kind: PathKind,
    top: Option<&str>,
    before_git: SystemTime,
    step: &mut dyn FnMut(&str) -> Result<(), ProbeError>,
) -> Result<(Option<String>, Option<Vec<GitEntry>>), ProbeError> {
    let Some(top) = top else {
        return Ok((None, None));
    };
    let Some(canonical) = walk_start(cwd, kind, top) else {
        return Ok((None, None));
    };
    let entries = git_entries_between(&canonical, top, before_git, step)?;
    Ok((Some(canonical), entries))
}

/// The canonical path of `cwd`, when it lies strictly under `top` (the worktree
/// as git printed it, which is canonical); else `None`. Only a path as given is
/// resolved, which touches it under no step: what it leads through is not known
/// before.
fn walk_start(cwd: &str, kind: PathKind, top: &str) -> Option<String> {
    let canonical = match kind {
        PathKind::Canonical => cwd.to_owned(),
        PathKind::AsGiven => std::fs::canonicalize(cwd)
            .ok()?
            .into_os_string()
            .into_string()
            .ok()?,
    };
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
/// `from` up to `top` (excluded), nearest first. `step` gets each folder before
/// its `.git` is touched. `Ok(None)` when the walk cannot be trusted: see
/// [`entry_in`].
///
/// # Errors
/// `step`'s refusal, which ends the walk.
pub(super) fn git_entries_between(
    from: &str,
    top: &str,
    now: SystemTime,
    step: &mut dyn FnMut(&str) -> Result<(), ProbeError>,
) -> Result<Option<Vec<GitEntry>>, ProbeError> {
    let mut entries = Vec::new();
    let mut dir = from;
    while Path::new(dir) != Path::new(top) {
        step(dir)?;
        match entry_in(Path::new(dir), now) {
            Ok(found) => entries.extend(found),
            Err(Untrusted) => return Ok(None),
        }
        let Some(parent) = Path::new(dir).parent().and_then(Path::to_str) else {
            return Ok(None);
        };
        dir = parent;
    }
    Ok(Some(entries))
}

/// A `.git` entry that says nothing sure about later changes.
struct Untrusted;

/// `dir`'s `.git` entry, if it has one. [`Untrusted`] on an error other than
/// `NotFound`, a modification time that cannot be read or is within
/// [`RACY_WINDOW`] of `now`, or a symlink, whose target can change unseen.
fn entry_in(dir: &Path, now: SystemTime) -> Result<Option<GitEntry>, Untrusted> {
    let path = dir.join(".git");
    let Some(meta) = metadata_of(&path)? else {
        return Ok(None);
    };
    if meta.file_type().is_symlink() {
        return Err(Untrusted);
    }
    let entry = stamp(&meta, now).ok_or(Untrusted)?;
    let head = if entry.is_dir {
        metadata_of(&path.join("HEAD"))?
            .map(|h| stamp(&h, now).ok_or(Untrusted))
            .transpose()?
    } else {
        None
    };
    Ok(Some(GitEntry {
        path,
        stamp: entry,
        head,
    }))
}

/// What `symlink_metadata` says about `path`; `None` when nothing is there.
fn metadata_of(path: &Path) -> Result<Option<std::fs::Metadata>, Untrusted> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(Untrusted),
    }
}
