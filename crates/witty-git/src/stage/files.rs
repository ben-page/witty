//! Whole-file operations. Only the raw status paths can become arguments or deletions.

use std::{
    collections::BTreeSet,
    fmt::Write as _,
    fs,
    os::unix::ffi::OsStrExt as _,
    path::{Path, PathBuf},
};

use crate::{
    parse,
    read::{RECORD_BYTES, literal},
    write::Task,
};
use witty_core::git::{
    MAX_FILES,
    stage::Action,
    write::{Preview, Problem, Success},
};

use super::{label, proof, stamp::removal_path};

pub(crate) fn paths<'a>(
    task: &'a Task<'_>,
    action: Action,
    rows: &[usize],
) -> Result<Vec<&'a [u8]>, Problem> {
    if rows.is_empty() || rows.len() > MAX_FILES || !rows.windows(2).all(|w| w[0] < w[1]) {
        return Err(Problem::invalid());
    }
    let mut paths = Vec::new();
    for &row in rows {
        let file = task.basis.board.files.get(row).ok_or_else(Problem::stale)?;
        if !action.accepts(file.xy, file.conflict) {
            return Err(Problem::invalid());
        }
        paths.push(file.path.as_slice());
        // Reverting a staged rename also restores its source to the index. The old path is
        // absent for an unstaged edit to the renamed file and must not be added by accident.
        if action == Action::Unstage && file.xy[0] == b'R' {
            paths.push(file.original.as_deref().ok_or_else(Problem::stale)?);
        }
    }
    if paths.iter().copied().collect::<BTreeSet<_>>().len() != paths.len() {
        return Err(Problem::invalid());
    }
    Ok(paths)
}

/// Reject files newly ignored or tracked since their publication. A directory pathspec
/// can expand to descendants, so compare the exact, complete set returned by Git.
pub(crate) fn untracked(task: &Task<'_>, rows: &[usize]) -> Result<(), Problem> {
    let files = &task.basis.board.files;
    let names = rows
        .iter()
        .map(|&r| &files[r])
        .filter(|f| f.xy == *b"??")
        .map(|f| literal(&f.path))
        .collect::<Result<Vec<_>, _>>()?;
    for chunk in names.chunks(32) {
        let listed = task.read.paths(
            &["ls-files", "--others", "--exclude-standard", "-z", "--"],
            chunk,
            RECORD_BYTES,
            false,
        )?;
        let found = parse::records(&listed).collect::<BTreeSet<_>>();
        if listed.cut
            || found.len() != chunk.len()
            || !chunk.iter().all(|n| found.contains(n.as_bytes()))
        {
            return Err(Problem::stale());
        }
    }
    Ok(())
}

fn consequence(action: Action) -> (&'static str, &'static str, bool) {
    match action {
        Action::Stage => (
            "Stage files",
            "Update the index with these working changes. Working files stay in place.",
            false,
        ),
        Action::Unstage => (
            "Unstage files",
            "Return the index to HEAD or remove new entries. Working files stay in place.",
            false,
        ),
        Action::Discard => (
            "Discard tracked edits",
            "Replace these working files with their indexed versions. Unstaged edits will be lost.",
            true,
        ),
        Action::Delete | Action::DeleteFolder(_) => (
            "Move to Trash",
            "Move these untracked files to desktop Trash. You can restore them from Trash.",
            true,
        ),
    }
}

pub(super) fn prepare(task: &Task<'_>, action: Action, rows: &[usize]) -> Result<Preview, Problem> {
    let paths = paths(task, action, rows)?;
    untracked(task, rows)?;
    let proof = proof(task, &paths)?;
    let (title, note, destructive) = consequence(action);
    let board = &task.basis.board;
    let mut description = format!(
        "{note}\nHEAD {}\n",
        board.head.as_deref().unwrap_or("(unborn)")
    );
    if let Action::DeleteFolder(depth) = action {
        let folder = folder_root(&paths, depth)?;
        let _ = writeln!(
            description,
            "Move {}/ as one folder if it contains only these files. Otherwise move the listed files and remove newly empty folders.",
            label(folder)
        );
    }
    for path in paths {
        description.push('\n');
        description.push_str(&label(path));
        if let Some(index) = board.stage.paths[path].index.as_deref() {
            for row in index.split(|b| *b == 0) {
                if let Some(oid) = row.split(|b| *b == b' ').nth(1).filter(|id| parse::oid(id)) {
                    description.push_str("   index ");
                    description.push_str(&String::from_utf8_lossy(oid));
                }
            }
        }
    }
    Ok(Preview {
        title: title.into(),
        description,
        confirm: title.into(),
        destructive,
        proof,
        ..Preview::default()
    })
}

