//! Confirmed recovery operations. `reset` and `split` retain the old tip, `log`
//! finds recovery candidates, `patch` exchanges patches and `bisect` resumes a search.

mod bisect;
mod log;
mod patch;
mod reset;
mod split;

use crate::{manage::complete, parse, write::Task};
use witty_core::git::{
    recovery::{Details, Request},
    write::{self, Prepared, Preview, Problem, Success},
};

pub(crate) use bisect::check_bisect;
pub(crate) use split::edit_stop;

pub(crate) fn prepare(task: &Task<'_>, r: &Request) -> Result<Prepared, Problem> {
    if task.bare
        && !matches!(
            r,
            Request::Export {
                source: witty_core::git::recovery::Source::Commit(_)
                    | witty_core::git::recovery::Source::Range(_),
                ..
            }
        )
    {
        return Err(Problem::invalid());
    }
    let plan = match r {
        Request::InspectSplit => return Ok(details(split::inspect(task)?)),
        Request::Log => return Ok(details(Details::Log(log::entries(task)?))),
        Request::Lost => return Ok(details(Details::Log(log::lost(task)?))),
        Request::Status => return Ok(details(bisect::status(task)?)),
        Request::Reset { at, mode } => reset::review(task, at, *mode)?,
        Request::Split {
            rows,
            first,
            second,
        } => split::review(task, rows, first, second)?,
        Request::Recover { at, name } => log::review(task, at, name)?,
        Request::Export { source, path } => patch::export(task, source, path)?,
        Request::Import { path } => patch::import(task, path)?,
        Request::Start { good, bad } => bisect::start(task, good, bad)?,
        Request::Bisect(mark) => bisect::mark(task, *mark)?,
    };
    Ok(Prepared::Confirm(plan))
}

pub(crate) fn apply(task: &Task<'_>, r: &Request, plan: &Preview) -> Result<Success, Problem> {
    match r {
        Request::Reset { at, mode } => reset::apply(task, at, *mode),
        Request::Split {
            rows,
            first,
            second,
        } => split::apply(task, rows, first, second),
        Request::Recover { at, name } => log::recover(task, at, name),
        Request::Export { path, .. } => patch::save(path, plan),
        Request::Import { .. } => patch::apply(task, plan),
        Request::Start { .. } | Request::Bisect(_) => bisect::apply(task, r),
        _ => Err(Problem::invalid()),
    }
}

fn details(result: Details) -> Prepared {
    Prepared::Details(write::Details::Recovery(Box::new(result)))
}

fn preview(
    title: &str,
    confirm: &str,
    description: String,
    proof: Vec<u8>,
    destructive: bool,
) -> Preview {
    Preview {
        title: title.into(),
        confirm: confirm.into(),
        description,
        proof,
        destructive,
        ..Preview::default()
    }
}

fn head<'a>(task: &'a Task<'_>) -> Result<&'a str, Problem> {
    task.basis
        .board
        .head
        .as_deref()
        .ok_or_else(|| Problem::new("Create a first commit before continuing."))
}

fn commit(task: &Task<'_>, at: &str) -> Result<(), Problem> {
    if !parse::oid(at.as_bytes())
        || complete(
            &task.read,
            &[
                "rev-parse",
                "--verify",
                "--end-of-options",
                &format!("{at}^{{commit}}"),
            ],
            128,
        )?
        .trim_ascii()
            != at.as_bytes()
    {
        return Err(Problem::invalid());
    }
    Ok(())
}

fn editable(task: &Task<'_>) -> Result<(), Problem> {
    if let Some(full) = &task.basis.board.walk.tips.branch {
        let branch = full
            .strip_prefix("refs/heads/")
            .ok_or_else(Problem::invalid)?;
        if task.read.protected(branch)? {
            return Err(Problem::new(
                "This branch is protected against history edits. Choose a different branch.",
            ));
        }
        let list = complete(
            &task.read,
            &["worktree", "list", "--porcelain", "-z"],
            crate::read::RECORD_BYTES,
        )?;
        let target = format!("branch {full}");
        if list
            .split(|b| *b == 0)
            .filter(|line| *line == target.as_bytes())
            .count()
            != 1
        {
            return Err(Problem::new(
                "This branch must be checked out in exactly one worktree.",
            ));
        }
    }
    Ok(())
}

fn visible_index(task: &Task<'_>) -> Result<(), Problem> {
    let index = complete(
        &task.read,
        &["ls-files", "-v", "-z"],
        crate::read::RECORD_BYTES,
    )?;
    if index
        .split(|b| *b == 0)
        .filter(|item| !item.is_empty())
        .any(|item| !item.starts_with(b"H "))
    {
        return Err(Problem::new(
            "The index has hidden or unmerged paths. Review sparse checkout and assume-unchanged flags before continuing.",
        ));
    }
    Ok(())
}

fn warning(old: &str) -> String {
    format!(
        "Old tip   {old}\nRecovery ref   {}\nOnly committed content can be recovered from this ref. Staged and unstaged changes are excluded.",
        backup_ref(old)
    )
}
/// Stable name displayed before updating history and used by the recovery picker.
pub(crate) fn backup_ref(old_oid: &str) -> String {
    format!("refs/witty/recovery/{old_oid}")
}

/// Create only. Never dereference a symbolic backup or replace an existing target.
pub(crate) fn save_tip(task: &Task<'_>, old_oid: &str) -> Result<(), Problem> {
    if !crate::parse::oid(old_oid.as_bytes()) {
        return Err(Problem::invalid());
    }
    let name = backup_ref(old_oid);
    let existing = crate::manage::complete(
        &task.read,
        &[
            "for-each-ref",
            "--count=2",
            "--format=%(refname)%00%(objectname)%00%(symref)",
            "--",
            &name,
        ],
        1024,
    )?;
    if existing == format!("{name}\0{old_oid}\0\n").as_bytes() {
        return Ok(());
    }
    // `for-each-ref` skips a symbolic ref whose target is missing, and Git 2.47 replaces one even when the
    // expected old value is zero.
    let symbolic = task
        .read
        .paths(&["symbolic-ref", "--quiet", &name], &[], 4096, true)?;
    if !existing.is_empty() || symbolic.cut || !symbolic.bytes.is_empty() {
        return Err(Problem::new(
            "This recovery ref already points elsewhere. Inspect it in Git before proceeding.",
        ));
    }
    task.run(&[
        "update-ref",
        "--no-deref",
        "-m",
        "Witty recovery",
        &name,
        old_oid,
        &"0".repeat(old_oid.len()),
    ])?;
    Ok(())
}
