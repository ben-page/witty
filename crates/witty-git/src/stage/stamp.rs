//! Capture private file evidence without running clean filters or updating the index.
//! Review reads are best effort. An incomplete stamp can never authorize a write.

use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs,
    io::ErrorKind,
    os::unix::{ffi::OsStrExt as _, fs::MetadataExt as _},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use crate::{
    parse,
    read::{RECORD_BYTES, literal},
    runner::Run,
    write::Task,
};
use witty_core::git::{
    Identity, MAX_PATH, Preview, Query, Scope, Snapshot,
    stage::{Facts, Receipt, Stamp},
    write::Problem,
};

/// Cap the raw bytes hashed per status and leave time for the rest of the read.
const HASH_BUDGET: u64 = 64 * 1024 * 1024;
const ARGS: usize = 64 * 1024;

// Use the snapshot's remaining budget even on slow mounts. During post-hook
// inspection, limit the same work to a normal read instead of the write deadline.
fn bounded<'a>(read: &'a Run<'_>) -> Run<'a> {
    Run {
        git: read.git,
        folder: read.folder,
        cancelled: read.cancelled,
        deadline: read
            .deadline
            .checked_sub(Duration::from_millis(40))
            .unwrap_or(read.deadline)
            .min(Instant::now() + read.git.read_limit),
    }
}

pub(crate) fn snapshot(read: &Run<'_>, id: &Identity, board: &mut Snapshot) {
    let run = bounded(read);
    let paths = board
        .files
        .iter()
        .flat_map(|f| std::iter::once(f.path.as_slice()).chain(f.original.as_deref()));
    board.stage = capture(&run, id, paths);
    board.stage.staged = staged(&run);
}

pub(crate) fn receipt(
    read: &Run<'_>,
    id: &Identity,
    query: &Query,
    preview: &Preview,
) -> Option<Receipt> {
    let Query::File {
        scope,
        path,
        original,
        options,
    } = query
    else {
        return None;
    };
    if *scope == Scope::Conflict || preview.truncated {
        return None;
    }
    let paths = std::iter::once(path.as_slice()).chain(original.as_deref());
    Some(Receipt {
        scope: *scope,
        path: path.clone(),
        original: original.clone(),
        options: *options,
        facts: capture(&bounded(read), id, paths),
    })
}

pub(super) fn staged(run: &Run<'_>) -> Option<Vec<u8>> {
    let out = run
        .run(
            &[
                "diff",
                "--cached",
                "--raw",
                "--no-abbrev",
                "--no-renames",
                "--no-ext-diff",
                "--no-textconv",
                "--ignore-submodules=none",
                "-z",
                "--",
            ],
            RECORD_BYTES,
        )
        .ok()?;
    (!out.cut).then_some(out.bytes)
}

fn capture<'a>(run: &Run<'_>, id: &Identity, paths: impl Iterator<Item = &'a [u8]>) -> Facts {
    let branch = run
        .paths(
            &["symbolic-ref", "--quiet", "HEAD"],
            &[],
            MAX_PATH + 1,
            true,
        )
        .ok()
        .filter(|out| !out.cut)
        .map(|out| out.bytes);
    let mut facts = Facts {
        branch,
        ..Facts::default()
    };
    let mut budget = HASH_BUDGET;
    let mut batch = Vec::new();
    let mut size = 0;
    for path in paths {
        if run.remaining().is_err() {
            break;
        }
        // A nested checkout has a trailing slash in status. Capture its identity
        // without passing the directory as a recursive pathspec.
        if let Some(directory) = path.strip_suffix(b"/") {
            if let Ok(name) = literal(directory) {
                facts
                    .paths
                    .insert(path.to_vec(), working(&id.root.path, name));
            }
            continue;
        }
        let Ok(name) = literal(path) else { continue };
        if facts.paths.contains_key(path) {
            continue;
        }
        if size + path.len() + 1 > ARGS {
            inspect(run, id, &mut facts.paths, &batch, &mut budget);
            batch.clear();
            size = 0;
        }
        size += path.len() + 1;
        facts
            .paths
            .insert(path.to_vec(), working(&id.root.path, name));
        batch.push(name);
    }
    inspect(run, id, &mut facts.paths, &batch, &mut budget);
    facts
}