/// Recover the selected ancestor from raw status paths, never a display string.
fn folder_root<'a>(paths: &[&'a [u8]], depth: u16) -> Result<&'a [u8], Problem> {
    let first = paths.first().ok_or_else(Problem::invalid)?;
    let end = first
        .iter()
        .enumerate()
        .filter(|(_, b)| **b == b'/')
        .nth(
            usize::from(depth)
                .checked_sub(1)
                .ok_or_else(Problem::invalid)?,
        )
        .ok_or_else(Problem::invalid)?
        .0;
    if paths.iter().any(|p| !p.starts_with(&first[..=end])) {
        return Err(Problem::invalid());
    }
    Ok(&first[..end])
}

fn reviewed_path(task: &Task<'_>, path: &[u8]) -> Result<PathBuf, Problem> {
    task.read.remaining()?;
    let reviewed = task
        .basis
        .board
        .stage
        .paths
        .get(path)
        .ok_or_else(Problem::stale)?;
    removal_path(&task.id.root.path, literal(path)?, reviewed)
}

/// Keep the tree intact in Trash only if every entry is accounted for. Check
/// just the parents of reviewed paths, never descend into an unknown folder.
fn whole_folder(task: &Task<'_>, paths: &[&[u8]], root: &[u8]) -> Result<Option<PathBuf>, Problem> {
    let root = Path::new(&task.id.root.path).join(literal(root)?);
    let files = paths
        .iter()
        .map(|p| reviewed_path(task, p))
        .collect::<Result<Vec<_>, _>>()?;
    let mut entries = BTreeSet::new();
    let mut dirs = BTreeSet::new();
    for file in &files {
        entries.insert(file.as_path());
        for dir in file.ancestors().skip(1) {
            if !dirs.insert(dir) || dir == root {
                break;
            }
            entries.insert(dir);
        }
    }
    for dir in dirs {
        task.read.remaining()?;
        if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return Err(Problem::stale());
        }
        let Ok(children) = dir.read_dir() else {
            return Ok(None);
        };
        for child in children {
            let child = child.map_err(|_| Problem::stale())?;
            if !entries.remove(child.path().as_path()) {
                return Ok(None);
            }
        }
    }
    if !entries.is_empty() {
        return Err(Problem::stale());
    }
    Ok(Some(root))
}

/// Only remove ancestors of reviewed files. Ignored files, concurrent additions
/// and nested repositories keep their containing directories in place.
fn empty_folders(task: &Task<'_>, paths: &[&[u8]], root: &[u8]) {
    for path in paths {
        let mut directory = *path;
        while let Some(end) = directory.iter().rposition(|b| *b == b'/') {
            if end < root.len() {
                break;
            }
            directory = &directory[..end];
            let Some(full) = super::stamp::checked_path(
                &task.id.root.path,
                std::ffi::OsStr::from_bytes(directory),
            ) else {
                break;
            };
            if fs::remove_dir(full).is_err() {
                break;
            }
        }
    }
}

/// Never move a replacement directory in place of a reviewed file.
fn delete(task: &Task<'_>, paths: &[&[u8]]) -> Result<(), Problem> {
    for (deleted, &path) in paths.iter().enumerate() {
        let result = reviewed_path(task, path).and_then(|full| crate::trash::send(task, &full));
        if let Err(problem) = result {
            if deleted == 0 {
                return Err(problem);
            }
            return Err(Problem::uncertain(format!(
                "Moved {deleted} of {} files to Trash. {}",
                paths.len(),
                problem.message
            )));
        }
    }
    Ok(())
}

pub(super) fn apply(task: &Task<'_>, action: Action, rows: &[usize]) -> Result<Success, Problem> {
    let paths = paths(task, action, rows)?;
    let (args, message) = match action {
        Action::Stage => (["add", "-A"], "Staged"),
        Action::Unstage => (["reset", "-q"], "Unstaged"),
        Action::Discard => (["restore", "--worktree"], "Restored"),
        Action::Delete | Action::DeleteFolder(_) => {
            if let Action::DeleteFolder(depth) = action {
                let folder = folder_root(&paths, depth)?;
                if let Some(dir) = whole_folder(task, &paths, folder)? {
                    crate::trash::send(task, &dir)?;
                } else {
                    delete(task, &paths)?;
                    empty_folders(task, &paths, folder);
                }
            } else {
                delete(task, &paths)?;
            }
            let noun = if rows.len() == 1 { "file" } else { "files" };
            return Ok(Success::new(format!(
                "Moved {} untracked {noun} to Trash",
                rows.len()
            )));
        }
    };
    let input = paths
        .into_iter()
        .flat_map(|path| path.iter().copied().chain([0]))
        .collect::<Vec<_>>();
    task.paths(
        &[
            args[0],
            args[1],
            "--pathspec-from-file=-",
            "--pathspec-file-nul",
        ],
        &[],
        &input,
    )?;
    let noun = if rows.len() == 1 { "file" } else { "files" };
    Ok(Success::new(format!("{message} {} {noun}", rows.len())))
}
