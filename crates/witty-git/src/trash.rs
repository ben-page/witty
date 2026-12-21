//! User-requested filesystem removals use desktop Trash. Never retry a
//! failed move by unlinking or recursively deleting the target.
use crate::write::{self, Task};
use std::{
    ffi::OsString,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
};
use witty_core::git::write::Problem;

fn program(task: &Task<'_>, name: &str) -> Option<PathBuf> {
    let (_, path) = task.read.git.env.iter().find(|(key, _)| key == "PATH")?;
    std::env::split_paths(path)
        .filter(|p| p.is_absolute())
        .filter_map(|p| p.join(name).canonicalize().ok())
        .filter(|p| {
            !p.starts_with(&task.id.root.path)
                && !p.starts_with(&task.id.common.path)
                && !task
                    .basis
                    .board
                    .worktrees
                    .iter()
                    .any(|w| p.starts_with(&w.path))
        })
        .find(|p| {
            p.metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

pub(crate) fn send(task: &Task<'_>, path: &Path) -> Result<(), Problem> {
    task.read.remaining()?;
    if !path.is_absolute() {
        return Err(Problem::invalid());
    }
    let mut args = Vec::<OsString>::new();
    let helper = if let Some(gio) = program(task, "gio") {
        args.push("trash".into());
        gio
    } else {
        program(task, "trash-put").ok_or_else(|| {
            Problem::new("Desktop Trash is unavailable. Install gio or trash-cli and try again.")
        })?
    };
    args.push("--".into());
    args.push(path.into());
    write::external(&task.read, &helper, &args).map_err(|e| Problem {
        message: "Could not move the selection to Trash. Check folder permissions and Trash support on this filesystem.".into(),
        uncertain: e.uncertain,
    })?;
    if !matches!(path.symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound) {
        return Err(Problem::uncertain(
            "The path is still present after moving it to Trash. Refresh and check its contents.",
        ));
    }
    Ok(())
}