/// Do not cross a symlink in a parent. Missing parent directories also describe deletions.
pub(crate) fn checked_path(root: &str, name: &OsStr) -> Option<PathBuf> {
    let full = Path::new(root).join(name);
    let mut current = PathBuf::from(root);
    for part in Path::new(name).parent()?.components() {
        current.push(part);
        match current.symlink_metadata() {
            Ok(m) if m.is_dir() => {}
            Err(e) if e.kind() == ErrorKind::NotFound => break,
            _ => return None,
        }
    }
    Some(full)
}

/// Recheck each individual entry immediately before a reviewed move to Trash.
pub(super) fn removal_path(root: &str, name: &OsStr, reviewed: &Stamp) -> Result<PathBuf, Problem> {
    if reviewed.stat.is_none() || working(root, name).stat != reviewed.stat {
        return Err(Problem::stale());
    }
    checked_path(root, name).ok_or_else(Problem::stale)
}

fn working(root: &str, name: &OsStr) -> Stamp {
    let Some(path) = checked_path(root, name) else {
        return Stamp::default();
    };
    let mut stamp = Stamp::default();
    match path.symlink_metadata() {
        Ok(m) => {
            stamp.stat = Some([
                m.dev(),
                m.ino(),
                u64::from(m.mode()),
                m.len(),
                m.mtime().cast_unsigned(),
                m.mtime_nsec().cast_unsigned(),
                m.ctime().cast_unsigned(),
                m.ctime_nsec().cast_unsigned(),
            ]);
            if m.is_symlink() {
                stamp.content = fs::read_link(path)
                    .ok()
                    .map(|to| to.as_os_str().as_bytes().to_vec());
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => stamp.content = Some(Vec::new()),
        Err(_) => {}
    }
    stamp
}

type Entries = BTreeMap<Vec<u8>, Stamp>;

fn inspect(
    run: &Run<'_>,
    id: &Identity,
    entries: &mut Entries,
    batch: &[&OsStr],
    budget: &mut u64,
) {
    if batch.is_empty() {
        return;
    }
    index(run, entries, batch);
    let mut regular = Vec::new();
    for name in batch {
        if let Some([_, _, mode, len, ..]) = entries[name.as_bytes()].stat
            && mode & 0o170_000 == 0o100_000
            && len <= *budget
        {
            *budget -= len;
            regular.push(*name);
        }
    }
    if regular.is_empty() {
        return;
    }
    let Ok(out) = run.paths(
        &["hash-object", "--no-filters", "--"],
        &regular,
        regular.len() * 65,
        false,
    ) else {
        return;
    };
    if out.cut {
        return;
    }
    let mut hashes = out.bytes.split(|b| *b == b'\n');
    for name in regular {
        let Some(oid) = hashes.next().filter(|b| parse::oid(b)) else {
            return;
        };
        if let Some(stamp) = entries.get_mut(name.as_bytes())
            && stamp.stat == working(&id.root.path, name).stat
        {
            stamp.content = Some(oid.to_vec());
        }
    }
}

fn index(run: &Run<'_>, entries: &mut Entries, batch: &[&OsStr]) {
    let Ok(out) = run.paths(
        &["ls-files", "--stage", "-z", "--"],
        batch,
        RECORD_BYTES,
        false,
    ) else {
        return;
    };
    if out.cut {
        return;
    }
    let mut records: BTreeMap<_, Vec<u8>> = batch
        .iter()
        .map(|name| (name.as_bytes(), Vec::new()))
        .collect();
    for row in parse::records(&out) {
        let Some(tab) = row.iter().position(|b| *b == b'\t') else {
            return;
        };
        let Some(record) = records.get_mut(&row[tab + 1..]) else {
            return;
        };
        record.extend_from_slice(&row[..tab]);
        record.push(0);
    }
    for (path, data) in records {
        if let Some(stamp) = entries.get_mut(path) {
            stamp.index = Some(data);
        }
    }
}

fn field(bytes: &mut Vec<u8>, value: &[u8]) {
    bytes.extend_from_slice(&value.len().to_le_bytes());
    bytes.extend_from_slice(value);
}

fn incomplete() -> Problem {
    Problem::new(
        "Cannot verify all file bytes. Review a smaller set of regular files and links, then refresh.",
    )
}

fn checked_content<'a>(
    entry: &'a Stamp,
    index: &[u8],
    integration: bool,
) -> Result<&'a [u8], Problem> {
    if integration && let Some(records) = index.strip_suffix(&[0]) {
        let mut stages = records
            .split(|&b| b == 0)
            .map(|row| row.starts_with(b"160000 "));
        if stages.clone().any(|link| link) {
            if !stages.all(|link| link) {
                return Err(incomplete());
            }
            if let Some([_, _, mode, ..]) = entry.stat
                && mode & 0o170_000 == 0o040_000
            {
                return Ok(&[]);
            }
        }
    }
    entry.content.as_deref().ok_or_else(incomplete)
}

