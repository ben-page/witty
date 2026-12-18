//! Explicit Git LFS downloads and locks. Inspect the endpoint locally first,
//! never display raw helper diagnostics, and refuse stale attribute edits.

use super::{
    MAX_PATH, Preview, Problem, Request, Success, Task, complete, helper, manage, plan, setting,
};
use crate::parse::label;

use witty_core::git::{
    extensions::{Lfs, valid_path},
    manage::valid_name,
    remote::valid_url,
};

const INSTALL: &str = "Install Git LFS on the server PATH, remove any alias.lfs override and run git lfs install to enable large file support.";

pub(super) fn prepare(task: &Task<'_>, req: &Request) -> Result<Preview, Problem> {
    let mut proof = helper(task, "lfs", INSTALL)?;
    manage::idle(task)?;
    match req {
        Request::Track(pattern) => {
            if !valid_path(pattern) || pattern.starts_with(['!', '#']) {
                return Err(Problem::invalid());
            }
            stamp(task, ".gitattributes", &mut proof)?;
            Ok(plan(
                "Track files with Git LFS",
                "Track",
                format!(
                    "Add pattern to .gitattributes\n{pattern}\n\nMatching files may be marked modified. Review and stage the attributes file and affected files. Existing commits stay unchanged."
                ),
                proof,
            ))
        }
        Request::Lfs(remote, op) => {
            stamp(task, ".lfsconfig", &mut proof)?;
            let address = address(task, remote, op)?;
            let (button, description) = match op {
                Lfs::Fetch => (
                    "Fetch",
                    "Download the Git LFS objects for HEAD. The working files stay unchanged."
                        .to_owned(),
                ),
                Lfs::Pull => (
                    "Pull",
                    "Download Git LFS objects for HEAD and populate the working files.".to_owned(),
                ),
                Lfs::Locks => (
                    "List locks",
                    "Query the server for file locks and owners.".to_owned(),
                ),
                Lfs::Lock(path) | Lfs::Unlock(path) => {
                    check_file(task, path)?;
                    if matches!(op, Lfs::Lock(_)) {
                        ("Lock", format!("Request an exclusive lock on {path}"))
                    } else {
                        (
                            "Unlock",
                            format!(
                                "Release your lock on {path}. Other users' locks will not be forced."
                            ),
                        )
                    }
                }
            };
            if matches!(op, Lfs::Pull | Lfs::Fetch) && task.basis.board.head.is_none() {
                return Err(Problem::invalid());
            }
            if matches!(op, Lfs::Pull) {
                manage::clean(task)?;
            }
            Ok(plan(
                "Git LFS",
                button,
                format!("{address}\n\n{description}"),
                proof,
            ))
        }
        Request::Parent
        | Request::Submodule(..)
        | Request::Tag(_)
        | Request::Commit(_)
        | Request::Start(..)
        | Request::Finish(..)
        | Request::InitFlow => Err(Problem::invalid()),
    }
}

fn check_file(task: &Task<'_>, path: &str) -> Result<(), Problem> {
    if !valid_path(path) {
        return Err(Problem::invalid());
    }
    let file =
        crate::stage::checked_path(task.read.folder, path.as_ref()).ok_or_else(Problem::invalid)?;
    match file.symlink_metadata() {
        Ok(m) if m.is_file() => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        _ => Err(Problem::new("Choose a regular file without symlinks.")),
    }
}

fn stamp(task: &Task<'_>, name: &str, proof: &mut Vec<u8>) -> Result<(), Problem> {
    if let Some(data) = super::root_file(task, name)? {
        proof.push(1);
        proof.extend(data);
    } else {
        proof.push(0);
    }
    Ok(())
}

