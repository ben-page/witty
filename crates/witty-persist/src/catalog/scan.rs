//! Discover workspace folders without invoking Git, reading repository configuration,
//! following child symlinks or descending into Git's private directory.

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read};
use std::path::Path;
use witty_core::StoreError;

use super::io_err;

pub(super) fn directory(input: &str) -> Result<String, StoreError> {
    let path = Path::new(input);
    let invalid = || {
        io_err(
            "add",
            path,
            io::Error::other("Choose an existing absolute directory."),
        )
    };
    if !path.is_absolute() {
        return Err(invalid());
    }
    let canonical = path
        .canonicalize()
        .map_err(|e| io_err("resolve", path, e))?;
    if !canonical.is_dir() {
        return Err(invalid());
    }
    canonical
        .into_os_string()
        .into_string()
        .map_err(|_| invalid())
}

/// A linked checkout points at `<common Git directory>/worktrees/<id>`. Inspect
/// only the marker itself. Its target can be relative, missing or outside the scan.
/// Submodules and repositories with separate Git directories also use files.
fn workspace_marker(entry: &fs::DirEntry, kind: fs::FileType) -> io::Result<bool> {
    if !kind.is_file() {
        return Ok(kind.is_dir());
    }
    let file = witty_platform::open_read_no_follow(&entry.path())?;
    let mut bytes = Vec::new();
    file.take(8192).read_to_end(&mut bytes)?;
    let Some(target) = bytes.strip_prefix(b"gitdir: ") else {
        return Ok(true);
    };
    let target = String::from_utf8_lossy(target.trim_ascii_end());
    Ok(!Path::new(target.as_ref())
        .parent()
        .is_some_and(|parent| parent.ends_with("worktrees")))
}

pub(super) fn discover(
    root: &str,
    warning: &mut Option<String>,
) -> Result<BTreeSet<String>, StoreError> {
    // A saved root is already canonical. If any ancestor now redirects through
    // a symlink, leave the previous scan intact until the user chooses a new root.
    let path = Path::new(root);
    if path.canonicalize().map_err(|e| io_err("scan", path, e))? != path {
        return Err(io_err(
            "scan",
            path,
            io::Error::other("The directory now points elsewhere."),
        ));
    }
    let mut folders = BTreeSet::new();
    let mut pending = vec![Path::new(root).to_owned()];
    while let Some(dir) = pending.pop() {
        let problem = |e| io_err("scan", &dir, e);
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if dir == Path::new(root) => return Err(problem(e)),
            Err(e) => {
                warning.get_or_insert_with(|| problem(e).to_string());
                continue;
            }
        };
        for entry in entries {
            let result = entry.and_then(|entry| Ok((entry.file_type()?, entry)));
            match result {
                Err(e) => {
                    warning.get_or_insert_with(|| problem(e).to_string());
                }
                Ok((kind, entry)) if entry.file_name() == ".git" => {
                    match workspace_marker(&entry, kind) {
                        Ok(false) => continue,
                        Err(e) => {
                            warning.get_or_insert_with(|| problem(e).to_string());
                            continue;
                        }
                        Ok(true) => {}
                    }
                    if let Some(path) = dir.to_str() {
                        folders.insert(path.to_owned());
                    } else {
                        warning.get_or_insert_with(|| "Skipped a non-UTF-8 workspace path.".into());
                    }
                }
                Ok((kind, entry)) if kind.is_dir() => pending.push(entry.path()),
                Ok(_) => {}
            }
        }
    }
    Ok(folders)
}
