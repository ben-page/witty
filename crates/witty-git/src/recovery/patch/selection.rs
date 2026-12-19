//! Produce one complete apply-ready patch. The write worker regenerates it
//! before saving and checks every byte against the reviewed export.
use super::{OPTIONS, Problem, Task};
use crate::{
    read::{literal, verify_new},
    stage,
};
use std::{ffi::OsStr, fmt::Write as _};
use witty_core::git::{MAX_PATCH as LIMIT, stage::Action};

fn append(
    task: &Task<'_>,
    out: &mut Vec<u8>,
    args: &[&str],
    paths: &[&OsStr],
    new: bool,
) -> Result<(), Problem> {
    let patch = task
        .read
        .paths(args, paths, LIMIT.saturating_sub(out.len()), new)?;
    if patch.cut || patch.bytes.len() + out.len() > LIMIT {
        return Err(Problem::new(
            "The patch exceeds 512 KiB. Choose fewer files.",
        ));
    }
    out.extend(patch.bytes);
    Ok(())
}

pub(super) fn files(
    task: &Task<'_>,
    rows: &[u32],
    staged: bool,
    description: &mut String,
) -> Result<Vec<u8>, Problem> {
    if task.bare {
        return Err(Problem::invalid());
    }
    let action = if staged {
        Action::Unstage
    } else {
        Action::Stage
    };
    let rows = rows.iter().map(|&i| i as usize).collect::<Vec<_>>();
    let paths = stage::files::paths(task, action, &rows)?;
    stage::files::untracked(task, &rows)?;
    stage::proof(task, &paths)?;
    let mut args = vec!["diff"];
    args.extend(OPTIONS);
    if staged {
        args.push("--cached");
    }
    args.push("--");
    let mut bytes = vec![];
    let mut tracked = vec![];
    let mut new = vec![];
    for &i in &rows {
        let f = &task.basis.board.files[i];
        let path = literal(&f.path)?;
        let _ = write!(description, "\n{}", stage::label(&f.path));
        if f.xy == *b"??" {
            verify_new(task.read.folder, path)?;
            new.push(path);
        } else {
            tracked.push(path);
            if staged && f.xy[0] == b'R' {
                tracked.push(literal(f.original.as_deref().ok_or_else(Problem::stale)?)?);
            }
        }
    }
    if !tracked.is_empty() {
        append(task, &mut bytes, &args, &tracked, false)?;
    }
    let mut args = vec!["diff", "--no-index"];
    args.extend(OPTIONS);
    args.extend(["--", "/dev/null"]);
    for path in new {
        append(task, &mut bytes, &args, &[path], true)?;
    }
    Ok(bytes)
}
