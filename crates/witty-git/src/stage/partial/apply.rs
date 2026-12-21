//! Reconcile visible rows with a full, exact Git diff, then apply only that patch.
//! Header spelling and context size are independent of presentation preferences.

use super::{
    super::{label, proof},
    build,
};
use crate::{parse, read::literal, write::Task};
use std::{
    ffi::{OsStr, OsString},
    iter,
};
use witty_core::git::{
    MAX_EXPANDED_PATCH, Scope,
    stage::{Action, Receipt, Selection},
    write::{Preview, Problem, Success},
};

/// Filesystem identity, index stages and the display must still match the same review.
fn reviewed<'a>(
    task: &'a Task<'_>,
    action: Action,
    review: u64,
) -> Result<(&'a Receipt, &'a str), Problem> {
    let (id, patch) = task.basis.patch.as_ref().ok_or_else(Problem::stale)?;
    if *id != review || patch.truncated {
        return Err(Problem::stale());
    }
    let r = patch.evidence.as_deref().ok_or_else(Problem::stale)?;
    let board = &task.basis.board;
    let row = board
        .files
        .iter()
        .find(|f| f.path == r.path)
        .ok_or_else(Problem::stale)?;
    if !action.accepts(row.xy, row.conflict)
        || !matches!(
            (action, r.scope),
            (Action::Stage, Scope::Untracked | Scope::Unstaged)
                | (Action::Unstage, Scope::Staged)
                | (Action::Discard, Scope::Unstaged)
        )
        || (r.scope == Scope::Untracked) != (row.xy == *b"??")
    {
        return Err(Problem::invalid());
    }
    if (r.scope == Scope::Staged || r.original.is_some()) && r.original != row.original
        || r.facts.branch != board.stage.branch
    {
        return Err(Problem::stale());
    }
    let paths = iter::once(r.path.as_slice())
        .chain(r.original.as_deref())
        .collect::<Vec<_>>();
    for path in &paths {
        if r.facts.paths.get(*path) != board.stage.paths.get(*path) {
            return Err(Problem::stale());
        }
    }
    // The subsequent hash-object command follows links. Reject special files
    // before any such command can inspect a target outside the worktree.
    let entry = r.facts.paths.get(&r.path).ok_or_else(Problem::stale)?;
    if let Some([_, _, mode, ..]) = entry.stat
        && mode & 0o170_000 != 0o100_000
    {
        return Err(Problem::new("Partial changes require a regular text file."));
    }
    proof(task, &paths)?;
    let visible = task
        .read
        .file(task.id, r.scope, &r.path, r.original.as_deref(), r.options)?;
    if visible.truncated || visible.text != patch.text {
        return Err(Problem::stale());
    }
    Ok((r, &patch.text))
}

/// Worktree-only apply may smudge unchanged lines or run a driver. Require a lossless
/// round trip for partial discard. Whole-file restore can still use normal Git filters.
fn lossless(task: &Task<'_>, path: &OsStr) -> Result<(), Problem> {
    let attrs = task.read.paths(
        &[
            "check-attr",
            "-z",
            "text",
            "eol",
            "crlf",
            "ident",
            "working-tree-encoding",
            "filter",
            "--",
        ],
        &[path],
        64 * 1024,
        false,
    )?;
    let crlf = task
        .read
        .paths(&["config", "--get", "core.autocrlf"], &[], 64, true)?;
    let fields = parse::records(&attrs).collect::<Vec<_>>();
    if attrs.cut
        || crlf.cut
        || fields.len() != 18
        || !matches!(crlf.bytes.as_slice(), b"" | b"false\n" | b"no\n" | b"0\n")
        || fields
            .as_chunks::<3>()
            .0
            .iter()
            .any(|f| !matches!(f[2], b"unspecified" | b"unset"))
    {
        return Err(Problem::new(
            "Git conversion rules could change other lines. Partial discard is unavailable for this file.",
        ));
    }
    Ok(())
}

