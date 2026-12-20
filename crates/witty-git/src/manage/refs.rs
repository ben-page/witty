//! Ref edits, safe switching and the per-repository protection preference.

use super::{
    checked::{self, Reference, reference},
    clean, complete, details, plan,
};
use crate::write::Task;
use witty_core::git::{
    RefKind::{Branch, RemoteBranch, Tag as TagRef},
    manage::{Details, MESSAGE_BYTES, Request, Tag},
    write::{Prepared, Preview as Plan, Problem, Success},
};

pub(super) fn prepare(task: &Task<'_>, request: &Request) -> Result<Prepared, Problem> {
    let run = &task.read;
    let p = match request {
        Request::Branch { name, at, switch } => {
            checked::new_name(run, "heads", name)?;
            checked::commit(run, at)?;
            let effect = if *switch {
                clean(task)?;
                " and switch this checkout to it"
            } else {
                ""
            };
            plan(
                "Create branch",
                "Create",
                format!("Create {name} at {at}{effect}."),
                false,
            )
        }
        Request::Rename { row, name } => {
            let old = reference(task, *row, &[Branch])?;
            old.mutable(run)?;
            old.available(task, true)?;
            checked::new_name(run, "heads", name)?;
            plan(
                "Rename branch",
                "Rename",
                format!(
                    "Rename {} at {} to {name}. Git moves its tracking configuration and updates the current branch if checked out.",
                    old.full, old.oid
                ),
                false,
            )
        }
        Request::Switch(row) => {
            let to = reference(task, *row, &[Branch])?;
            to.available(task, false)?;
            to.unambiguous(run)?;
            clean(task)?;
            plan(
                "Switch branch",
                "Switch",
                format!(
                    "Check out {} at {} and update the working files.",
                    to.full, to.oid
                ),
                false,
            )
        }
        Request::Detach(at) => {
            checked::commit(run, at)?;
            clean(task)?;
            plan(
                "Detach HEAD",
                "Detach",
                format!("Check out {at}. New commits will have no branch until you create one."),
                false,
            )
        }
        Request::Track { local, remote } => {
            let branch = reference(task, *local, &[Branch])?;
            branch.available(task, true)?;
            let upstream = reference(task, *remote, &[RemoteBranch])?;
            let old = if branch.upstream.is_empty() {
                "none"
            } else {
                &branch.upstream
            };
            plan(
                "Set upstream",
                "Track",
                format!(
                    "Change the upstream of {} at {} from {old} to {} at {}. This edits local tracking configuration.",
                    branch.full, branch.oid, upstream.full, upstream.oid
                ),
                false,
            )
        }
        Request::Checkout { remote, name } => {
            let upstream = reference(task, *remote, &[RemoteBranch])?;
            checked::new_name(run, "heads", name)?;
            clean(task)?;
            plan(
                "Check out remote branch",
                "Check out",
                format!(
                    "Create and switch to {name} at {}. It will track {}.",
                    upstream.oid, upstream.full
                ),
                false,
            )
        }
        Request::InspectTag(row) => return inspect_tag(task, *row),
        Request::FastForward { local, remote } => super::forward::prepare(task, *local, *remote)?,
        Request::Tag { name, at, tag } => tag_plan(task, name, at, tag)?,
        Request::Delete(row) => delete_plan(task, *row)?,
        Request::Protect { row, enabled } => return protection(task, *row, *enabled),
        _ => return Err(Problem::invalid()),
    };
    Ok(Prepared::Confirm(p))
}

fn inspect_tag(task: &Task<'_>, row: u32) -> Result<Prepared, Problem> {
    let tag = reference(task, row, &[TagRef])?;
    let text = if complete(&task.read, &["cat-file", "-t", tag.oid], 32)? == b"tag\n" {
        let out = task
            .read
            .run(&["cat-file", "tag", tag.oid], MESSAGE_BYTES)?;
        let mut text = out
            .bytes
            .split(|b| *b == b'\n')
            .map(crate::parse::label)
            .collect::<Vec<_>>()
            .join("\n");
        if witty_core::truncate_bytes(&mut text, MESSAGE_BYTES - "…".len()) || out.cut {
            text.push('…');
        }
        text
    } else {
        format!("Lightweight tag at {}", tag.oid)
    };
    Ok(details(Details::Tag { row, text }))
}

fn tag_plan(task: &Task<'_>, name: &str, at: &str, tag: &Tag) -> Result<Plan, Problem> {
    checked::new_name(&task.read, "tags", name)?;
    checked::commit(&task.read, at)?;
    let format = match tag {
        Tag::Lightweight => "lightweight",
        Tag::Annotated(text) | Tag::Signed(text) => {
            if text.trim().is_empty() || text.len() > MESSAGE_BYTES || text.contains('\0') {
                return Err(Problem::new(
                    "Enter an annotation within the message limit.",
                ));
            }
            if matches!(tag, Tag::Signed(_)) {
                "signed annotated"
            } else {
                "annotated"
            }
        }
    };
    Ok(plan(
        "Create tag",
        "Create tag",
        format!("Create the {format} tag refs/tags/{name} on {at}."),
        false,
    ))
}

