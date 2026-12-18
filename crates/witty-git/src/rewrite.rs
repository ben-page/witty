//! Interactive rebase. The `range` reader verifies topology and membership.
//! The `sequence` compiler starts an ordinary Git rebase after confirmation.
mod range;
mod sequence;

use crate::{
    integration::{self, ignored, review},
    manage::{clean, idle},
    recovery::{backup_ref, save_tip},
    write::Task,
};
use std::fmt::Write as _;
use witty_core::git::{
    integration::Kind,
    rewrite::{Details, Plan, Request},
    write::{self, Prepared, Preview, Problem, Success},
};

fn checked<'a>(task: &'a Task<'_>) -> Result<&'a str, Problem> {
    idle(task)?;
    let board = &task.basis.board;
    let branch = board
        .walk
        .tips
        .branch
        .as_deref()
        .and_then(|full| full.strip_prefix("refs/heads/"))
        .ok_or_else(|| Problem::new("Check out a local branch to rewrite history."))?;
    if task.read.protected(branch)? {
        return Err(Problem::new(
            "This branch is protected against rebasing. Choose a different branch.",
        ));
    }
    if board.walk.tips.shallow {
        return Err(Problem::new(
            "Fetch the complete history before rewriting a shallow checkout.",
        ));
    }
    board
        .head
        .as_deref()
        .ok_or_else(|| Problem::new("Create the first commit before rewriting history."))
}

pub(crate) fn prepare(task: &Task<'_>, request: &Request) -> Result<Prepared, Problem> {
    let head = checked(task)?;
    let plan = match request {
        Request::Inspect(first) => {
            let rows = range::read(task, head, first)?;
            return Ok(Prepared::Details(write::Details::Rewrite(Box::new(rows))));
        }
        Request::Start(plan) => plan,
    };
    if head != plan.head {
        return Err(Problem::stale());
    }
    let rows = range::read(task, head, &plan.first)?;
    rows.validate(plan)?;
    clean(task)?;
    let (mut description, proof) = review::checked(task)?;
    if let Some(target) = &plan.onto {
        range::destination(task, target, head, &rows)?;
    }
    let onto = plan.onto.as_deref().or(rows.base.as_deref());
    if let Some(base) = onto {
        integration::guard_ignored(task, Some(head), base)?;
    }
    ignored::Paths::read(task)?.replay(task, head, rows.base.as_deref())?;
    let _ = write!(
        description,
        "\nOriginal tip   {head}\nRecovery ref   {}\nNew base   {}\n",
        backup_ref(head),
        onto.unwrap_or("Root commit")
    );
    summarize(&mut description, plan, &rows)?;
    Ok(Prepared::Confirm(Preview {
        title: "Interactive rebase".into(),
        confirm: "Rewrite history".into(),
        description,
        destructive: true,
        proof,
        ..Preview::default()
    }))
}

fn summarize(text: &mut String, plan: &Plan, rows: &Details) -> Result<(), Problem> {
    text.push_str("\nGit rewrites local commit IDs and removes original signatures. Coordinate with collaborators before changing published history. The recovery ref saves committed history only. Hooks and filters can run.\n");
    if rows.commits.iter().any(|c| c.parents.len() > 1) {
        text.push_str("\nGit will recreate merges in their original order. You may need to repeat conflict resolutions or manual merge changes.\n");
    }
    for (index, step) in plan.steps.iter().enumerate() {
        let row = rows
            .commits
            .iter()
            .find(|c| c.oid == step.oid)
            .ok_or_else(Problem::invalid)?;
        let action = if row.parents.len() > 1 {
            "Merge".into()
        } else {
            format!("{:?}", step.action)
        };
        let _ = write!(
            text,
            "\n{}. {action}   {}   {}",
            index + 1,
            step.oid,
            crate::parse::label(row.message.lines().next().unwrap_or("").as_bytes())
        );
        if step.action.needs_message() {
            let _ = write!(
                text,
                "\n    New message\n    {}\n",
                step.message.replace('\n', "\n    ")
            );
        }
    }
    Ok(())
}

pub(crate) fn apply(task: &Task<'_>, request: &Request, _: &Preview) -> Result<Success, Problem> {
    let Request::Start(plan) = request else {
        return Err(Problem::invalid());
    };
    let head = checked(task)?;
    let rows = range::read(task, head, &plan.first)?;
    rows.validate(plan)?;
    save_tip(task, head)?;
    let recovery = format!("Original tip   {head}\nRecovery ref   {}", backup_ref(head));
    let result = sequence::start(task, plan, &rows);
    let after = review::status(task).map_err(|_| {
        Problem::uncertain(format!("Inspect the checkout before retrying.\n{recovery}"))
    })?;
    let paused = after
        .ongoing
        .as_ref()
        .is_some_and(|state| state.kind == Kind::Rebase);
    if let Err(mut error) = result {
        if paused && !error.uncertain && after.files.iter().any(|file| file.conflict) {
            error.message = "Rebase paused for conflicts. Resolve files in Working Copy, then continue or abort the rebase.".into();
        }
        let _ = write!(error.message, "\n{recovery}");
        return Err(error);
    }
    let mut outcome = Success::new(if paused {
        "Rebase paused for editing. Amend or split the commit, then continue or abort."
    } else {
        "Interactive rebase complete"
    });
    outcome.detail = recovery;
    outcome.commit = after.head;
    Ok(outcome)
}
