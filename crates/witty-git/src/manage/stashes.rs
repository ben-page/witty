//! Apply the pinned object first. Forget an entry only after success and a fresh position check.

//! The `isolated` helper keeps unrelated staged files out of a selected stash.
mod isolated;
use super::{checked, clean, complete, details, idle, plan, refs};
use crate::{
    integration::guard_ignored,
    parse,
    read::{RECORD_BYTES, literal},
    stage,
    write::Task,
};
use std::collections::BTreeSet;
use std::fmt::Write as _;

use witty_core::git::{
    DiffOptions, RefKind, Snapshot, label_control,
    manage::{Details, MESSAGE_BYTES, Stash, Tip},
    write::{Prepared, Preview as Plan, Problem, Success},
};

struct Selection<'a> {
    paths: Vec<&'a [u8]>,
    whole: bool,
    isolated: bool,
    untracked: bool,
}

fn selections<'a>(
    task: &'a Task<'_>,
    files: &[u32],
    untracked: bool,
    exact: bool,
) -> Result<Selection<'a>, Problem> {
    let review = &task.basis.board;
    let rows: BTreeSet<_> = files.iter().copied().collect();
    if rows.len() != files.len() || files.is_empty() || task.bare || review.head.is_none() {
        return Err(Problem::new(
            "Select one or more files in a checkout with a commit.",
        ));
    }
    let mut paths = Vec::new();
    for row in rows.iter().copied() {
        let file = review.files.get(row as usize).ok_or_else(Problem::stale)?;
        if file.conflict || (file.xy == *b"??" && !untracked) {
            return Err(Problem::invalid());
        }
        // A copy leaves its source in place. Its edits are a separate status row.
        let original = file.original.as_ref().filter(|_| file.xy.contains(&b'R'));
        for path in [Some(&file.path), original].into_iter().flatten() {
            literal(path)?;
            paths.push(path.as_slice());
        }
    }
    // Git writes the complete index as the stash's second parent, even with pathspecs.
    let isolated = (0u32..)
        .zip(&review.files)
        .any(|(row, file)| !matches!(file.xy[0], b'.' | b'?') && !rows.contains(&row));
    if isolated && !exact {
        return Err(Problem::new(
            "Git includes every staged change in the stash. Select all staged files or unstage the others first.",
        ));
    }
    // Git cannot match the old path of a staged rename or deletion in the index.
    // Use the literal root only when every affected entry was explicitly selected.
    let untracked = untracked
        && rows
            .iter()
            .any(|&row| review.files[row as usize].xy == *b"??");
    let whole = rows
        .iter()
        .any(|&row| matches!(review.files[row as usize].xy[0], b'D' | b'R'));
    if whole
        && (0u32..)
            .zip(&review.files)
            .any(|(row, file)| (untracked || file.xy != *b"??") && !rows.contains(&row))
    {
        return Err(Problem::new(
            "Git needs the full selection to stash staged deletions or renames. Select every tracked change and either all or no untracked files.",
        ));
    }
    Ok(Selection {
        paths,
        whole,
        isolated,
        untracked,
    })
}

pub(super) fn save_plan(
    task: &Task<'_>,
    message: &str,
    untracked: bool,
    files: &[u32],
    exact: bool,
) -> Result<Plan, Problem> {
    idle(task)?;
    if message.len() > MESSAGE_BYTES || message.chars().any(label_control) {
        return Err(Problem::new(
            "Use a single-line stash name within the message limit.",
        ));
    }
    let Selection {
        paths,
        whole,
        isolated,
        untracked,
    } = selections(task, files, untracked, exact)?;
    let status = task.read.run(
        &[
            "status",
            "--porcelain=v2",
            "-z",
            "--untracked-files=all",
            "--ignore-submodules=none",
            "--",
        ],
        RECORD_BYTES,
    )?;
    let mut current = Snapshot::default();
    parse::status(&mut current, &status)?;
    if current.incomplete || task.basis.board.files != current.files {
        return Err(Problem::stale());
    }
    if parse::records(&status)
        .any(|record| record.get(5) == Some(&b'S') && matches!(record.first(), Some(b'1' | b'2')))
    {
        return Err(Problem::new(
            "Commit or stash submodule changes in their own checkout first.",
        ));
    }
    let mut description = format!(
        "Save {} selected file(s) in the shared stash, then remove those edits from this checkout. Staged and unstaged changes are included.",
        files.len()
    );
    if isolated {
        description.push_str(" Other staged changes stay in place.");
    }
    if whole {
        description.push_str(" This covers all changes to tracked files.");
    }
    if untracked {
        description.push_str(" Selected untracked files will also be removed from disk.");
    }
    for path in &paths {
        let _ = write!(description, "\n{}", path.escape_ascii());
    }
    let mut p = plan("Stash changes", "Stash", description, false);
    p.proof = stage::proof(task, &paths)?;
    Ok(p)
}

