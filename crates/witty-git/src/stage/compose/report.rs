//! Read actual outcomes after Git and its hooks. A failure to inspect HEAD never
//! results in a second attempt to commit.

use super::super::{label, stamp};
use crate::{parse, read::RECORD_BYTES, write::Task};
use std::collections::BTreeSet;
use witty_core::git::{
    Snapshot,
    write::{Problem, Success},
};

fn changed(task: &Task<'_>) -> Option<String> {
    let out = task
        .read
        .run(
            &[
                "status",
                "--porcelain=v2",
                "--untracked-files=all",
                "--ignore-submodules=dirty",
                "-z",
            ],
            RECORD_BYTES,
        )
        .ok()?;
    let mut now = Snapshot::default();
    parse::status(&mut now, &out).ok()?;
    stamp::snapshot(&task.read, task.id, &mut now);
    let before = &task.basis.board.stage.paths;
    let after = &now.stage.paths;
    let names = before
        .keys()
        .chain(after.keys())
        .filter(|p| before.get(*p) != after.get(*p))
        .collect::<BTreeSet<_>>();
    if names.is_empty() {
        return None;
    }
    let mut message = String::from("Changed during the attempt");
    for path in names.iter().take(12) {
        message.push('\n');
        message.push_str(&label(path));
    }
    if names.len() > 12 || now.incomplete {
        message.push_str("\nOther changes may be present.");
    }
    Some(message)
}

pub(super) fn failure(task: &Task<'_>, mut error: Problem) -> Problem {
    if let Some(changes) = changed(task) {
        error.message.push('\n');
        error.message.push_str(&changes);
    }
    error
}

pub(super) fn success(task: &Task<'_>, amend: bool) -> Result<Success, Problem> {
    let unknown = || {
        Problem::uncertain(
            "Git reported success, but HEAD could not be verified. Inspect history before retrying.",
        )
    };
    let head = task.read.head_state().map_err(|_| unknown())?;
    if head.branch != task.basis.board.walk.tips.branch {
        return Err(unknown());
    }
    let oid = head.head.ok_or_else(unknown)?;
    let mut detail = format!("Commit {oid}");
    let names = task.read.run(
        &[
            "diff-tree",
            "-r",
            "--root",
            "--first-parent",
            "--diff-merges=first-parent",
            "--no-commit-id",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--name-only",
            "-z",
            &oid,
            "--",
        ],
        RECORD_BYTES,
    );
    if let Ok(out) = names {
        for path in parse::records(&out).take(128) {
            detail.push('\n');
            detail.push_str(&label(path));
        }
        if out.cut || parse::records(&out).nth(128).is_some() {
            detail.push_str("\nMore paths are available in History.");
        }
    } else {
        detail.push_str("\nInspect changed files in History.");
    }
    let verb = if amend { "Amended" } else { "Committed" };
    Ok(Success {
        message: format!("{verb} {}", &oid[..8]),
        detail,
        commit: Some(oid),
        ..Success::default()
    })
}
