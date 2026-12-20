//! Checked pull/merge request checkout into a local branch or a new linked worktree.

use super::{Preview, Problem, Success, Task, config, name, plan, refs};
use crate::manage::{
    check_new_worktree_folder, clean, complete, list_worktrees, verify_opened_worktree,
};
use witty_core::git::remote::valid_pull_request_ref;

pub(super) fn prepare(
    task: &Task<'_>,
    remote: &str,
    remote_ref: &str,
    branch: &str,
    worktree_path: Option<&str>,
) -> Result<Preview, Problem> {
    if !valid_pull_request_ref(remote_ref) {
        return Err(Problem::invalid());
    }
    name(branch)?;
    complete(
        &task.read,
        &["check-ref-format", &format!("refs/heads/{branch}")],
        128,
    )?;

    let url = config::address(task, remote, false)?;
    let oid = refs::remote(task, &url, remote_ref)?.ok_or_else(|| {
        Problem::new(format!(
            "Remote {remote} does not advertise {remote_ref}. Refresh and try again."
        ))
    })?;

    ensure_branch_unoccupied(task, branch, worktree_path.is_none())?;
    let existing_branch = existing_local_branch_oid(task, branch)?;

    if let Some(path) = worktree_path {
        let dest_proof = check_new_worktree_folder(task, path)?;
        let action_line = if existing_branch.is_some() {
            format!("Reset local branch {branch} to {oid} and create a linked worktree at {path}.")
        } else {
            format!("Create local branch {branch} at {oid} in a new linked worktree at {path}.")
        };
        let mut p = plan(
            "Check out review worktree",
            format!(
                "Fetch {remote_ref} from {remote} ({url}).\n{action_line}\nYour current worktree stays untouched."
            ),
            "Create worktree",
            existing_branch.is_some(),
        );
        refs::pin(&mut p, &oid);
        p.proof.extend_from_slice(&dest_proof);
        p.proof.push(0);
        if let Some(old) = existing_branch {
            p.proof.extend_from_slice(old.as_bytes());
        }
        Ok(p)
    } else {
        clean(task)?;
        let action_line = if existing_branch.is_some() {
            format!("Reset local branch {branch} to {oid} and check it out in this worktree.")
        } else {
            format!("Create local branch {branch} at {oid} and check it out in this worktree.")
        };
        let mut p = plan(
            "Check out review branch",
            format!("Fetch {remote_ref} from {remote} ({url}).\n{action_line}"),
            "Check out branch",
            existing_branch.is_some(),
        );
        refs::pin(&mut p, &oid);
        if let Some(old) = existing_branch {
            p.proof.extend_from_slice(old.as_bytes());
        }
        Ok(p)
    }
}

pub(super) fn apply(
    task: &Task<'_>,
    remote: &str,
    remote_ref: &str,
    branch: &str,
    worktree_path: Option<&str>,
    p: &Preview,
) -> Result<Success, Problem> {
    if !valid_pull_request_ref(remote_ref) {
        return Err(Problem::invalid());
    }
    name(branch)?;
    let expected = refs::expected(p)?;
    if expected.is_empty() {
        return Err(Problem::invalid());
    }

    ensure_branch_unoccupied(task, branch, worktree_path.is_none())?;
    if let Some(path) = worktree_path {
        let _ = check_new_worktree_folder(task, path)?;
    } else {
        clean(task)?;
    }

    task.control.progress("Fetching pull/merge request commit…");
    task.transport(&[
        "fetch",
        "--no-tags",
        "--no-prune-tags",
        "--no-write-fetch-head",
        "--no-recurse-submodules",
        "--refmap=",
        "--",
        remote,
        remote_ref,
    ])?;

    let kind = complete(&task.read, &["cat-file", "-t", expected], 32).map_err(|_| {
        Problem::new(
            "The pull/merge request ref changed on the remote during fetch. Review again before checking out.",
        )
    })?;
    if kind != b"commit\n" {
        return Err(Problem::invalid());
    }

    if let Some(path) = worktree_path {
        task.control.progress("Creating linked review worktree…");
        task.run(&["worktree", "add", "-B", branch, "--", path, expected])?;
        verify_opened_worktree(task, path, &format!("Checked out {branch} in {path}."))
    } else {
        task.control.progress("Checking out review branch…");
        task.run(&["switch", "-C", branch, expected])?;
        Ok(Success::new(format!("Checked out {branch}.")))
    }
}

fn ensure_branch_unoccupied(
    task: &Task<'_>,
    branch: &str,
    allow_current: bool,
) -> Result<(), Problem> {
    let (trees, _) = list_worktrees(task)?;
    for wt in &trees.worktrees {
        if wt.branch == branch && !(allow_current && wt.path == task.id.root.path) {
            return Err(Problem::new(format!(
                "Branch {branch} is already checked out in {}. Choose another branch name or open that worktree.",
                wt.path
            )));
        }
    }
    Ok(())
}

fn existing_local_branch_oid(task: &Task<'_>, branch: &str) -> Result<Option<String>, Problem> {
    let full = format!("refs/heads/{branch}");
    let bytes = complete(
        &task.read,
        &[
            "for-each-ref",
            "--count=1",
            "--format=%(objectname)",
            "--",
            &full,
        ],
        128,
    )?;
    let trimmed = bytes.strip_suffix(b"\n").unwrap_or(&bytes);
    if trimmed.is_empty() {
        Ok(None)
    } else {
        Ok(Some(
            std::str::from_utf8(trimmed)
                .map_err(|_| Problem::invalid())?
                .to_owned(),
        ))
    }
}
