//! Ref, stash and linked worktree operations share the server's confirmation and write lock.

//! The `forward` module advances an inactive branch to a checked remote-tracking tip.
//! The `checked` module resolves targets for `refs` and `stashes`. Linked checkout
//! actions live in `trees`, with `member` verifying their registration and status.

mod checked;
mod forward;
pub(crate) use checked::reference;
mod member;
mod refs;
mod stashes;
mod trees;
pub(crate) use trees::{
    list as list_worktrees, new_folder as check_new_worktree_folder,
    opened as verify_opened_worktree,
};

use crate::{runner::Run, write::Task};
use std::path::Path;
use witty_core::git::{
    Failure,
    manage::{Details, Request, valid_name},
    valid_folder,
    write::{Prepared, Preview as Plan, Problem, Success},
};

pub(crate) fn prepare(task: &Task<'_>, request: &Request) -> Result<Prepared, Problem> {
    let p = match request {
        Request::SelectedStash { message, files } => {
            stashes::save_plan(task, message, true, files, true)?
        }
        Request::Save {
            message,
            untracked,
            files,
        } => stashes::save_plan(task, message, *untracked, files, false)?,
        Request::Stash { row, action } => return stashes::prepare(task, *row, action),
        Request::Add { row, path, local } => trees::add(task, *row, path, local.as_deref())?,
        Request::Tree { row, action } => trees::edit(task, *row, action)?,
        Request::Prune => trees::prune(task)?,
        _ => return refs::prepare(task, request),
    };
    Ok(Prepared::Confirm(p))
}

pub(crate) fn apply(task: &Task<'_>, request: &Request, _plan: &Plan) -> Result<Success, Problem> {
    match request {
        Request::SelectedStash { message, files } => {
            stashes::save(task, message, true, files, true)
        }
        Request::Save {
            message,
            untracked,
            files,
        } => stashes::save(task, message, *untracked, files, false),
        Request::Stash { row, action } => stashes::apply(task, *row, action),
        Request::Add { .. } | Request::Tree { .. } | Request::Prune => trees::apply(task, request),
        _ => refs::apply(task, request),
    }
}

fn details(answer: Details) -> Prepared {
    Prepared::Details(witty_core::git::write::Details::Manage(Box::new(answer)))
}

fn plan(title: &str, confirm: &str, description: String, destructive: bool) -> Plan {
    Plan {
        title: title.into(),
        description,
        confirm: confirm.into(),
        destructive,
        ..Plan::default()
    }
}

pub(crate) fn complete(run: &Run<'_>, args: &[&str], limit: usize) -> Result<Vec<u8>, Problem> {
    let out = run.run(args, limit)?;
    if out.cut {
        return Err(Problem::new(
            "Git returned too much state to verify this action safely.",
        ));
    }
    Ok(out.bytes)
}

pub(crate) fn idle(task: &Task<'_>) -> Result<(), Problem> {
    if task.bare {
        return Err(Problem::invalid());
    }
    if crate::integration::ongoing(&task.read, task.id, &task.basis.board).is_some() {
        return Err(Problem::new(
            "Finish the current Git operation before changing this checkout.",
        ));
    }
    Ok(())
}

pub(crate) fn clean(task: &Task<'_>) -> Result<(), Problem> {
    idle(task)?;
    let status = task.read.run(
        &[
            "status",
            "--porcelain=v2",
            "-z",
            "--untracked-files=all",
            "--ignore-submodules=none",
            "--",
        ],
        crate::read::RECORD_BYTES,
    )?;
    if status.cut || !status.bytes.is_empty() {
        return Err(Problem::new(
            "This checkout has changes. Commit or stash them before continuing.",
        ));
    }
    Ok(())
}

impl Run<'_> {
    /// Effective local preference for this exact branch. Malformed config fails closed.
    pub(crate) fn protected(&self, branch: &str) -> Result<bool, Failure> {
        if !valid_name(branch) {
            return Err(Failure::Invalid);
        }
        let key = format!("witty-branch.{branch}.protected");
        let value = self.paths(
            &[
                "config",
                "--local",
                "--no-includes",
                "--type=bool",
                "--get",
                &key,
            ],
            &[],
            16,
            true,
        )?;
        match value.bytes.as_slice() {
            b"true\n" => Ok(true),
            b"false\n" => Ok(false),
            b"" => Ok(matches!(branch, "main" | "master")),
            _ => Err(Failure::Read),
        }
    }
}

/// Stamp an existing canonical parent and require the new leaf to be absent, even as a symlink.
pub(crate) fn destination(path: &str) -> Result<Vec<u8>, Problem> {
    if !valid_folder(path)
        || path.ends_with('/')
        || path.contains("//")
        || path.split('/').any(|s| s == ".git")
    {
        return Err(Problem::new(
            "Enter an absolute destination outside Git's metadata.",
        ));
    }
    let leaf = Path::new(path);
    let parent = leaf.parent().ok_or_else(Problem::invalid)?;
    if !matches!(leaf.symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound) {
        return Err(Problem::new(
            "Choose a new folder. The destination already exists or cannot be checked.",
        ));
    }
    if parent.canonicalize().ok().as_deref() != Some(parent) {
        return Err(Problem::new(
            "Use the full path of an existing parent folder without symlinks.",
        ));
    }
    let metadata = parent.metadata().map_err(|_| Problem::stale())?;
    if !metadata.is_dir() {
        return Err(Problem::invalid());
    }
    let (device, inode) = witty_platform::file_identity(&metadata);
    Ok(format!("{device}/{inode}/{path}").into_bytes())
}
