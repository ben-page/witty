//! Re-read the full working status and add the affected path sets to the confirmation.
//! An incomplete working status cannot support a destructive sequencer transition.

use super::{display, ignored, markers, ongoing};
use crate::{
    parse,
    read::{RECORD_BYTES, literal},
    stage,
    write::Task,
};
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;
use witty_core::git::{
    Snapshot,
    integration::{MAX_SEQUENCE, Mode, Rebase, Start},
    write::Problem,
};

pub(crate) fn status(task: &Task<'_>) -> Result<Snapshot, Problem> {
    let mut fresh = Snapshot::default();
    let out = task.read.run(
        &[
            "status",
            "--porcelain=v2",
            "--branch",
            "--ahead-behind",
            "--untracked-files=all",
            "--ignore-submodules=dirty",
            "-z",
        ],
        RECORD_BYTES,
    )?;
    parse::status(&mut fresh, &out)?;
    if fresh.incomplete {
        return Err(Problem::new(
            "Too many changes to verify this operation. Review the working copy in Git.",
        ));
    }
    fresh.ongoing = ongoing(&task.read, task.id, &fresh);
    Ok(fresh)
}

pub(super) fn unlocked(task: &Task<'_>) -> Result<(), Problem> {
    let lock = Path::new(&task.id.git_dir.path).join("index.lock");
    if !matches!(lock.symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound) {
        return Err(Problem::new(
            "The Git index is locked. Wait for the other operation and refresh.",
        ));
    }
    Ok(())
}

pub(crate) fn checked(task: &Task<'_>) -> Result<(String, Vec<u8>), Problem> {
    unlocked(task)?;
    let fresh = status(task)?;
    let board = &task.basis.board;
    if fresh.files != board.files || fresh.head != board.head || fresh.ongoing != board.ongoing {
        return Err(Problem::stale());
    }
    let paths: Vec<_> = fresh
        .files
        .iter()
        .flat_map(|file| std::iter::once(file.path.as_slice()).chain(file.original.as_deref()))
        .collect();
    let mut proof = stage::integration_proof(task, &paths)?;
    if let Some(state) = &fresh.ongoing {
        proof.extend(&state.stamp);
    }
    let mut description = format!(
        "{}  ·  {}",
        board.branch,
        board.head.as_deref().unwrap_or("Unborn HEAD")
    );
    if !fresh.files.is_empty() {
        description.push_str("\n\nCurrent changes");
        for file in fresh.files {
            let _ = write!(
                description,
                "\n{}{}   ",
                char::from(file.xy[0]),
                char::from(file.xy[1])
            );
            if let Some(from) = file.original {
                let _ = write!(description, "{} → ", display(&from));
            }
            description.push_str(&display(&file.path));
        }
    }
    Ok((description, proof))
}

/// HEAD is detached while replaying commits. Check the original branch itself
/// before letting Git reset it on abort or replace its tip on completion.
pub(super) fn rebase(
    task: &Task<'_>,
    state: &Rebase,
    description: &mut String,
) -> Result<(), Problem> {
    if let Some(name) = &state.branch {
        let tip = task.read.paths(
            &["show-ref", "--verify", "--hash"],
            &[OsStr::from_bytes(name)],
            128,
            false,
        )?;
        if tip.cut || tip.bytes.trim_ascii() != state.original.as_bytes() {
            return Err(Problem::new(
                "The original branch moved during the rebase. Inspect its tip in Git before resuming.",
            ));
        }
        let _ = write!(description, "\nBranch being rebased   {}", display(name));
    } else {
        description.push_str("\nRebasing a detached HEAD");
    }
    let _ = write!(
        description,
        "\nOriginal tip   {}\nNew base   {}",
        state.original, state.onto
    );
    Ok(())
}

