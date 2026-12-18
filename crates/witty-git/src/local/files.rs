//! Byte-exact comparison inputs. Never use repository filters to load previews.
use super::{Problem, Task, parse};
use crate::{read::literal, stage};
use std::{
    io::{ErrorKind, Read as _},
    path::Path,
};
use witty_core::git::local::Target;
use witty_platform::{FileStamp, open_read_no_follow};
const LIMIT: usize = 7 * 1024 * 1024;
pub(super) type Pair = [Option<Vec<u8>>; 2];

fn unsupported() -> Problem {
    Problem::new(
        "Choose a regular file of at most 7 MiB per side. Links, submodules and unresolved conflicts are unavailable.",
    )
}

pub(crate) fn disk(path: &Path, limit: usize) -> Result<(Option<Vec<u8>>, FileStamp), Problem> {
    let meta = match path.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok((None, FileStamp::absent())),
        Ok(m) if m.is_file() && m.len() <= limit as u64 => m,
        _ => return Err(unsupported()),
    };
    let stamp = FileStamp::of(&meta);
    let mut file = open_read_no_follow(path).map_err(|_| unsupported())?;
    let check = |file: &std::fs::File| file.metadata().is_ok_and(|m| FileStamp::of(&m) == stamp);
    if !check(&file) {
        return Err(Problem::stale());
    }
    let mut bytes = Vec::new();
    file.by_ref()
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| unsupported())?;
    if !check(&file) || bytes.len() as u64 != meta.len() {
        return Err(Problem::stale());
    }
    Ok((Some(bytes), stamp))
}

fn blob(task: &Task<'_>, tree: Option<&str>, path: &[u8]) -> Result<Option<Vec<u8>>, Problem> {
    let args = match tree {
        Some(oid) if parse::oid(oid.as_bytes()) => vec!["ls-tree", "-z", oid, "--"],
        Some(_) => return Err(Problem::invalid()),
        None => vec!["ls-files", "-z", "--stage", "--"],
    };
    let out = task.read.paths(&args, &[literal(path)?], 65536, false)?;
    if out.cut {
        return Err(unsupported());
    }
    if out.bytes.is_empty() {
        return Ok(None);
    }
    let meta = out
        .bytes
        .strip_suffix(b"\0")
        .and_then(|s| s.strip_suffix(path))
        .and_then(|s| s.strip_suffix(b"\t"))
        .ok_or_else(unsupported)?;
    let fields = meta.split(|b| *b == b' ').collect::<Vec<_>>();
    let id = match fields.as_slice() {
        [b"100644" | b"100755", b"blob", id] if tree.is_some() => *id,
        [b"100644" | b"100755", id, b"0"] if tree.is_none() => *id,
        _ => return Err(unsupported()),
    };
    if !parse::oid(id) {
        return Err(unsupported());
    }
    let out = task
        .read
        .run(&["cat-file", "blob", &parse::label(id)], LIMIT)?;
    if out.cut {
        return Err(unsupported());
    }
    Ok(Some(out.bytes))
}

pub(super) fn working<'a>(
    task: &'a Task<'_>,
    row: u32,
) -> Result<&'a witty_core::git::File, Problem> {
    task.basis
        .board
        .files
        .get(row as usize)
        .filter(|_| !task.bare)
        .ok_or_else(Problem::stale)
}

pub(super) fn pair(task: &Task<'_>, target: &Target) -> Result<Pair, Problem> {
    let pair = match target {
        Target::Working { row, staged } => {
            let file = working(task, *row)?;
            if file.conflict {
                return Err(unsupported());
            }
            let path = &file.path;
            let origin = file.original.as_deref().unwrap_or(path);
            if *staged {
                let base = task
                    .basis
                    .board
                    .head
                    .as_deref()
                    .map(|id| blob(task, Some(id), origin))
                    .transpose()?
                    .flatten();
                [base, blob(task, None, path)?]
            } else {
                let absolute = stage::checked_path(task.read.folder, literal(path)?)
                    .ok_or_else(unsupported)?;
                let old = if matches!(file.xy[1], b'R' | b'C') {
                    origin
                } else {
                    path
                };
                [blob(task, None, old)?, disk(&absolute, LIMIT)?.0]
            }
        }
        Target::History {
            range,
            path,
            original,
        } => {
            let (from, to) = task.read.bases(range)?;
            let old = from
                .as_deref()
                .map(|id| blob(task, Some(id), original.as_deref().unwrap_or(path)))
                .transpose()?
                .flatten();
            [old, blob(task, Some(&to), path)?]
        }
        _ => return Err(Problem::invalid()),
    };
    if pair.iter().all(Option::is_none) {
        return Err(Problem::stale());
    }
    Ok(pair)
}

pub(super) fn absolute(task: &Task<'_>, row: u32) -> Result<std::path::PathBuf, Problem> {
    let path = literal(&working(task, row)?.path)?;
    let full = stage::checked_path(task.read.folder, path).ok_or_else(unsupported)?;
    if !full.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Err(unsupported());
    }
    Ok(full)
}
