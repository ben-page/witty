//! Non-recursive submodule operations. A parent grant never grants access to
//! another checkout. Recheck both the indexed gitlink and the checked-out child.
//! The `address` module validates the submodule URL and any local overrides.

mod address;
use address::{address_error, default_remote, definition, effective};

use super::{
    Details, MAX_PATH, Preview, Problem, RECORD_BYTES, Run, Success, Task, complete, manage, plan,
    setting,
};
use crate::parse::oid;
use std::{fmt::Write as _, path::Path};
use witty_core::git::{
    extensions::{Module, valid_path},
    remote::valid_url,
    valid_folder,
};

pub(super) fn parent(task: &Task<'_>) -> Result<Details, Problem> {
    if task.bare {
        return Err(Problem::invalid());
    }
    let root = Path::new(task.read.folder);
    // Git discovery is deliberately fenced at this checkout. Locate a potential
    // parent without executing Git there, then require its separate approval.
    for folder in root.ancestors().skip(1) {
        if !folder
            .join(".git")
            .try_exists()
            .map_err(|_| Problem::stale())?
        {
            continue;
        }
        let path = folder
            .to_str()
            .filter(|v| valid_folder(v))
            .ok_or_else(Problem::invalid)?;
        let relative = root
            .strip_prefix(folder)
            .ok()
            .and_then(Path::to_str)
            .ok_or_else(Problem::invalid)?;
        let id = task.read.git.trust.access(path, None)?.id.ok_or_else(|| {
            Problem::new(
                "Open and approve the enclosing repository before looking up its submodule.",
            )
        })?;
        let run = task.read.at(path);
        run.identify(Some(&id))?;
        if gitlink(&run, relative)?.is_some() {
            return Ok(Details::Parent(Some(path.to_owned())));
        }
        break;
    }
    Ok(Details::Parent(None))
}

fn gitlink(run: &Run<'_>, relative: &str) -> Result<Option<String>, Problem> {
    let out = complete(
        run,
        &["ls-files", "--stage", "-z", "--", relative],
        MAX_PATH + 128,
    )?;
    let target = out
        .strip_prefix(b"160000 ")
        .and_then(|v| v.strip_suffix(format!(" 0\t{relative}\0").as_bytes()))
        .filter(|v| oid(v));
    Ok(target.map(|b| String::from_utf8_lossy(b).into_owned()))
}

fn paths<'a>(task: &'a Task<'_>, row: u32) -> Result<(&'a str, &'a str), Problem> {
    let absolute = task
        .basis
        .board
        .submodules
        .get(row as usize)
        .ok_or_else(Problem::invalid)?;
    let relative = Path::new(absolute)
        .strip_prefix(task.read.folder)
        .ok()
        .and_then(Path::to_str)
        .filter(|p| valid_path(p))
        .ok_or_else(Problem::invalid)?;
    Ok((absolute, relative))
}

fn initialized(task: &Task<'_>, path: &str, op: Module) -> Result<bool, Problem> {
    let root = Path::new(path);
    let relative = root
        .strip_prefix(task.read.folder)
        .map_err(|_| Problem::invalid())?;
    crate::stage::checked_path(task.read.folder, relative.as_os_str())
        .ok_or_else(Problem::invalid)?;
    match root.symlink_metadata() {
        Ok(m) if m.is_dir() => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        _ => {
            return Err(Problem::new(
                "Submodule paths must be directories without symlinks.",
            ));
        }
    }
    if op == Module::Init {
        return Ok(false);
    }
    if root
        .join(".git")
        .try_exists()
        .map_err(|_| Problem::stale())?
    {
        return Ok(true);
    }
    if op == Module::Update
        && root
            .read_dir()
            .map_err(|_| Problem::stale())?
            .next()
            .is_some()
    {
        return Err(Problem::new(
            "The submodule destination contains files. Inspect the directory before updating.",
        ));
    }
    Ok(false)
}