fn address(task: &Task<'_>, remote: &str, op: &Lfs) -> Result<String, Problem> {
    if !valid_name(remote) {
        return Err(Problem::invalid());
    }
    let invalid = || {
        Problem::new(
            "Check the Git LFS endpoint and remote URL. Use one address without credentials, query strings or fragments.",
        )
    };
    let bytes = complete(
        &task.read,
        &["remote", "get-url", "--all", "--", remote],
        MAX_PATH + 1,
    )?;
    let url = std::str::from_utf8(&bytes)
        .ok()
        .and_then(|s| s.strip_suffix('\n'))
        .filter(|s| valid_url(s))
        .ok_or_else(invalid)?;
    if matches!(op, Lfs::Lock(_) | Lfs::Unlock(_) | Lfs::Locks)
        && (setting(&task.read, "lfs.pushurl")?.is_some()
            || setting(&task.read, &format!("remote.{remote}.lfspushurl"))?.is_some()
            || setting(&task.read, &format!("remote.{remote}.pushurl"))?.is_some())
    {
        return Err(Problem::new(
            "Use a terminal for Git LFS locks with a separate push URL.",
        ));
    }
    let local = complete(&task.read, &["lfs", "env"], 65536)?;
    let text = std::str::from_utf8(&local).map_err(|_| invalid())?;
    let prefix = format!("Endpoint ({remote})=");
    let endpoint = text
        .lines()
        .find_map(|l| l.strip_prefix(&prefix))
        .or_else(|| text.lines().find_map(|l| l.strip_prefix("Endpoint=")))
        .and_then(|line| line.rsplit_once(" (auth="))
        .map(|(s, _)| s)
        .filter(|s| valid_url(s))
        .ok_or_else(invalid)?;
    Ok(format!("{remote}  {url}\nLFS endpoint  {endpoint}"))
}

pub(super) fn apply(task: &Task<'_>, req: &Request) -> Result<Success, Problem> {
    let (remote, op) = match req {
        Request::Track(pattern) => {
            task.run(&["lfs", "track", "--", pattern]).map_err(|_| {
                Problem::uncertain(
                    "Git LFS could not track this pattern. Check .gitattributes before retrying.",
                )
            })?;
            return Ok(Success::new(
                "Updated Git LFS tracking. Review .gitattributes before committing.",
            ));
        }
        Request::Lfs(remote, op) => (remote.as_str(), op),
        Request::Parent
        | Request::Submodule(..)
        | Request::Tag(_)
        | Request::Commit(_)
        | Request::Start(..)
        | Request::Finish(..)
        | Request::InitFlow => return Err(Problem::invalid()),
    };
    let arg = format!("--remote={remote}");
    let head = task.basis.board.head.as_deref().unwrap_or("HEAD");
    let args: &[&str] = match op {
        Lfs::Fetch => &["lfs", "fetch", remote, head],
        Lfs::Pull => &["lfs", "pull", remote],
        Lfs::Locks => &["lfs", "locks", &arg],
        Lfs::Lock(path) => &["lfs", "lock", &arg, "--", path],
        Lfs::Unlock(path) => &["lfs", "unlock", &arg, "--", path],
    };
    let out = task.transport(args).map_err(|mut p| {
        if matches!(op, Lfs::Lock(_) | Lfs::Unlock(_)) {
            p.message
                .push_str(" List locks to check whether another user has this file locked.");
            p.uncertain = true;
        }
        if matches!(op, Lfs::Pull) {
            p.uncertain = true;
        }
        p
    })?;
    Ok(match op {
        Lfs::Fetch => Success::new("Fetched Git LFS objects."),
        Lfs::Pull => Success::new("Pulled Git LFS objects."),
        Lfs::Locks => locks(&out.stdout, out.cut)?,
        Lfs::Lock(_) => Success::new("Acquired the Git LFS lock."),
        Lfs::Unlock(_) => Success::new("Released the Git LFS lock."),
    })
}

fn locks(bytes: &[u8], cut: bool) -> Result<Success, Problem> {
    let mut rows = Vec::new();
    for line in bytes.split(|&b| b == b'\n') {
        if line.is_empty() {
            continue;
        }
        let mut fields = line.split(|&b| b == b'\t');
        let (Some(path), Some(owner), Some(id), None) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            return Err(Problem::new("Git LFS returned an unreadable lock list."));
        };
        if !id.starts_with(b"ID:") {
            return Err(Problem::invalid());
        }
        rows.push(format!(
            "{} · {} · {}",
            label(path).trim_end(),
            label(owner).trim_end(),
            label(id)
        ));
    }
    if cut {
        return Err(Problem::new(
            "The lock list exceeds 128 KiB. Inspect the locks in a terminal.",
        ));
    }
    Ok(Success {
        message: format!("Git LFS locks: {}", rows.len()),
        detail: rows.join("\n"),
        ..Success::default()
    })
}