fn source(task: &Task<'_>, r: &Receipt, action: Action) -> Result<Vec<u8>, Problem> {
    let path = literal(&r.path)?;
    if action == Action::Discard {
        lossless(task, path)?;
    }
    let mut args = vec![
        "-c",
        "diff.suppressBlankEmpty=false",
        "diff",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--find-renames",
        "--submodule=short",
        "--unified=4194304",
    ];
    let mut paths = vec![path];
    match r.scope {
        Scope::Staged => args.push("--cached"),
        Scope::Unstaged => {}
        Scope::Untracked => {
            // --no-index shows raw bytes. Avoid installing them when Git would normalize
            // the first add. The user can stage the whole file, then unstage selected lines.
            let cleaned = task
                .read
                .paths(&["hash-object", "--"], &[path], 65, false)?;
            if cleaned.cut
                || cleaned.bytes.strip_suffix(b"\n") != r.facts.paths[&r.path].content.as_deref()
            {
                return Err(Problem::new(
                    "Git would convert this new file on add. Stage it first, then unstage selected lines.",
                ));
            }
            args.push("--no-index");
            paths.insert(0, OsStr::new("/dev/null"));
        }
        Scope::Conflict => return Err(Problem::invalid()),
    }
    if let Some(original) = r.original.as_deref() {
        paths.push(literal(original)?);
    }
    args.push("--");
    let out = task.read.paths(
        &args,
        &paths,
        MAX_EXPANDED_PATCH,
        r.scope == Scope::Untracked,
    )?;
    if out.cut {
        return Err(Problem::new(
            "The full-context diff exceeds 4 MiB. Partial changes are unavailable for this file.",
        ));
    }
    Ok(out.bytes)
}

pub(in crate::stage) fn prepare(
    task: &Task<'_>,
    action: Action,
    review: u64,
    selection: &Selection,
) -> Result<Preview, Problem> {
    let (r, text) = reviewed(task, action, review)?;
    let full = source(task, r, action)?;
    let pick = build(&r.path, text, &full, selection, action != Action::Stage)?;
    let (verb, note) = match action {
        Action::Stage => (
            "Stage",
            "Only the selected changes enter the index. Working bytes stay in place.",
        ),
        Action::Unstage => (
            "Unstage",
            "Only the selected changes leave the index. Working bytes stay in place.",
        ),
        Action::Discard => (
            "Discard",
            "These changes will be lost from the working file. The index stays in place.",
        ),
        Action::Delete | Action::DeleteFolder(_) => return Err(Problem::invalid()),
    };
    let unit = if pick.count == 1 {
        "changed line"
    } else {
        "changed lines"
    };
    let title = format!("{verb} {} {unit}", pick.count);
    let description = format!("{}\n{note}\n\n{}", label(&r.path), summary(&pick.bytes)?);
    Ok(Preview {
        title,
        description,
        confirm: format!("{verb} selection"),
        destructive: action == Action::Discard,
        proof: pick.bytes,
        ..Preview::default()
    })
}

fn summary(patch: &[u8]) -> Result<String, Problem> {
    let mut shown = String::new();
    let mut omitted = false;
    super::scan::walk(patch, true, |line| {
        if line.sign != b' ' {
            if shown.len() >= 256 * 1024 || line.text.len() > 16 * 1024 {
                omitted = true;
            } else {
                shown.push(char::from(line.sign));
                shown.push_str(&line.number.to_string());
                shown.push_str("   ");
                shown.push_str(&label(line.text.strip_suffix(b"\n").unwrap_or(line.text)));
                shown.push('\n');
            }
        }
        Ok(())
    })?;
    if omitted {
        shown.push_str("Some selected lines are too long to display here.");
    }
    Ok(shown)
}

pub(in crate::stage) fn execute(
    task: &Task<'_>,
    action: Action,
    plan: &Preview,
) -> Result<Success, Problem> {
    let mut args = vec![
        "-c",
        "apply.ignoreWhitespace=no",
        "apply",
        "--whitespace=nowarn",
    ];
    if action != Action::Discard {
        args.push("--cached");
    }
    if action != Action::Stage {
        args.push("--reverse");
    }
    for check in [true, false] {
        let mut command = args.iter().map(OsString::from).collect::<Vec<_>>();
        if check {
            command.push("--check".into());
        }
        command.push("-".into());
        let output = task.git(&command, &plan.proof, &[], &[0, 1, 128])?;
        if output.code != 0 {
            return Err(Problem::new(
                "Git could not apply just these lines. Check the index lock, refresh and review the selection again.",
            ));
        }
    }
    Ok(Success::new(match action {
        Action::Stage => "Staged selected lines",
        Action::Unstage => "Unstaged selected lines",
        Action::Discard => "Discarded selected lines",
        Action::Delete | Action::DeleteFolder(_) => return Err(Problem::invalid()),
    }))
}
