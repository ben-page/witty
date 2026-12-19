//! A path-limited stash still records the complete index as its second parent.
//! Give Git a private index containing HEAD plus just the selected staged entries.
use super::{Problem, Task};
use crate::read::{RECORD_BYTES, literal};
use std::ffi::OsString;

pub(super) fn save(
    task: &Task<'_>,
    files: &[u32],
    args: &[&str],
    input: &[u8],
) -> Result<(), Problem> {
    let dir =
        tempfile::tempdir().map_err(|_| Problem::new("Cannot create a temporary stash index."))?;
    let path = dir.path().join("index");
    let run = |args: &[&str], data: &[u8]| {
        let cmd = args.iter().map(OsString::from).collect::<Vec<_>>();
        task.git(&cmd, data, &[("GIT_INDEX_FILE", path.as_os_str())], &[0])
    };
    let board = &task.basis.board;
    let mut entries = vec![];
    let mut paths = vec![];
    let mut restore = vec![];
    for &row in files {
        let file = board.files.get(row as usize).ok_or_else(Problem::stale)?;
        if matches!(file.xy[0], b'.' | b'?') {
            continue;
        }
        let name = &file.path;
        let record = board
            .stage
            .paths
            .get(name.as_slice())
            .and_then(|s| s.index.as_deref())
            .and_then(|r| r.strip_suffix(&[0]))
            .filter(|r| r.ends_with(b" 0") && !r.contains(&0))
            .ok_or_else(Problem::stale)?;
        entries.extend_from_slice(record);
        entries.push(b'\t');
        entries.extend_from_slice(name);
        entries.push(0);
        paths.push(literal(name)?);
        restore.extend_from_slice(name);
        restore.push(0);
    }
    run(&["read-tree", "HEAD"], &[])?;
    if entries.is_empty() {
        run(args, input)?;
        return Ok(());
    }
    run(&["update-index", "-z", "--index-info"], &entries)?;
    let head = board.head.as_ref().ok_or_else(Problem::stale)?;
    let index = run(&["write-tree"], &[])?.stdout;
    run(args, input)?;
    // Never clean up the live index if another writer changed the selected entries.
    let changed =
        || Problem::uncertain("Check the stash and selected staged files before continuing.");
    // A successful stash command alone does not prove the selected index was saved.
    let saved = task
        .run(&["rev-parse", "HEAD", "refs/stash^1", "refs/stash^2^{tree}"])
        .map_err(|_| changed())?;
    let mut expected = format!("{head}\n{head}\n").into_bytes();
    expected.extend(index);
    if saved.stdout != expected {
        return Err(changed());
    }
    let current = task
        .read
        .paths(
            &["ls-files", "--stage", "-z", "--"],
            &paths,
            RECORD_BYTES,
            false,
        )
        .map_err(|_| changed())?;
    if current.cut || current.bytes != entries {
        return Err(changed());
    }
    task.paths(
        &[
            "restore",
            "--staged",
            &format!("--source={head}"),
            "--pathspec-from-file=-",
            "--pathspec-file-nul",
        ],
        &[],
        &restore,
    )
    .map_err(|_| changed())?;
    Ok(())
}