/// An externally started rebase may already carry several queued ref updates.
/// Disabling rebase.updateRefs at this point does not cancel Git's pending list.
pub(super) fn updates(task: &Task<'_>, description: &mut String) -> Result<(), Problem> {
    let root = Path::new(&task.id.git_dir.path);
    let Some(data) = markers::recorded(root, markers::Record::Updates)? else {
        return Ok(());
    };
    let mut lines = str::from_utf8(&data).map_err(|_| Problem::stale())?.lines();
    let mut count = 0;
    while let Some(name) = lines.next() {
        let branch = name
            .strip_prefix("refs/heads/")
            .ok_or_else(Problem::invalid)?;
        let old = lines.next().ok_or_else(Problem::stale)?;
        let new = lines.next().ok_or_else(Problem::stale)?;
        count += 1;
        if count > MAX_SEQUENCE || !parse::oid(old.as_bytes()) || !parse::oid(new.as_bytes()) {
            return Err(Problem::new(
                "Cannot verify the pending branch updates. Review this rebase in Git.",
            ));
        }
        if task.read.protected(branch)? {
            return Err(Problem::new(format!(
                "This rebase would also rewrite protected branch {branch}. Review it in Git or abort."
            )));
        }
        let tip = task
            .read
            .run(&["show-ref", "--verify", "--hash", name], 128)?;
        if tip.cut || tip.bytes.trim_ascii() != old.as_bytes() {
            return Err(Problem::stale());
        }
        let target = if new.bytes().all(|b| b == b'0') {
            "new commit after replay"
        } else {
            new
        };
        let _ = write!(description, "\nAlso rewrite   {name}   {old} → {target}");
    }
    Ok(())
}

/// Probe each commit before offering the operation. An option-like revision,
/// ambiguous label, tag object or merge without a mainline cannot reach Git.
pub(super) fn targets(
    task: &Task<'_>,
    start: &Start,
    description: &mut String,
) -> Result<(), Problem> {
    let head = task.basis.board.head.as_deref().ok_or_else(|| {
        Problem::new("Create the first commit on this branch before integrating another revision.")
    })?;
    let mut paths = BTreeSet::new();
    let mut limited = false;
    let excluded = ignored::Paths::read(task)?;
    description.push_str("\n\nSelected revisions in order");
    for id in &start.targets {
        let _ = write!(description, "\n{id}");
        let parent = base(task, start, id, head)?;
        let changed = changes(task, parent.as_deref(), id)?;
        excluded.check(task, &changed)?;
        if start.mode == Mode::Rebase {
            excluded.replay(task, head, Some(id))?;
        }
        limited |= changed.cut;
        for path in parse::records(&changed) {
            if paths.len() >= 256 {
                limited = true;
                break;
            }
            literal(path)?;
            paths.insert(path.to_vec());
        }
    }
    if let Some(parent) = start.mainline {
        let _ = write!(description, "\nMainline parent {parent}");
    }
    if !paths.is_empty() || limited {
        description.push_str("\n\nPaths differing between the compared revisions");
        for path in paths {
            let _ = write!(description, "\n{}", display(&path));
        }
        if limited {
            description.push_str("\n… additional paths omitted");
        }
    }
    description.push_str("\nGit may encounter further changes or conflicts as it integrates.");
    Ok(())
}

fn base(task: &Task<'_>, start: &Start, id: &str, head: &str) -> Result<Option<String>, Problem> {
    let out = task
        .read
        .run(&["rev-list", "--parents", "--max-count=1", id, "--"], 65536)?;
    let mut row = out.bytes.trim_ascii().split(|&b| b == b' ');
    if out.cut || row.next() != Some(id.as_bytes()) {
        return Err(Problem::invalid());
    }
    if !matches!(start.mode, Mode::CherryPick | Mode::Revert) {
        return Ok(Some(head.to_owned()));
    }
    let parents: Vec<_> = row.collect();
    let parent = usize::from(start.mainline.unwrap_or(1)) - 1;
    if parents.len() > 1 && start.mainline.is_none() {
        return Err(Problem::new(
            "Choose the mainline parent for the selected merge commit.",
        ));
    }
    if parent > 0 && parent >= parents.len() {
        return Err(Problem::new(
            "The selected revision has no such mainline parent.",
        ));
    }
    Ok(parents.get(parent).map(|id| parse::label(id)))
}

pub(super) fn changes(
    task: &Task<'_>,
    base: Option<&str>,
    id: &str,
) -> Result<crate::runner::Output, Problem> {
    let mut args = vec![
        "diff-tree",
        "--no-commit-id",
        "--root",
        "-r",
        "-z",
        "--name-only",
        "--no-renames",
        "--no-ext-diff",
        "--no-textconv",
    ];
    args.extend(base);
    args.extend([id, "--"]);
    Ok(task.read.run(&args, RECORD_BYTES)?)
}