pub(super) fn save(
    task: &Task<'_>,
    message: &str,
    untracked: bool,
    files: &[u32],
    exact: bool,
) -> Result<Success, Problem> {
    let Selection {
        paths,
        whole,
        isolated,
        untracked,
    } = selections(task, files, untracked, exact)?;
    // The literal root cannot match an empty index. When the only selected
    // edits are staged deletions, --staged expresses exactly that selection.
    let deletions = whole
        && !untracked
        && task
            .basis
            .board
            .files
            .iter()
            .all(|file| matches!(file.xy[0], b'D' | b'?'));
    let mut args = vec!["stash", "push"];
    let mut input = Vec::new();
    if deletions {
        args.push("--staged");
    } else {
        // A pathless stash under --literal-pathspecs can leave untracked files behind.
        args.extend(["--pathspec-from-file=-", "--pathspec-file-nul"]);
        let selected = if whole { vec![b".".as_slice()] } else { paths };
        for path in selected {
            input.extend_from_slice(path);
            input.push(0);
        }
    }
    let name = format!("--message={message}");
    if !message.is_empty() {
        args.push(&name);
    }
    if untracked {
        args.push("--include-untracked");
    }
    if isolated {
        isolated::save(task, files, &args, &input)?;
    } else {
        task.paths(&args, &[], &input)?;
    }
    Ok(Success::new("Changes stashed"))
}

fn entry<'a>(task: &'a Task<'_>, row: u32) -> Result<&'a Tip, Problem> {
    let (_, tip) = checked::tip(task, row, &[RefKind::Stash])?;
    let id = complete(
        &task.read,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("refs/{}", tip.name),
        ],
        128,
    )
    .map_err(|_| Problem::stale())?;
    if id.strip_suffix(b"\n") != Some(tip.oid.as_bytes()) {
        return Err(Problem::new(
            "The stash list changed. Refresh and inspect the entry before trying again.",
        ));
    }
    Ok(tip)
}

fn base(task: &Task<'_>, tip: &Tip) -> Result<String, Problem> {
    let out = complete(
        &task.read,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{}^1", tip.oid),
        ],
        128,
    )?;
    let id = out
        .strip_suffix(b"\n")
        .filter(|id| parse::oid(id))
        .ok_or_else(Problem::invalid)?;
    Ok(parse::label(id))
}

/// Git's stash merge can silently replace an ignored file. Include the
/// optional saved index and untracked tree before switching or restoring.
fn check_restore(task: &Task<'_>, tip: &Tip, index: bool) -> Result<String, Problem> {
    clean(task)?;
    let out = complete(
        &task.read,
        &["rev-list", "--parents", "--max-count=1", &tip.oid, "--"],
        512,
    )?;
    let ids = out.trim_ascii().split(|&b| b == b' ').collect::<Vec<_>>();
    let [oid, parent, staged, extra @ ..] = ids.as_slice() else {
        return Err(Problem::invalid());
    };
    if *oid != tip.oid.as_bytes() || extra.len() > 1 || !ids.iter().all(|id| parse::oid(id)) {
        return Err(Problem::invalid());
    }
    let parent = parse::label(parent);
    guard_ignored(task, Some(&parent), &tip.oid)?;
    if index {
        guard_ignored(task, Some(&parent), &parse::label(staged))?;
    }
    if let [saved] = extra {
        let untracked = parse::label(saved);
        // Git stores untracked files in a separate root commit. Without that
        // invariant a root diff might omit paths restored from its full tree.
        let line = complete(
            &task.read,
            &["rev-list", "--parents", "--max-count=1", &untracked, "--"],
            128,
        )?;
        if line.trim_ascii() != *saved {
            return Err(Problem::invalid());
        }
        guard_ignored(task, None, &untracked)?;
    }
    Ok(parent)
}

