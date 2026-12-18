//! Translate the checked plan into Git's native sequencer instructions. The sequence
//! editor sees fixed verbs, hexadecimal object names and generated labels only.
//! Carry replacement messages in commit objects so a later standalone --continue
//! needs neither another editor callback nor a surviving client.
use super::{Problem, Task, range::oid};
use crate::{manage::complete, parse};
use std::{
    ffi::{OsStr, OsString},
    fmt::Write as _,
};
use witty_core::git::rewrite::{Action, Details, Plan, Step};

fn replace_message(task: &Task<'_>, step: &Step) -> Result<String, Problem> {
    let data = complete(
        &task.read,
        &["cat-file", "commit", oid(&step.oid)?],
        128 * 1024,
    )?;
    let mut object = Vec::new();
    for line in data.split(|&v| v == b'\n').take_while(|s| !s.is_empty()) {
        // Never retain a signature over different bytes, or a legacy encoding
        // declaration for a replacement message that is always UTF-8.
        if [b"tree ".as_slice(), b"parent ", b"author ", b"committer "]
            .iter()
            .any(|prefix| line.starts_with(prefix))
        {
            object.extend(line);
            object.push(b'\n');
        }
    }
    object.push(b'\n');
    object.extend(step.message.as_bytes());
    if !object.ends_with(b"\n") {
        object.push(b'\n');
    }
    let args = ["hash-object", "-w", "-t", "commit", "--stdin"].map(OsString::from);
    let output = task.git(&args, &object, &[], &[0])?;
    if output.cut || !parse::oid(output.stdout.trim_ascii()) {
        return Err(Problem::invalid());
    }
    Ok(parse::label(output.stdout.trim_ascii()))
}

fn label(range: &Details, parent: &str) -> Result<String, Problem> {
    if range.base.as_deref() == Some(parent) {
        return Ok("onto".into());
    }
    let index = range
        .commits
        .iter()
        .position(|c| c.oid == parent)
        .ok_or_else(Problem::invalid)?;
    Ok(format!("witty-{index}"))
}

fn todo(task: &Task<'_>, plan: &Plan, range: &Details, merges: bool) -> Result<String, Problem> {
    let mut text = String::new();
    if merges {
        text.push_str("label onto\n");
    }
    for (i, step) in plan.steps.iter().enumerate() {
        let parents = &range.commits[i].parents;
        if merges && i > 0 {
            let first = parents.first().ok_or_else(Problem::invalid)?;
            if range.commits[i - 1].oid != *first {
                let _ = writeln!(text, "reset {}", label(range, first)?);
            }
        }
        if merges && let Some(second) = parents.get(1) {
            let _ = writeln!(
                text,
                "merge -C {} {}",
                oid(&step.oid)?,
                label(range, second)?
            );
        } else {
            let verb = match step.action {
                Action::Pick | Action::Reword => "pick",
                Action::Drop => "drop",
                Action::Edit => "edit",
                Action::Squash => "fixup -C",
                Action::Fixup => "fixup",
            };
            let id = if step.action.needs_message() {
                replace_message(task, step)?
            } else {
                oid(&step.oid)?.to_owned()
            };
            let _ = writeln!(text, "{verb} {id}");
        }
        if merges {
            let _ = writeln!(text, "label witty-{i}");
        }
    }
    Ok(text)
}

pub(super) fn start(task: &Task<'_>, plan: &Plan, range: &Details) -> Result<(), Problem> {
    let merges = range.commits.iter().any(|c| c.parents.len() > 1);
    let text = todo(task, plan, range, merges)?;
    // Git appends the quoted todo path to this command. No message, repository
    // path, ref, original subject or other free-form text enters shell syntax.
    if !text
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b" -\n".contains(&b))
    {
        return Err(Problem::invalid());
    }
    let editor = format!("printf '%s' '{text}' >");
    let mut args = vec![
        "-c",
        "submodule.recurse=false",
        "-c",
        "rebase.instructionFormat=%s",
        "-c",
        "core.commentChar=#",
        "-c",
        "rebase.abbreviateCommands=false",
        "-c",
        "rebase.missingCommitsCheck=ignore",
        "-c",
        "commit.cleanup=verbatim",
        "rebase",
        "--interactive",
        "--no-update-refs",
        "--no-autostash",
        "--no-autosquash",
        "--no-fork-point",
        "--reapply-cherry-picks",
        "--keep-empty",
        "--empty=keep",
        "--force-rebase",
        if merges {
            "--rebase-merges"
        } else {
            "--no-rebase-merges"
        },
    ];
    if let Some(id) = &plan.onto {
        args.extend(["--onto", oid(id)?]);
    }
    if let Some(id) = &range.base {
        args.extend(["--", oid(id)?]);
    } else {
        args.push("--root");
    }
    let cmd = args.into_iter().map(OsString::from).collect::<Vec<_>>();
    task.git(
        &cmd,
        &[],
        &[("GIT_SEQUENCE_EDITOR", OsStr::new(&editor))],
        &[0],
    )?;
    Ok(())
}