/// Shared by staging and stash.
/// Compare only the requested paths. A separate complete-set check belongs to bulk workflows.
pub(crate) fn proof(task: &Task<'_>, paths: &[&[u8]]) -> Result<Vec<u8>, Problem> {
    verified(task, paths, false)
}

/// Integration commands disable submodule recursion and use only gitlinks.
/// The pointer's exact index stages and directory identity remain in the proof.
pub(crate) fn integration_proof(task: &Task<'_>, paths: &[&[u8]]) -> Result<Vec<u8>, Problem> {
    verified(task, paths, true)
}

fn verified(task: &Task<'_>, paths: &[&[u8]], integration: bool) -> Result<Vec<u8>, Problem> {
    let basis = &task.basis.board.stage;
    let now = capture(&task.read, task.id, paths.iter().copied());
    if basis.branch.is_none() || now.branch.is_none() {
        return Err(incomplete());
    }
    if now.branch != basis.branch {
        return Err(Problem::stale());
    }
    let mut data = Vec::new();
    field(&mut data, now.branch.as_deref().ok_or_else(incomplete)?);
    for &path in paths {
        let entry = now.paths.get(path).ok_or_else(incomplete)?;
        let reviewed = basis.paths.get(path).ok_or_else(incomplete)?;
        let reviewed_index = reviewed.index.as_deref().ok_or_else(incomplete)?;
        checked_content(reviewed, reviewed_index, integration)?;
        if entry != reviewed {
            return Err(Problem::stale());
        }
        field(&mut data, path);
        let index = entry.index.as_deref().ok_or_else(incomplete)?;
        field(&mut data, index);
        field(&mut data, checked_content(entry, index, integration)?);
        for value in entry.stat.unwrap_or_default() {
            data.extend_from_slice(&value.to_le_bytes());
        }
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::{Stamp, checked_content, removal_path, working};
    #[test]
    fn a_replaced_file_is_not_unlinked_even_if_its_bytes_match() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_str().unwrap();
        let name = std::ffi::OsStr::new("untracked");
        let path = tmp.path().join(name);
        std::fs::write(&path, b"mine").unwrap();
        let original = working(root, name);
        assert_eq!(removal_path(root, name, &original).unwrap(), path);
        std::fs::rename(&path, tmp.path().join("previous")).unwrap();
        std::fs::write(&path, b"mine").unwrap();
        assert!(removal_path(root, name, &original).is_err());
    }

    #[test]
    fn only_an_indexed_gitlink_may_stand_in_for_directory_bytes_during_integration() {
        let links = b"160000 abc 2\x00160000 def 3\0";
        let mixed = b"160000 abc 2\x00100644 def 3\0";
        let mut entry = Stamp {
            stat: Some([0, 0, 0o040_755, 0, 0, 0, 0, 0]),
            ..Stamp::default()
        };
        assert!(checked_content(&entry, links, false).is_err());
        assert!(checked_content(&entry, links, true).is_ok());
        for index in [&b""[..], b"100644 abc 0\0", mixed] {
            assert!(checked_content(&entry, index, true).is_err());
        }
        entry.stat = None;
        assert!(checked_content(&entry, links, true).is_err());
        entry.content = Some(Vec::new());
        assert!(checked_content(&entry, mixed, true).is_err());
        assert!(checked_content(&entry, links, true).is_ok());
        assert!(checked_content(&entry, b"100644 abc 0\0", true).is_ok());
    }
}