fn inspect(task: &Task<'_>, tip: &Tip, options: DiffOptions) -> Result<Prepared, Problem> {
    let context = format!("--unified={}", options.context);
    let mut args = vec![
        "stash",
        "show",
        "--patch",
        "--no-ext-diff",
        "--no-color",
        "--no-textconv",
        "--include-untracked",
        &context,
    ];
    if options.ignore_space {
        args.push("--ignore-all-space");
    }
    args.extend(["--", &tip.oid]);
    let out = task.read.run(&args, options.limit())?;
    let mut text: String = String::from_utf8_lossy(&out.bytes)
        .chars()
        .map(|c| {
            if label_control(c) && !matches!(c, '\n' | '\t') {
                '\u{fffd}'
            } else {
                c
            }
        })
        .collect();
    let truncated = witty_core::truncate_bytes(&mut text, options.limit()) || out.cut;
    Ok(details(Details::Stash {
        at: tip.oid.clone(),
        text,
        truncated,
    }))
}

pub(super) fn prepare(task: &Task<'_>, row: u32, action: &Stash) -> Result<Prepared, Problem> {
    let tip = entry(task, row)?;
    let target = format!("{} at {}", tip.name, tip.oid);
    let p = match action {
        Stash::Inspect(options) => return inspect(task, tip, *options),
        Stash::Drop => plan(
            "Drop stash",
            "Drop",
            format!(
                "Permanently remove {target} from the shared stash list. Its saved changes may become unrecoverable."
            ),
            true,
        ),
        Stash::Apply(index) | Stash::Pop(index) => {
            check_restore(task, tip, *index)?;
            let mut description = format!("Apply {target} to this checkout.");
            if *index {
                description.push_str(" Restore the saved index too.");
            }
            let pop = matches!(action, Stash::Pop(_));
            description.push_str(if pop {
                " Drop the entry after a clean application. Conflicts leave the entry intact."
            } else {
                " Keep the entry in the shared list."
            });
            if pop {
                plan("Pop stash", "Pop", description, true)
            } else {
                plan("Apply stash", "Apply", description, false)
            }
        }
        Stash::Branch(name) => {
            checked::new_name(&task.read, "heads", name)?;
            let parent = check_restore(task, tip, true)?;
            plan(
                "Branch from stash",
                "Create branch",
                format!(
                    "Create and switch to {name} at {parent}. Restore the index and working changes from {target}. Drop the entry only after a clean application."
                ),
                true,
            )
        }
    };
    Ok(Prepared::Confirm(p))
}

fn forget(task: &Task<'_>, row: u32) -> Result<(), Problem> {
    let tip = entry(task, row)?;
    task.run(&["stash", "drop", "--", &format!("refs/{}", tip.name)])?;
    Ok(())
}

pub(super) fn apply(task: &Task<'_>, row: u32, action: &Stash) -> Result<Success, Problem> {
    let index = match action {
        Stash::Inspect(_) => return Err(Problem::invalid()),
        Stash::Drop => {
            forget(task, row)?;
            return Ok(Success::new("Stash dropped"));
        }
        Stash::Apply(index) | Stash::Pop(index) => *index,
        Stash::Branch(name) => {
            let tip = entry(task, row)?;
            refs::create_and_switch(task, name, &base(task, tip)?)?;
            true
        }
    };
    let tip = entry(task, row)?;
    let flag = if index { "--index" } else { "--no-index" };
    if let Err(mut problem) = task.run(&["stash", "apply", flag, "--", &tip.oid]) {
        problem.message = format!(
            "The stash was kept. Check for conflicts and partially applied changes. {}",
            problem.message
        );
        return Err(problem);
    }
    if !matches!(action, Stash::Apply(_)) {
        forget(task, row).map_err(|_| {
            Problem::uncertain(
                "Changes were applied. The stash removal could not be confirmed. Inspect the shared list before taking any further action.",
            )
        })?;
    }
    Ok(Success::new(match action {
        Stash::Apply(_) => "Stash applied and kept",
        Stash::Branch(_) => "Branch created from stash",
        _ => "Stash popped",
    }))
}
