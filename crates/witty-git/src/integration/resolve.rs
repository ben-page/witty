//! Reconstruct worktree evidence before every save and again after an external tool.
//! Stage selection, editing the working copy and resolving the index are separate actions.

use super::{display, index::Stages, operation, tool, working::Working};
use crate::read::literal;
use crate::write::Task;
use std::fmt::Write as _;
use std::path::Path;
use witty_core::git::{
    explore::GITLINK,
    integration::{Body, Details, MAX_RESULT, Ongoing, Resolution, Side, Ticket},
    write::{Preview as Plan, Problem, Success},
};

struct Conflict {
    guard: Ticket,
    stages: Stages,
    working: Working,
    ongoing: Ongoing,
}

fn field(bytes: &mut Vec<u8>, data: &[u8]) {
    bytes.extend(data.len().to_le_bytes());
    bytes.extend(data);
}

impl Conflict {
    fn inspect(task: &Task<'_>, path: &[u8]) -> Result<Self, Problem> {
        let stages = Stages::read(&task.read, path)?;
        let ongoing = operation(&task.read, task.id, Some(path)).ok_or_else(Problem::stale)?;
        let mut proof = Vec::new();
        let board = &task.basis.board;
        field(
            &mut proof,
            board.head.as_deref().unwrap_or_default().as_bytes(),
        );
        field(
            &mut proof,
            board
                .walk
                .tips
                .branch
                .as_deref()
                .unwrap_or_default()
                .as_bytes(),
        );
        field(&mut proof, &ongoing.stamp);
        field(
            &mut proof,
            ongoing.target.as_deref().unwrap_or_default().as_bytes(),
        );
        field(&mut proof, &stages.records);
        let working = Working::read(
            Path::new(&task.id.root.path),
            path,
            stages.gitlink(),
            &mut proof,
        )?;
        let guard = Ticket {
            path: path.to_vec(),
            proof,
        };
        Ok(Self {
            guard,
            stages,
            working,
            ongoing,
        })
    }

    fn checked(task: &Task<'_>, ticket: &Ticket) -> Result<Self, Problem> {
        super::review::unlocked(task)?;
        let Some((_, known)) = &task.basis.ticket else {
            return Err(Problem::stale());
        };
        if known.as_ref() != ticket {
            return Err(Problem::stale());
        }
        let current = Self::inspect(task, &ticket.path)?;
        if current.guard != *ticket {
            return Err(Problem::stale());
        }
        Ok(current)
    }

    fn check_action(&self, action: &Resolution) -> Result<(), Problem> {
        if self.stages.gitlink() {
            if let Resolution::MarkLink(side) = action
                && self
                    .stages
                    .side(*side)
                    .is_none_or(|entry| entry.mode == GITLINK)
            {
                return Ok(());
            }
            return Err(Problem::new(
                "Choose a reviewed submodule pointer. Its checkout remains unchanged.",
            ));
        }
        let valid = match action {
            Resolution::Take(_) | Resolution::Mark => true,
            Resolution::Save(text) => {
                matches!(self.working.body, Body::Text(_))
                    && text.len() <= MAX_RESULT
                    && !text.contains('\0')
            }
            Resolution::Tool => {
                matches!(self.working.body, Body::Text(_))
                    && self.stages.entries[1..].iter().all(|source| {
                        source
                            .as_ref()
                            .is_some_and(|entry| matches!(entry.mode, 0o100_644 | 0o100_755))
                    })
            }
            Resolution::MarkLink(_) => false,
        };
        if valid {
            Ok(())
        } else {
            Err(Problem::invalid())
        }
    }

    fn description(&self) -> String {
        let mut text = display(&self.guard.path);
        for (role, source) in ["Base", "Current", "Incoming"]
            .iter()
            .zip(&self.stages.entries)
        {
            if let Some(entry) = source {
                let _ = write!(text, "\n{role}   {:06o}  {}", entry.mode, entry.oid);
            } else {
                let _ = write!(text, "\n{role}   absent");
            }
        }
        text
    }
}

pub(super) fn open(task: &Task<'_>, path: &[u8]) -> Result<Details, Problem> {
    let current = Conflict::inspect(task, path)?;
    Ok(Details {
        guard: current.guard,
        label: display(path),
        head: task.basis.board.head.clone(),
        ongoing: current.ongoing,
        stages: current.stages.sources(&task.read)?,
        working: current.working.body,
    })
}

