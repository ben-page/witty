//! Explicit destinations and checks for editing a linked registration.
//! The `member` module verifies the checkout belongs to this common directory.

use super::{
    checked::{self, reference},
    destination, member, plan,
};
use crate::{parse, read::RECORD_BYTES, write::Task};
use std::fmt::Write as _;
use std::path::Path;
use witty_core::git::{
    RefKind::{Branch, RemoteBranch},
    Snapshot, Worktree, label_control,
    manage::{NAME_BYTES, Request, Tree},
    write::{Preview as Plan, Problem, Success},
};

pub(crate) fn list(task: &Task<'_>) -> Result<(Snapshot, Vec<u8>), Problem> {
    let output = task.read.run(
        &["worktree", "list", "--porcelain", "-z", "--expire=now"],
        RECORD_BYTES,
    )?;
    let mut current = Snapshot::default();
    parse::worktrees(&mut current, &output);
    if current.incomplete || current.worktrees.is_empty() || !output.bytes.ends_with(b"\0\0") {
        return Err(Problem::new(
            "Git could not return a complete worktree list.",
        ));
    }
    Ok((current, output.bytes))
}

fn target<'a>(task: &'a Task<'_>, row: u32) -> Result<&'a Worktree, Problem> {
    task.basis
        .board
        .worktrees
        .get(row as usize)
        .filter(|w| row > 0 && !w.prunable)
        .ok_or_else(Problem::invalid)
}

pub(crate) fn new_folder(task: &Task<'_>, path: &str) -> Result<Vec<u8>, Problem> {
    let folder = Path::new(path);
    if folder.starts_with(&task.id.common.path) || folder.starts_with(&task.id.git_dir.path) {
        return Err(Problem::invalid());
    }
    let proof = destination(path)?;
    let (latest, _) = list(task)?;
    if latest.worktrees.iter().any(|w| w.path == path) {
        return Err(Problem::new(
            "That path is still registered as a worktree. Review the worktree list first.",
        ));
    }
    Ok(proof)
}

pub(super) fn add(
    task: &Task<'_>,
    row: u32,
    path: &str,
    local: Option<&str>,
) -> Result<Plan, Problem> {
    let proof = new_folder(task, path)?;
    let from = reference(
        task,
        row,
        if local.is_some() {
            &[Branch, RemoteBranch]
        } else {
            &[Branch]
        },
    )?;
    let description = if let Some(name) = local {
        checked::new_name(&task.read, "heads", name)?;
        if from.kind == RemoteBranch {
            format!(
                "Check out a new local branch {name} at {} in {path}. It will track {}.",
                from.oid, from.full
            )
        } else {
            format!(
                "Create local branch {name} from {} at {} and check it out in {path}.",
                from.full, from.oid
            )
        }
    } else {
        from.available(task, false)?;
        from.unambiguous(&task.read)?;
        format!(
            "Check out {} at {} in {path}. This branch will be in use there.",
            from.full, from.oid
        )
    };
    let mut p = plan("Create linked worktree", "Create", description, false);
    p.proof = proof;
    Ok(p)
}

// A linked HEAD and its private reflog disappear with the checkout. Only a
// local branch or tag provides a durable name independent of remote pruning.
fn keep_tip(task: &Task<'_>, tip: &str) -> Result<(), Problem> {
    let keep = task.read.run(
        &[
            "for-each-ref",
            "--count=1",
            "--format=%(refname)",
            "--contains",
            tip,
            "refs/heads/",
            "refs/tags/",
        ],
        RECORD_BYTES,
    )?;
    if keep.cut || keep.bytes.is_empty() {
        return Err(Problem::new(
            "This worktree holds a commit without a local branch or tag. Create a branch or tag at its HEAD before removing it.",
        ));
    }
    Ok(())
}

pub(super) fn edit(task: &Task<'_>, row: u32, action: &Tree) -> Result<Plan, Problem> {
    let w = target(task, row)?;
    let (current, mut proof) = list(task)?;
    let i = row as usize;
    let head = current.manage.heads.get(i);
    if current.worktrees.get(i) != Some(w)
        || head != task.basis.board.manage.heads.get(i)
        || !matches!(head, Some(Some(_)))
    {
        return Err(Problem::stale());
    }
    let path = &w.path;
    let id = member::identify(task, path)?;
    let member_keys = format!(
        "{:?} {:?} {:?}",
        id.root.key,
        id.git_dir.key,
        id.marker.as_ref().map(|m| m.key)
    );
    proof.extend_from_slice(member_keys.as_bytes());
    let mut p = match action {
        Tree::Lock(reason) if !w.locked => {
            if reason.len() > NAME_BYTES || reason.chars().any(label_control) {
                return Err(Problem::invalid());
            }
            plan(
                "Lock worktree",
                "Lock",
                format!("Protect {path} against moving, removal and pruning. {reason}"),
                false,
            )
        }
        Tree::Unlock if w.locked => plan(
            "Unlock worktree",
            "Unlock",
            format!(
                "Remove the worktree lock on {path}. Git will allow moving, removal and pruning again."
            ),
            true,
        ),
        Tree::Remove | Tree::Move(_) if !w.locked && path != &task.id.root.path => {
            if current
                .worktrees
                .iter()
                .any(|other| other.path != *path && Path::new(&other.path).starts_with(path))
            {
                return Err(Problem::new(
                    "A second checkout is nested inside this worktree. Move it out first.",
                ));
            }
            member::clean(task, &id)?;
            if matches!(action, Tree::Remove) {
                let tip = head.and_then(Option::as_deref).ok_or_else(Problem::stale)?;
                keep_tip(task, tip)?;
            }
            let mut p = if let Tree::Move(to) = action {
                proof.extend_from_slice(&new_folder(task, to)?);
                plan(
                    "Move linked worktree",
                    "Move",
                    format!(
                        "Move {path} on {} to {to}. The old folder will no longer exist.",
                        w.branch
                    ),
                    false,
                )
            } else {
                plan(
                    "Remove linked worktree",
                    "Move to Trash",
                    format!(
                        "Move {path} to desktop Trash and remove its Git registration. Restoring the folder recovers files only. A local branch or tag keeps the current tip of {}.",
                        w.branch
                    ),
                    true,
                )
            };
            p.exclusive.push(path.clone());
            p
        }
        _ => {
            return Err(Problem::new(
                "Open a different checkout and verify the worktree lock before continuing.",
            ));
        }
    };
    p.proof = proof;
    Ok(p)
}