fn delete_plan(task: &Task<'_>, row: u32) -> Result<Plan, Problem> {
    let target = reference(task, row, &[Branch, RemoteBranch, TagRef])?;
    let loss = match target.kind {
        Branch => {
            target.available(task, false)?;
            target.mutable(&task.read)?;
            let head = task.basis.board.head.as_deref().unwrap_or("HEAD");
            if complete(
                &task.read,
                &["merge-base", "--is-ancestor", target.oid, head],
                128,
            )
            .is_err()
            {
                return Err(Problem::new(
                    "The branch could not be verified as merged into HEAD. Merge it before deleting.",
                ));
            }
            "The branch, its reflog and tracking configuration will be removed."
        }
        RemoteBranch => {
            "Only the local tracking ref will be removed. Fetch can recreate it. The remote branch will remain."
        }
        TagRef => {
            "The local tag will be removed, including its link to any annotation or signature."
        }
        _ => return Err(Problem::invalid()),
    };
    let mut p = plan(
        "Delete local ref",
        "Delete",
        format!("Delete {} at {}. {loss}", target.full, target.oid),
        true,
    );
    p.proof = target.upstream.into_bytes();
    Ok(p)
}

fn protection(task: &Task<'_>, row: u32, enabled: Option<bool>) -> Result<Prepared, Problem> {
    let target = reference(task, row, &[Branch])?;
    let old = task.read.protected(target.name)?;
    let Some(value) = enabled else {
        return Ok(details(Details::Protection {
            name: target.name.into(),
            enabled: old,
        }));
    };
    if value == old {
        return Err(Problem::stale());
    }
    let verb = if value { "Protect" } else { "Unprotect" };
    Ok(Prepared::Confirm(plan(
        "Branch protection",
        verb,
        format!(
            "{verb} {} at {} in Witty. This edits a local preference shared by linked worktrees. \
             Protection blocks renaming, deleting, amending and rebasing this branch. \
             It also blocks force pushes and remote deletions for the same branch name. \
             External Git commands are unaffected.",
            target.full, target.oid
        ),
        !value,
    )))
}

pub(super) fn apply(task: &Task<'_>, request: &Request) -> Result<Success, Problem> {
    let result = match request {
        Request::Branch { name, at, switch } => {
            if *switch {
                create_and_switch(task, name, at)?;
            } else {
                task.run(&["branch", "--no-track", "--", name, at])?;
            }
            "Branch created"
        }
        Request::Rename { row, name } => {
            let old = reference(task, *row, &[Branch])?;
            task.run(&["branch", "--move", "--", old.name, name])?;
            "Branch renamed"
        }
        Request::Switch(row) => {
            let to = reference(task, *row, &[Branch])?;
            task.run(&[
                "switch",
                "--no-guess",
                "--no-recurse-submodules",
                "--no-overwrite-ignore",
                "--",
                to.name,
            ])?;
            "Branch switched"
        }
        Request::Detach(at) => {
            task.run(&[
                "switch",
                "--detach",
                "--no-recurse-submodules",
                "--no-overwrite-ignore",
                "--",
                at,
            ])?;
            "Detached HEAD"
        }
        Request::Track { local, remote } => {
            let branch = reference(task, *local, &[Branch])?;
            let upstream = reference(task, *remote, &[RemoteBranch])?;
            task.run(&[
                "branch",
                &format!("--set-upstream-to={}", upstream.full),
                "--",
                branch.name,
            ])?;
            "Upstream updated"
        }
        Request::Checkout { remote, name } => {
            let upstream = reference(task, *remote, &[RemoteBranch])?;
            task.run(&[
                "switch",
                "--no-guess",
                "--no-recurse-submodules",
                "--no-overwrite-ignore",
                "--track",
                "--create",
                name,
                "--",
                &upstream.full,
            ])?;
            "Tracking branch checked out"
        }
        Request::Tag { name, at, tag } => {
            create_tag(task, name, at, tag)?;
            "Tag created"
        }
        Request::FastForward { local, remote } => {
            super::forward::apply(task, *local, *remote)?;
            "Branch fast-forwarded"
        }
        Request::Delete(row) => {
            let target = reference(task, *row, &[Branch, RemoteBranch, TagRef])?;
            delete(task, &target)?;
            "Local ref deleted"
        }
        Request::Protect {
            row,
            enabled: Some(enabled),
        } => {
            let target = reference(task, *row, &[Branch])?;
            task.run(&[
                "config",
                "--local",
                "--no-includes",
                "--type=bool",
                &format!("witty-branch.{}.protected", target.name),
                &enabled.to_string(),
            ])?;
            "Branch protection updated"
        }
        _ => return Err(Problem::invalid()),
    };
    Ok(Success::new(result))
}

pub(super) fn create_and_switch(task: &Task<'_>, name: &str, at: &str) -> Result<(), Problem> {
    task.run(&[
        "switch",
        "--no-guess",
        "--no-recurse-submodules",
        "--no-overwrite-ignore",
        "--no-track",
        "--create",
        name,
        "--",
        at,
    ])?;
    Ok(())
}

fn create_tag(task: &Task<'_>, name: &str, at: &str, tag: &Tag) -> Result<(), Problem> {
    match tag {
        Tag::Lightweight => {
            task.run(&["tag", "--no-sign", "--", name, at])?;
        }
        Tag::Annotated(text) | Tag::Signed(text) => {
            let sign = if matches!(tag, Tag::Signed(_)) {
                "--sign"
            } else {
                "--no-sign"
            };
            task.paths(
                &["tag", "--annotate", sign, "--file=-", "--", name, at],
                &[],
                text.as_bytes(),
            )?;
        }
    }
    Ok(())
}

fn delete(task: &Task<'_>, target: &Reference<'_>) -> Result<(), Problem> {
    if target.kind == Branch {
        // Git's branch command also enforces occupancy and checks its upstream.
        task.run(&["branch", "--delete", "--", target.name])?;
    } else {
        task.run(&[
            "update-ref",
            "--no-deref",
            "-d",
            "--",
            &target.full,
            target.oid,
        ])?;
    }
    Ok(())
}