pub(super) fn prepare(
    task: &Task<'_>,
    ticket: &Ticket,
    action: &Resolution,
) -> Result<Plan, Problem> {
    let current = Conflict::checked(task, ticket)?;
    current.check_action(action)?;
    let mut proof = current.guard.proof.clone();
    let (title, effect, destructive) = match action {
        Resolution::Save(text) => {
            field(&mut proof, text.as_bytes());
            (
                "Save edited result",
                "Replace this working file with the edited text. Its unmerged index entries remain.",
                true,
            )
        }
        Resolution::Take(side) if current.stages.side(*side).is_none() => (
            "Accept deletion",
            "Delete this working file. Mark its deletion separately to resolve the conflict.",
            true,
        ),
        Resolution::Take(side) => (
            if *side == Side::Current {
                "Take current side"
            } else {
                "Take incoming side"
            },
            "Replace the working file, including its mode. Local edits will be lost. The index stays unmerged.",
            true,
        ),
        Resolution::Mark => (
            "Mark resolved",
            "Stage the current file or deletion. This replaces all unmerged entries, even if the file still contains conflict markers.",
            false,
        ),
        Resolution::MarkLink(side) => (
            if *side == Side::Current {
                "Stage current pointer"
            } else {
                "Stage incoming pointer"
            },
            "Replace the unmerged entries with the selected submodule pointer or deletion. Keep the nested checkout unchanged.",
            false,
        ),
        Resolution::Tool => {
            field(&mut proof, &tool::configuration(task)?);
            (
                "Run merge tool",
                "Run the configured Git merge tool and filters on private copies. A successful result replaces the working file and leaves the index unmerged.",
                true,
            )
        }
    };
    Ok(Plan {
        title: title.into(),
        confirm: title.into(),
        description: format!("{}\n\n{effect}", current.description()),
        destructive,
        proof,
        ..Plan::default()
    })
}

pub(super) fn apply(
    task: &Task<'_>,
    ticket: &Ticket,
    action: &Resolution,
) -> Result<Success, Problem> {
    let current = Conflict::checked(task, ticket)?;
    current.check_action(action)?;
    let path = literal(&ticket.path)?;
    task.read.remaining()?;
    match action {
        Resolution::Save(text) => current.working.save(text.as_bytes())?,
        Resolution::Take(side) => {
            if current.stages.side(*side).is_some() {
                let arg = if *side == Side::Current {
                    "--ours"
                } else {
                    "--theirs"
                };
                task.paths(&["restore", "--worktree", arg, "--"], &[path], &[])?;
            } else if current.working.body != Body::Deleted {
                std::fs::remove_file(&current.working.path)
                    .map_err(|_| Problem::new("Git could not remove the selected working file."))?;
            }
        }
        Resolution::Mark => {
            task.paths(&["add", "--"], &[path], &[])?;
        }
        Resolution::MarkLink(side) => {
            let input = pointer(&current.stages, &ticket.path, *side)?;
            task.paths(&["update-index", "-z", "--index-info"], &[], &input)?;
        }
        Resolution::Tool => {
            let Body::Text(text) = &current.working.body else {
                return Err(Problem::invalid());
            };
            let bytes = tool::run(task, &current.stages.records, path, text.as_bytes())?;
            crate::identity::check(&task.id.root.path, task.id)?;
            let tips = task.read.head_state()?;
            if tips.head != task.basis.board.head
                || tips.branch != task.basis.board.walk.tips.branch
            {
                return Err(Problem::stale());
            }
            let after = Conflict::checked(task, ticket)?;
            after.working.save(&bytes)?;
        }
    }
    if matches!(action, Resolution::Mark | Resolution::MarkLink(_)) {
        let out = task
            .read
            .paths(&["ls-files", "--unmerged", "-z", "--"], &[path], 1, false)?;
        if !out.bytes.is_empty() || out.cut {
            return Err(Problem::uncertain(
                "The selected path still has unmerged entries. Refresh to inspect it.",
            ));
        }
        Ok(Success::new("Marked resolved"))
    } else {
        Ok(Success::new(
            "Working result saved. Review it before marking resolved.",
        ))
    }
}

fn pointer(stages: &Stages, path: &[u8], side: Side) -> Result<Vec<u8>, Problem> {
    let len = stages
        .entries
        .iter()
        .flatten()
        .next()
        .ok_or_else(Problem::invalid)?
        .oid
        .len();
    let mut input = format!("0 {}\t", "0".repeat(len)).into_bytes();
    input.extend(path);
    input.push(0);
    if let Some(entry) = stages.side(side) {
        input.extend(format!("160000 {}\t", entry.oid).as_bytes());
        input.extend(path);
        input.push(0);
    }
    Ok(input)
}
