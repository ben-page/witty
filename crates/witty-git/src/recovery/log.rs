//! Re-read every recovery candidate before creating a new branch. Never use a
//! selector such as HEAD@{1} as a durable identity.

use super::{Preview, Problem, Success, Task, commit, complete, parse, preview};
use crate::read::RECORD_BYTES;
use witty_core::git::{
    manage::valid_name,
    recovery::{CANDIDATES, Entry},
};

pub(super) fn entries(task: &Task<'_>) -> Result<Vec<Entry>, Problem> {
    let mut entries = Vec::new();
    let saved = complete(
        &task.read,
        &[
            "for-each-ref",
            "--sort=-creatordate",
            "--count=128",
            "--format=%(objectname) Saved tip   %(subject)",
            "--",
            "refs/witty/recovery/",
        ],
        RECORD_BYTES,
    )?;
    append(&mut entries, &saved);
    let log = complete(
        &task.read,
        &[
            "reflog",
            "show",
            "--all",
            "--max-count=384",
            "--no-color",
            "--format=%H %gD   %s",
        ],
        RECORD_BYTES,
    )?;
    append(&mut entries, &log);
    Ok(entries)
}

fn append(entries: &mut Vec<Entry>, lines: &[u8]) {
    for line in lines.split(|b| *b == b'\n') {
        let Some(space) = line.iter().position(|b| *b == b' ') else {
            continue;
        };
        let (id, label) = line.split_at(space);
        if parse::oid(id) && entries.len() < CANDIDATES {
            entries.push(Entry {
                oid: parse::label(id),
                label: parse::label(label.trim_ascii()).chars().take(240).collect(),
            });
        }
    }
}

pub(super) fn lost(task: &Task<'_>) -> Result<Vec<Entry>, Problem> {
    let out = complete(
        &task.read,
        &[
            "fsck",
            "--unreachable",
            "--no-reflogs",
            "--no-progress",
            "--no-dangling",
        ],
        RECORD_BYTES,
    )?;
    let ids: Vec<_> = out
        .split(|b| *b == b'\n')
        .filter_map(|line| line.strip_prefix(b"unreachable commit "))
        .filter(|oid| parse::oid(oid))
        .take(CANDIDATES)
        .map(parse::label)
        .collect();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut args = vec![
        "log",
        "--no-walk",
        "--no-color",
        "--format=%H Unreachable   %cs   %s",
    ];
    args.extend(ids.iter().map(String::as_str));
    args.push("--");
    let lines = complete(&task.read, &args, RECORD_BYTES)?;
    let mut entries = Vec::new();
    append(&mut entries, &lines);
    Ok(entries)
}

pub(super) fn review(task: &Task<'_>, at: &str, name: &str) -> Result<Preview, Problem> {
    if !valid_name(name) {
        return Err(Problem::new("Choose a valid new branch name."));
    }
    commit(task, at)?;
    let existing = complete(
        &task.read,
        &[
            "for-each-ref",
            "--count=1",
            "--format=%(refname)",
            "--",
            &format!("refs/heads/{name}"),
        ],
        4096,
    )?;
    if !existing.is_empty() {
        return Err(Problem::new("That branch already exists."));
    }
    let contains = |entries: Vec<Entry>| entries.into_iter().any(|e| e.oid == at);
    if !contains(entries(task)?) && !contains(lost(task)?) {
        return Err(Problem::stale());
    }
    let title = complete(
        &task.read,
        &["show", "-s", "--format=%cs   %s", at, "--"],
        16384,
    )?;
    Ok(preview(
        "Recover commit",
        "Create branch",
        format!(
            "Create {name} at {at}\n{}\n\nThe current checkout stays unchanged.",
            parse::label(title.trim_ascii())
        ),
        vec![],
        false,
    ))
}

pub(super) fn recover(task: &Task<'_>, at: &str, name: &str) -> Result<Success, Problem> {
    task.run(&["branch", "--no-track", "--", name, at])?;
    Ok(Success::new(format!("Recovered {at} on {name}")))
}
