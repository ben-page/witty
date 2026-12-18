//! Enumerate immutable commits independently of the UI's visible history page.
//! Reject boundary parents that could otherwise change or disappear on replay.
use super::{Problem, Task};
use crate::{manage::complete, parse};
use witty_core::git::{
    integration::MAX_SEQUENCE,
    rewrite::{Commit, Details, MESSAGE_BYTES},
};

pub(super) fn oid(id: &str) -> Result<&str, Problem> {
    parse::oid(id.as_bytes())
        .then_some(id)
        .ok_or_else(Problem::invalid)
}

fn too_long() -> Problem {
    Problem::new(format!(
        "Select a first-parent commit within the last {MAX_SEQUENCE} commits of this branch, including merged commits."
    ))
}

fn unsupported() -> Problem {
    Problem::new(
        "Choose a range starting before the branches diverged. Witty can preserve two-parent merges sharing one base. Use Git for octopus merges or unrelated histories.",
    )
}

fn base(task: &Task<'_>, head: &str, first: &str) -> Result<Option<String>, Problem> {
    let count = format!("--max-count={MAX_SEQUENCE}");
    let data = complete(
        &task.read,
        &["rev-list", "--first-parent", &count, oid(head)?, "--"],
        8192,
    )?;
    if !data.split(|b| *b == b'\n').any(|id| id == first.as_bytes()) {
        return Err(too_long());
    }
    // First-parent traversal can hide parents on merge commits.
    let data = complete(
        &task.read,
        &["rev-list", "--parents", "-1", oid(first)?, "--"],
        8192,
    )?;
    let row = str::from_utf8(&data).map_err(|_| Problem::invalid())?;
    row.split_ascii_whitespace()
        .nth(1)
        .map(|p| oid(p).map(str::to_owned))
        .transpose()
}

pub(super) fn read(task: &Task<'_>, head: &str, first: &str) -> Result<Details, Problem> {
    let base = base(task, head, first)?;
    let range = base
        .as_ref()
        .map_or_else(|| head.to_owned(), |id| format!("{id}..{head}"));
    let count = format!("--max-count={}", MAX_SEQUENCE + 1);
    let data = complete(
        &task.read,
        &[
            "log",
            "--topo-order",
            "--reverse",
            &count,
            "--no-show-signature",
            "--no-notes",
            "--format=%H%x00%P%x00%B",
            "--encoding=UTF-8",
            "-z",
            &range,
            "--",
        ],
        (MESSAGE_BYTES + 256) * (MAX_SEQUENCE + 1),
    )?;
    let mut commits: Vec<Commit> = Vec::new();
    let text = str::from_utf8(&data)
        .map_err(|_| Problem::new("One or more commit messages could not be read as UTF-8."))?;
    let mut fields = text.split_terminator('\0');
    while let Some(id) = fields.next() {
        if commits.len() >= MAX_SEQUENCE {
            return Err(too_long());
        }
        let parents = fields
            .next()
            .ok_or_else(Problem::invalid)?
            .split_ascii_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let message = fields.next().ok_or_else(Problem::invalid)?;
        if message.len() > MESSAGE_BYTES {
            return Err(Problem::new(
                "A commit message in this range exceeds the 8 KiB editor limit.",
            ));
        }
        commits.push(Commit {
            oid: oid(id)?.to_owned(),
            parents,
            message: message.to_owned(),
        });
    }
    topology(&commits, base.as_deref(), first, head)?;
    Ok(Details { base, commits })
}

fn topology(
    commits: &[Commit],
    base: Option<&str>,
    first: &str,
    head: &str,
) -> Result<(), Problem> {
    if commits.first().map(|c| c.oid.as_str()) != Some(first)
        || commits.last().map(|c| c.oid.as_str()) != Some(head)
    {
        return Err(unsupported());
    }
    for (index, commit) in commits.iter().enumerate() {
        if commit.parents.len() > 2
            || (commit.parents.is_empty() && (index != 0 || base.is_some()))
            || commit
                .parents
                .iter()
                .any(|p| Some(p.as_str()) != base && !commits[..index].iter().any(|c| c.oid == *p))
        {
            return Err(unsupported());
        }
    }
    Ok(())
}

/// A destination containing part of the range could duplicate patches. After
/// an edit stop, Git's onto..original would also omit those commits.
pub(super) fn destination(
    task: &Task<'_>,
    target: &str,
    head: &str,
    rows: &Details,
) -> Result<(), Problem> {
    let id = oid(target)?;
    let kind = complete(&task.read, &["cat-file", "-t", id], 128)?;
    if kind != b"commit\n" {
        return Err(Problem::invalid());
    }
    let common = task
        .read
        .paths(&["merge-base", "--all", head, id], &[], 8192, true)?;
    if common.cut
        || common
            .bytes
            .split(|&b| b == b'\n')
            .any(|base| rows.commits.iter().any(|row| row.oid.as_bytes() == base))
    {
        return Err(Problem::new(
            "The destination already includes selected commits. Choose a base outside this range.",
        ));
    }
    Ok(())
}
