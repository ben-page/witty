//! Working-result evidence and compare-before-replace saves. Never open a
//! symlink target, recurse into a directory or block on a special file.

use std::fs;
use std::io::{self, Read as _};
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use witty_core::git::integration::{Body, MAX_RESULT};
use witty_core::git::write::Problem;
use witty_platform::{
    FileMode, FileStamp, OnSymlink, ReplaceError, ReplaceOptions, open_read_no_follow, replace_file,
};

use super::{index, markers};
use crate::read::literal;

pub(super) struct Working {
    pub path: PathBuf,
    pub body: Body,
    stamp: FileStamp,
}

fn unavailable() -> Problem {
    Problem::new("Cannot safely inspect this conflict. Check the file type and folder permissions.")
}

fn destination(root: &Path, path: &[u8]) -> Result<PathBuf, Problem> {
    let relative = Path::new(literal(path)?);
    let mut parent = root.to_owned();
    for part in relative.parent().ok_or_else(Problem::invalid)?.components() {
        parent.push(part);
        match fs::symlink_metadata(&parent) {
            Ok(meta) if meta.is_dir() => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => break,
            _ => return Err(unavailable()),
        }
    }
    Ok(root.join(relative))
}

impl Working {
    pub fn read(
        root: &Path,
        path: &[u8],
        gitlink: bool,
        proof: &mut Vec<u8>,
    ) -> Result<Self, Problem> {
        let path = destination(root, path)?;
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                proof.push(0);
                return Ok(Self {
                    path,
                    body: Body::Deleted,
                    stamp: FileStamp::absent(),
                });
            }
            Err(_) => return Err(unavailable()),
        };
        proof.push(1);
        markers::stamp(proof, &meta);
        let stamp = FileStamp::of(&meta);
        let body = if meta.is_symlink() {
            let target = fs::read_link(&path).map_err(|_| unavailable())?;
            proof.extend(target.as_os_str().as_bytes());
            Body::Symlink
        } else if meta.is_file() {
            if meta.len() > MAX_RESULT as u64 {
                Body::Large
            } else {
                let bytes = read_text_file(&path, stamp)?;
                proof.extend(&bytes);
                index::body(bytes)
            }
        } else if meta.is_dir() && gitlink {
            Body::Gitlink
        } else {
            return Err(unavailable());
        };
        Ok(Self { path, body, stamp })
    }

    pub fn save(&self, bytes: &[u8]) -> Result<(), Problem> {
        if bytes.len() > MAX_RESULT || bytes.contains(&0) || str::from_utf8(bytes).is_err() {
            return Err(Problem::new(
                "The edited result must be UTF-8 text within the resolver size limit.",
            ));
        }
        let options = ReplaceOptions {
            mode: FileMode::KeepExisting,
            symlink: OnSymlink::ReplaceLink,
            sync_dir: true,
            unless_changed: Some(self.stamp),
        };
        replace_file(&self.path, bytes, &options).map_err(|error| match error {
            ReplaceError::Changed => Problem::stale(),
            ReplaceError::Io(_) => {
                Problem::new("Could not save the working file. Check its folder permissions.")
            }
        })
    }
}

pub(super) fn read_text_file(path: &Path, expected: FileStamp) -> Result<Vec<u8>, Problem> {
    let mut file = open_read_no_follow(path).map_err(|_| unavailable())?;
    let meta = file.metadata().map_err(|_| unavailable())?;
    if !meta.is_file() || meta.len() > MAX_RESULT as u64 || FileStamp::of(&meta) != expected {
        return Err(Problem::stale());
    }
    let mut bytes = Vec::new();
    file.by_ref()
        .take(MAX_RESULT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| unavailable())?;
    if bytes.len() as u64 != meta.len()
        || FileStamp::of(&file.metadata().map_err(|_| unavailable())?) != expected
    {
        return Err(Problem::stale());
    }
    Ok(bytes)
}
