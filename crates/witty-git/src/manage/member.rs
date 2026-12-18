//! Validate both directions of a linked checkout before invoking Git in another folder.

use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use crate::{integration, read::RECORD_BYTES, write::Task};
use witty_core::git::{Identity, MAX_PATH, Snapshot, write::Problem};

use super::complete;

fn real(path: &Path) -> Result<PathBuf, Problem> {
    path.canonicalize().map_err(|_| Problem::stale())
}

fn pointer(file: &Path, prefix: &str) -> Result<PathBuf, Problem> {
    let meta = file.symlink_metadata().map_err(|_| Problem::stale())?;
    if !meta.is_file() {
        return Err(Problem::invalid());
    }
    let mut value = String::new();
    fs::File::open(file)
        .and_then(|f| f.take(8192).read_to_string(&mut value))
        .map_err(|_| Problem::stale())?;
    let target = value
        .trim_end_matches(['\n', '\r'])
        .strip_prefix(prefix)
        .ok_or_else(Problem::invalid)?;
    if target.is_empty()
        || target.len() > MAX_PATH
        || target.chars().any(witty_core::git::label_control)
    {
        return Err(Problem::invalid());
    }
    Ok(file.parent().ok_or_else(Problem::invalid)?.join(target))
}

pub(super) fn identify(task: &Task<'_>, path: &str) -> Result<Identity, Problem> {
    let root = Path::new(path);
    let marker = root.join(".git");
    let common = Path::new(&task.id.common.path);
    let admin = real(&pointer(&marker, "gitdir: ")?)?;
    if real(root)? != root
        || admin.parent() != Some(common.join("worktrees").as_path())
        || real(&pointer(&admin.join("commondir"), "")?)? != common
        || real(&pointer(&admin.join("gitdir"), "")?)? != marker
    {
        return Err(Problem::stale());
    }
    let (id, bare) = task.read.at(path).identify(None)?;
    if bare
        || id.common != task.id.common
        || id.root.path != path
        || Path::new(&id.git_dir.path) != admin
    {
        return Err(Problem::stale());
    }
    Ok(id)
}

pub(super) fn clean(task: &Task<'_>, id: &Identity) -> Result<(), Problem> {
    let run = task.read.at(&id.root.path);
    if integration::ongoing(&run, id, &Snapshot::default()).is_some() {
        return Err(Problem::new("Finish the operation in that worktree first."));
    }
    for name in ["HEAD.lock", "index.lock", "config.worktree.lock"] {
        let lock = Path::new(&id.git_dir.path).join(name);
        if !matches!(lock.symlink_metadata(), Err(e) if e.kind()==std::io::ErrorKind::NotFound) {
            return Err(Problem::new(
                "Git has a lock in this worktree. Check for an active operation before retrying.",
            ));
        }
    }
    let entries = complete(
        &run,
        &["ls-files", "--stage", "-v", "-z", "--"],
        8 * RECORD_BYTES,
    )?;
    for entry in entries.split(|b| *b == 0).filter(|e| !e.is_empty()) {
        if !entry.starts_with(b"H ") {
            return Err(Problem::new(
                "Git may be hiding working changes. Review sparse, skip-worktree or assume-unchanged entries first.",
            ));
        }
        if entry.starts_with(b"H 160000 ") {
            return Err(Problem::new(
                "This checkout contains a submodule. Review it manually before moving or removing it.",
            ));
        }
    }
    let status = complete(
        &run,
        &[
            "status",
            "--porcelain=v2",
            "-z",
            "--ignored=matching",
            "--untracked-files=all",
            "--ignore-submodules=none",
            "--",
        ],
        RECORD_BYTES,
    )?;
    if !status.is_empty() {
        return Err(Problem::new(
            "This checkout has changes, untracked or ignored files. Review the folder before moving or removing it.",
        ));
    }
    crate::identity::check(&id.root.path, id)?;
    Ok(())
}

/// A malformed entry can be pruned by Git while remaining absent from porcelain output.
pub(super) fn registrations(task: &Task<'_>, board: &Snapshot) -> Result<(), Problem> {
    let dir = Path::new(&task.id.common.path).join("worktrees");
    if real(&dir)? != dir {
        return Err(Problem::stale());
    }
    let mut paths: std::collections::HashSet<_> = board
        .worktrees
        .iter()
        .skip(1)
        .map(|w| Path::new(&w.path).join(".git"))
        .collect();
    for child in dir.read_dir().map_err(|_| Problem::stale())? {
        let path = child.map_err(|_| Problem::stale())?.path();
        if real(&path)? != path || !paths.remove(&pointer(&path.join("gitdir"), "")?) {
            return Err(Problem::new(
                "Git has an unlisted or ambiguous worktree registration. Inspect it before pruning.",
            ));
        }
    }
    if paths.is_empty() {
        Ok(())
    } else {
        Err(Problem::stale())
    }
}