pub(super) fn prune(task: &Task<'_>) -> Result<Plan, Problem> {
    let (current, proof) = list(task)?;
    if current.worktrees != task.basis.board.worktrees
        || current.manage.heads != task.basis.board.manage.heads
    {
        return Err(Problem::stale());
    }
    let mut paths = Vec::new();
    let mut description = String::from(
        "Forget these missing worktrees and their private indexes. Branches remain. \
         A drive that is offline may still contain a checkout.",
    );
    for w in current.worktrees.iter().skip(1).filter(|w| w.prunable) {
        if w.locked
            || !matches!(
                Path::new(&w.path).symlink_metadata(),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound
            )
        {
            return Err(Problem::new(
                "A stale registration points to a locked or existing folder. Inspect it manually.",
            ));
        }
        let _ = write!(description, "\n{}  ·  {}", w.path, w.branch);
        paths.push(w.path.clone());
    }
    if paths.is_empty() {
        return Err(Problem::new(
            "No missing worktrees are eligible for pruning.",
        ));
    }
    member::registrations(task, &current)?;
    let mut p = plan("Prune missing worktrees", "Prune", description, true);
    p.proof = proof;
    p.exclusive = paths;
    Ok(p)
}

pub(super) fn apply(task: &Task<'_>, request: &Request) -> Result<Success, Problem> {
    match request {
        Request::Add { row, path, local } => {
            let from = reference(
                task,
                *row,
                if local.is_some() {
                    &[Branch, RemoteBranch]
                } else {
                    &[Branch]
                },
            )?;
            if let Some(name) = local {
                if from.kind == RemoteBranch {
                    task.run(&[
                        "worktree", "add", "--track", "-b", name, "--", path, &from.full,
                    ])?;
                } else {
                    // Pin the reviewed commit even if the local branch moves while Git starts.
                    task.run(&[
                        "worktree",
                        "add",
                        "--no-track",
                        "-b",
                        name,
                        "--",
                        path,
                        from.oid,
                    ])?;
                }
            } else {
                task.run(&["worktree", "add", "--", path, from.name])?;
            }
            opened(task, path, "Linked worktree created")
        }
        Request::Tree { row, action } => {
            let path = &target(task, *row)?.path;
            match action {
                Tree::Lock(reason) => {
                    let mut args = vec!["worktree", "lock"];
                    if !reason.is_empty() {
                        args.extend(["--reason", reason]);
                    }
                    args.extend(["--", path]);
                    task.run(&args)?;
                    Ok(Success::new("Worktree locked"))
                }
                Tree::Unlock => {
                    task.run(&["worktree", "unlock", "--", path])?;
                    Ok(Success::new("Worktree unlocked"))
                }
                Tree::Move(to) => {
                    task.run(&["worktree", "move", "--", path, to])?;
                    opened(task, to, "Worktree moved")
                }
                Tree::Remove => {
                    crate::trash::send(task, Path::new(path))?;
                    // Git can remove one missing worktree registration without
                    // pruning unrelated checkouts or forcing through a lock.
                    if task.run(&["worktree", "remove", "--", path]).is_err() {
                        return Err(Problem::uncertain(
                            "The folder moved to Trash. Git could not remove its registration. Refresh and review missing worktrees.",
                        ));
                    }
                    Ok(Success::new("Worktree moved to Trash and unregistered"))
                }
            }
        }
        Request::Prune => {
            task.run(&["worktree", "prune", "--expire=now"])?;
            Ok(Success::new("Missing worktree registrations pruned"))
        }
        _ => Err(Problem::invalid()),
    }
}

pub(crate) fn opened(task: &Task<'_>, path: &str, message: &str) -> Result<Success, Problem> {
    member::identify(task, path).map_err(|_| {
        Problem::uncertain(
            "Git finished but the checkout could not be verified. Inspect the destination before opening it.",
        )
    })?;
    Ok(Success {
        open: Some(path.to_owned()),
        ..Success::new(message)
    })
}
