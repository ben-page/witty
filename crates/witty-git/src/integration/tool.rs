//! Git mergetool normally stages its result. Give it a private working tree
//! and a one-path index so only a successful, revalidated save reaches the user.

use super::working::read_text_file;
use crate::write::Task;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::DirBuilderExt as _;
use std::path::PathBuf;
use witty_core::git::write::Problem;
use witty_platform::{FileStamp, random_nonce};

fn unavailable() -> Problem {
    Problem::new("Could not create or verify the private merge tool files.")
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Self, Problem> {
        let nonce = random_nonce().map_err(|_| unavailable())?;
        let parent = std::env::temp_dir()
            .canonicalize()
            .map_err(|_| unavailable())?;
        let path = parent.join(format!("witty-merge-{nonce}"));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .map_err(|_| unavailable())?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The command is private evidence, never sent as an argument or logged.
pub(super) fn configuration(task: &Task<'_>) -> Result<Vec<u8>, Problem> {
    let name = task
        .read
        .paths(&["config", "--get", "merge.tool"], &[], 256, true)?;
    let tool = name.bytes.trim_ascii();
    if name.cut
        || tool.is_empty()
        || !tool
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(b))
    {
        return Err(Problem::new(
            "Configure merge.tool in Git before opening an external tool.",
        ));
    }
    let tool = str::from_utf8(tool).map_err(|_| Problem::invalid())?;
    let mut proof = tool.as_bytes().to_vec();
    for field in ["cmd", "path", "trustExitCode"] {
        let key = format!("mergetool.{tool}.{field}");
        let value = task
            .read
            .paths(&["config", "--get", &key], &[], 65536, true)?;
        if value.cut {
            return Err(Problem::invalid());
        }
        proof.push(0);
        proof.extend(value.bytes);
    }
    Ok(proof)
}

pub(super) fn run(
    task: &Task<'_>,
    records: &[u8],
    path: &OsStr,
    bytes: &[u8],
) -> Result<Vec<u8>, Problem> {
    let scratch = Scratch::new()?;
    let tree = scratch.0.join("tree");
    let index = scratch.0.join("index");
    let dest = tree.join(path);
    fs::create_dir_all(dest.parent().ok_or_else(unavailable)?).map_err(|_| unavailable())?;
    fs::write(&dest, bytes).map_err(|_| unavailable())?;
    let env = [("GIT_INDEX_FILE", index.as_os_str())];
    let mut args: Vec<OsString> = vec![
        "-C".into(),
        tree.as_os_str().to_owned(),
        "--git-dir".into(),
        task.id.git_dir.path.clone().into(),
        "--work-tree".into(),
        tree.into_os_string(),
        "-c".into(),
        "mergetool.keepBackup=false".into(),
    ];
    let root = args.len();
    args.extend(["update-index", "-z", "--index-info"].map(OsString::from));
    task.git(&args, records, &env, &[0])?;
    args.truncate(root);
    args.extend(["mergetool", "--no-prompt", "--"].map(OsString::from));
    args.push(path.to_owned());
    task.control
        .progress("Waiting for the configured merge tool…");
    task.git(&args, &[], &env, &[0])?;
    if dest.canonicalize().map_err(|_| unavailable())? != dest {
        return Err(unavailable());
    }
    let meta = fs::symlink_metadata(&dest).map_err(|_| unavailable())?;
    read_text_file(&dest, FileStamp::of(&meta))
}
