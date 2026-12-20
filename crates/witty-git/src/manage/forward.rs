//! An inactive branch moves only from its expected old tip, without a checkout.
use super::{
    checked::{self, Reference, reference},
    complete, plan,
};
use crate::write::Task;
use witty_core::git::{
    RefKind::{Branch, RemoteBranch},
    write::{Preview as Plan, Problem},
};

fn forward_refs<'a>(
    task: &'a Task<'_>,
    local: u32,
    remote: u32,
) -> Result<(Reference<'a>, Reference<'a>), Problem> {
    super::idle(task)?;
    let branch = reference(task, local, &[Branch])?;
    branch.available(task, false)?;
    branch.mutable(&task.read)?;
    let target = reference(task, remote, &[RemoteBranch])?;
    Ok((branch, target))
}

pub(super) fn prepare(task: &Task<'_>, local: u32, remote: u32) -> Result<Plan, Problem> {
    let run = &task.read;
    let (branch, target) = forward_refs(task, local, remote)?;
    checked::commit(run, target.oid)?;
    if branch.oid == target.oid {
        return Err(Problem::new("The branch is already up to date."));
    }
    complete(
        run,
        &["merge-base", "--is-ancestor", branch.oid, target.oid],
        128,
    )
    .map_err(|_| Problem::new("Git could not verify a fast-forward. Check the branch history."))?;
    Ok(plan(
        "Fast-forward branch",
        "Fast-forward",
        format!(
            "Advance {} from {} to {} at {}. The current checkout and working files will stay unchanged.",
            branch.full, branch.oid, target.full, target.oid
        ),
        false,
    ))
}

pub(super) fn apply(task: &Task<'_>, local: u32, remote: u32) -> Result<(), Problem> {
    let (branch, target) = forward_refs(task, local, remote)?;
    task.run(&[
        "update-ref",
        "--no-deref",
        "-m",
        "Witty fast-forward",
        "--",
        &branch.full,
        target.oid,
        branch.oid,
    ])?;
    Ok(())
}
