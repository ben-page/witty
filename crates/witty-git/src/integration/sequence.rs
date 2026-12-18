//! Start or resume one reviewed integration. Re-read the actual state even
//! after Git exits unsuccessfully, including a stop at the next conflict.

use super::{ignored, review};
use crate::write::Task;
use std::ffi::OsString;
use std::fmt::Write as _;
use witty_core::git::{
    integration::{Action, Kind, Mode, Ongoing, Request, Start},
    write::{Preview as Plan, Problem, Success},
};

fn current(task: &Task<'_>, action: Action) -> Result<&'static str, Problem> {
    let state = task
        .basis
        .board
        .ongoing
        .as_ref()
        .filter(|s| s.permits(action))
        .ok_or_else(Problem::invalid)?;
    match state.kind {
        Kind::Merge => Ok("merge"),
        Kind::Rebase => Ok("rebase"),
        Kind::Revert => Ok("revert"),
        Kind::CherryPick => Ok("cherry-pick"),
        Kind::Squash | Kind::Stash | Kind::Unmerged | Kind::Unsupported => Err(Problem::invalid()),
    }
}

fn check_start(task: &Task<'_>, start: &Start) -> Result<(), Problem> {
    if !start.valid() {
        return Err(Problem::invalid());
    }
    let board = &task.basis.board;
    if board.ongoing.is_some() {
        return Err(Problem::new(
            "Finish the current operation before starting another.",
        ));
    }
    if start.mode == Mode::Rebase
        && let Some(name) = board.walk.tips.branch.as_deref()
    {
        let branch = name
            .strip_prefix("refs/heads/")
            .ok_or_else(Problem::invalid)?;
        if task.read.protected(branch)? {
            return Err(Problem::new(
                "This branch is protected against rebasing. Choose a different branch.",
            ));
        }
    }
    Ok(())
}

pub(super) fn prepare(task: &Task<'_>, request: &Request) -> Result<Plan, Problem> {
    let (mut description, proof) = review::checked(task)?;
    let (title, effect, destructive) = match request {
        Request::Start(start) => {
            check_start(task, start)?;
            review::targets(task, start, &mut description)?;
            let (name, effect) = match start.mode {
                Mode::Merge => (
                    "Merge",
                    "Fast-forward if possible, otherwise create a merge commit.",
                ),
                Mode::FastForward => (
                    "Fast-forward",
                    "Advance HEAD only if a merge commit is unnecessary.",
                ),
                Mode::Squash => (
                    "Squash merge",
                    "Combine into the index for a separate commit. Git offers no squash abort.",
                ),
                Mode::Rebase => (
                    "Rebase",
                    "Replay this branch on the chosen revision. This rewrites local commit IDs.",
                ),
                Mode::CherryPick => (
                    "Cherry-pick",
                    "Apply the selected changes in order as new commits.",
                ),
                Mode::Revert => (
                    "Revert",
                    "Undo the selected changes in order as new commits.",
                ),
            };
            (name.to_owned(), effect, start.mode == Mode::Rebase)
        }
        Request::Transition(action) => {
            let command = current(task, *action)?;
            let state = task
                .basis
                .board
                .ongoing
                .as_ref()
                .ok_or_else(Problem::stale)?;
            ignored::transition(task, state, *action)?;
            if state.kind == Kind::Rebase {
                review::rebase(
                    task,
                    state.rebase.as_deref().ok_or_else(Problem::stale)?,
                    &mut description,
                )?;
                if *action != Action::Abort {
                    review::updates(task, &mut description)?;
                    description.push_str("\nFinishing the rebase rewrites local commit IDs.");
                }
            }
            describe(state, &mut description);
            let (verb, effect) = match action {
                Action::Continue => (
                    "Continue",
                    "Use the staged resolution and Git's prepared message, then resume any pending steps.",
                ),
                Action::Skip => (
                    "Skip",
                    "Discard the current step and its edits, then resume any pending steps.",
                ),
                Action::Abort => (
                    "Abort",
                    "Ask Git to restore the pre-operation state. Resolution work and local edits may be lost.",
                ),
            };
            (
                format!("{verb} {command}"),
                effect,
                *action != Action::Continue || state.kind == Kind::Rebase,
            )
        }
        Request::Open(_) | Request::Resolve(_, _) => return Err(Problem::invalid()),
    };
    let _ = write!(
        description,
        "\n\n{effect}\nGit can run hooks, filters and configured sequencer commands."
    );
    Ok(Plan {
        confirm: title.clone(),
        title,
        description,
        destructive,
        proof,
        ..Plan::default()
    })
}

fn describe(state: &Ongoing, text: &mut String) {
    if let Some(oid) = &state.target {
        let _ = write!(text, "\nCurrent revision   {oid}");
    }
    if let Some((step, total)) = state.progress {
        let _ = write!(text, "\nStep {step} of {total}");
    }
    if let Some(left) = state.remaining {
        let _ = write!(text, "\nRemaining steps   {left}");
    }
}

fn args(start: &Start) -> Vec<OsString> {
    let options: &[&str] = match start.mode {
        Mode::Merge => &[
            "merge",
            "--ff",
            "--no-edit",
            "--no-autostash",
            "--no-overwrite-ignore",
        ],
        Mode::FastForward => &[
            "merge",
            "--ff-only",
            "--no-edit",
            "--no-autostash",
            "--no-overwrite-ignore",
        ],
        Mode::Squash => &[
            "merge",
            "--ff",
            "--squash",
            "--no-commit",
            "--no-autostash",
            "--no-overwrite-ignore",
        ],
        Mode::Rebase => &[
            "rebase",
            "--no-autostash",
            "--no-update-refs",
            "--no-rebase-merges",
            "--no-fork-point",
            "--no-autosquash",
        ],
        Mode::CherryPick => &["cherry-pick", "--no-edit", "--no-walk=unsorted"],
        Mode::Revert => &["revert", "--no-edit", "--no-walk=unsorted"],
    };
    // A gitlink selection changes only the outer index. Never check out a
    // nested worktree implicitly, even when recursion is enabled globally.
    let mut args: Vec<OsString> = vec!["-c".into(), "submodule.recurse=false".into()];
    args.extend(options.iter().map(OsString::from));
    if let Some(parent) = start.mainline {
        args.push("--mainline".into());
        args.push(parent.to_string().into());
    }
    args.push("--".into());
    args.extend(start.targets.iter().map(OsString::from));
    args
}

pub(super) fn apply(task: &Task<'_>, request: &Request) -> Result<Success, Problem> {
    let outcome = match request {
        Request::Start(start) => task.git(&args(start), &[], &[], &[0]),
        Request::Transition(action) => {
            let verb = match action {
                Action::Continue => "--continue",
                Action::Skip => "--skip",
                Action::Abort => "--abort",
            };
            task.run(&[
                "-c",
                "submodule.recurse=false",
                current(task, *action)?,
                verb,
            ])
        }
        Request::Open(_) | Request::Resolve(_, _) => return Err(Problem::invalid()),
    };
    let after = review::status(task).map_err(|_|Problem::uncertain(
        "Git ran but its final state could not be verified. Inspect the worktree before retrying."))?;
    if let Err(error) = outcome {
        if !error.uncertain
            && after.files.iter().any(|file| file.conflict)
            && after.ongoing != task.basis.board.ongoing
        {
            return Err(Problem::new(
                "Git paused for conflicts. Review the unmerged files in Working Copy.",
            ));
        }
        return Err(error);
    }
    let mut success = Success::new(if let Some(state) = &after.ongoing {
        if state.kind == Kind::Squash {
            "Squash ready for review and commit"
        } else {
            "Git paused. Review the current operation."
        }
    } else {
        "Git operation finished"
    });
    if let Some(ongoing) = &after.ongoing {
        describe(ongoing, &mut success.detail);
    }
    if after.head != task.basis.board.head {
        success.commit = after.head;
    }
    Ok(success)
}
