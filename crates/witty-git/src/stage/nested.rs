//! A trailing slash in an untracked row represents a whole checkout.
//! Use the parent repository only. Never run Git inside an unapproved child.
use super::{Plan, Problem, Success, Task, label, stamp};
use crate::{
    read::{RECORD_BYTES, literal},
    trash,
};
use std::{fs, path::PathBuf};
use witty_core::git::valid_folder;
use witty_platform::file_identity;

fn target(task: &Task<'_>, row: usize) -> Result<PathBuf, Problem> {
    let board = &task.basis.board;
    let file = board.files.get(row).ok_or_else(Problem::stale)?;
    if file.xy != *b"??" || file.conflict {
        return Err(Problem::invalid());
    }
    let relative = file.path.strip_suffix(b"/").ok_or_else(Problem::invalid)?;
    let name = literal(relative)?;
    let reviewed = board
        .stage
        .paths
        .get(&file.path)
        .ok_or_else(Problem::stale)?;
    let path = stamp::removal_path(&task.id.root.path, name, reviewed)?;
    if !path.symlink_metadata().is_ok_and(|m| m.is_dir())
        || !path
            .join(".git")
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir())
    {
        return Err(Problem::new(
            "Only standalone repositories can be moved to Trash here. Manage linked worktrees and submodules in their parent repository.",
        ));
    }
    for entry in [
        ".git/worktrees",
        ".git/commondir",
        ".git/index.lock",
        ".git/HEAD.lock",
    ] {
        if !matches!(path.join(entry).symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
        {
            return Err(Problem::new(
                "Check linked worktrees and active Git operations in this repository before moving it to Trash.",
            ));
        }
    }
    Ok(path)
}

pub(super) fn prepare(task: &Task<'_>, row: usize) -> Result<Plan, Problem> {
    let path = target(task, row)?;
    let full = path
        .to_str()
        .filter(|s| valid_folder(s))
        .ok_or_else(Problem::invalid)?;
    let raw = &task.basis.board.files[row].path;
    let name = literal(&raw[..raw.len() - 1])?;
    let listed = task.read.paths(
        &["ls-files", "--others", "--exclude-standard", "-z", "--"],
        &[name],
        RECORD_BYTES,
        false,
    )?;
    let tracked = task.read.paths(
        &["ls-files", "--cached", "-z", "--"],
        &[name],
        RECORD_BYTES,
        false,
    )?;
    if listed.cut
        || listed.bytes.strip_suffix(&[0]) != Some(raw.as_slice())
        || tracked.cut
        || !tracked.bytes.is_empty()
    {
        return Err(Problem::stale());
    }
    let mut proof = Vec::new();
    for dir in [&path, &path.join(".git")] {
        let meta = fs::symlink_metadata(dir).map_err(|_| Problem::stale())?;
        if !meta.is_dir() {
            return Err(Problem::stale());
        }
        let (dev, ino) = file_identity(&meta);
        proof.extend(dev.to_le_bytes());
        proof.extend(ino.to_le_bytes());
    }
    Ok(Plan {
        title: "Move nested repository to Trash".into(),
        confirm: "Move to Trash".into(),
        description: format!(
            "{}\n\nMove the entire repository to desktop Trash, including its .git history, local branches, uncommitted changes and ignored files. Restore the folder from Trash to recover it.",
            label(raw)
        ),
        destructive: true,
        proof,
        exclusive: vec![full.to_owned()],
        ..Plan::default()
    })
}

pub(super) fn apply(task: &Task<'_>, row: usize) -> Result<Success, Problem> {
    let path = target(task, row)?;
    trash::send(task, &path)?;
    Ok(Success::new("Moved the nested repository to Trash."))
}