fn child(
    task: &Task<'_>,
    path: &str,
    op: Module,
    proof: &mut Vec<u8>,
) -> Result<Option<String>, Problem> {
    if !initialized(task, path, op)? {
        return Ok(None);
    }
    let pin = task.read.git.trust.access(path, None)?.id.ok_or_else(|| {
        Problem::new("Open and approve the submodule first. It has its own repository settings.")
    })?;
    let run = task.read.at(path);
    run.identify(Some(&pin))?;
    let head = run.head_state()?;
    if op == Module::Update {
        let status = complete(
            &run,
            &[
                "status",
                "--porcelain=v2",
                "-z",
                "--ignore-submodules=none",
                "--ignored=matching",
                "--untracked-files=all",
            ],
            RECORD_BYTES,
        )?;
        if !status.is_empty()
            || crate::integration::ongoing(&run, &pin, &witty_core::git::Snapshot::default())
                .is_some()
        {
            return Err(Problem::new(
                "Finish any operation and review changes, ignored or untracked files in the submodule first.",
            ));
        }
    }
    proof.extend(format!("\0{pin:?}").as_bytes());
    let branch = head
        .branch
        .as_deref()
        .and_then(|s| s.strip_prefix("refs/heads/"));
    let mut stamp = format!(
        "{} at {}",
        branch.unwrap_or("Detached HEAD"),
        head.head.as_deref().ok_or_else(Problem::invalid)?
    );
    let name = default_remote(&run, branch)?;
    let out = complete(
        &run,
        &["remote", "get-url", "--all", "--", &name],
        MAX_PATH + 1,
    )?;
    let url = std::str::from_utf8(&out)
        .ok()
        .and_then(|s| s.strip_suffix('\n'))
        .filter(|s| valid_url(s))
        .ok_or_else(address_error)?;
    let _ = write!(stamp, "\nCurrent {name} URL  {url}");
    Ok(Some(stamp))
}

pub(super) fn prepare(task: &Task<'_>, row: u32, op: Module) -> Result<Preview, Problem> {
    manage::idle(task)?;
    let (path, relative) = paths(task, row)?;
    let target = gitlink(&task.read, relative)?.ok_or_else(Problem::stale)?;
    let (name, url, mut proof) = definition(task, relative)?;
    let local = setting(&task.read, &format!("submodule.{name}.url"))?;
    if local.as_deref().is_some_and(|s| !valid_url(s)) {
        return Err(address_error());
    }
    if op == Module::Sync && local.is_none() {
        return Err(Problem::new(
            "Initialize this submodule before synchronizing its URL.",
        ));
    }
    if op == Module::Init && local.is_some() {
        return Err(Problem::new(
            "This submodule is already registered. Use Update to check it out or Sync to copy the URL.",
        ));
    }
    let current = child(task, path, op, &mut proof)?;
    let mut desc = format!("{path}\nIndexed commit  {target}\n.gitmodules  {url}");
    if let Some(url) = &local {
        let _ = write!(desc, "\nRegistered URL  {url}");
    }
    if let Some(state) = &current {
        let _ = write!(desc, "\nCurrent checkout  {state}");
    }
    let address = if op == Module::Update {
        local.as_deref().unwrap_or(&url)
    } else {
        &url
    };
    let resolved = effective(&task.read, address)?;
    if resolved != address {
        let _ = write!(desc, "\nGit resolves this to  {resolved}");
    }
    let (title, button, action) = match op {
        Module::Init => (
            "Initialize submodule",
            "Initialize",
            "Register the URL in the parent configuration. No files are downloaded.",
        ),
        Module::Sync => (
            "Synchronize submodule URL",
            "Sync",
            "Copy the URL from .gitmodules to the parent and any checked-out submodule.",
        ),
        Module::Update => (
            "Update submodule",
            "Update",
            "Initialize if needed, fetch missing objects and check out the recorded commit. The submodule may enter detached HEAD. Save any local commits on a branch first.",
        ),
    };
    desc.push_str("\n\n");
    desc.push_str(action);
    let mut p = plan(title, button, desc, proof);
    p.destructive = op == Module::Update && current.is_some();
    Ok(p)
}

pub(super) fn apply(task: &Task<'_>, row: u32, op: Module) -> Result<Success, Problem> {
    let (_, path) = paths(task, row)?;
    match op {
        Module::Init => task.run(&["submodule", "init", "--", path]),
        Module::Sync => task.run(&["submodule", "sync", "--", path]),
        Module::Update => task.transport(&[
            "-c",
            "submodule.recurse=false",
            "submodule",
            "update",
            "--init",
            "--checkout",
            "--",
            path,
        ]),
    }
    .map_err(|mut e| {
        e.uncertain = true;
        e
    })?;
    Ok(Success::new(match op {
        Module::Init => "Registered the submodule. Use Update to check it out.",
        Module::Sync => "Synchronized the submodule URL.",
        Module::Update => "Updated the submodule to the recorded commit.",
    }))
}
