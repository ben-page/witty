//! Read the indexed definition and verify the displayed and effective addresses.

use super::{MAX_PATH, Problem, RECORD_BYTES, Run, Task, complete, setting, valid_path, valid_url};

pub(super) fn definition(
    task: &Task<'_>,
    relative: &str,
) -> Result<(String, String, Vec<u8>), Problem> {
    let modules = crate::extensions::root_file(task, ".gitmodules")?.ok_or_else(Problem::stale)?;
    let indexed = complete(
        &task.read,
        &["cat-file", "blob", ":.gitmodules"],
        RECORD_BYTES,
    )?;
    if modules != indexed {
        return Err(Problem::new(
            "Stage or restore changes to .gitmodules before continuing.",
        ));
    }
    let cfg = complete(
        &task.read,
        &[
            "config",
            "--no-includes",
            "--blob=:.gitmodules",
            "--null",
            "--list",
        ],
        RECORD_BYTES,
    )?;
    let entries = std::str::from_utf8(&cfg)
        .map_err(|_| Problem::invalid())?
        .split_terminator('\0')
        .filter_map(|e| e.split_once('\n'))
        .collect::<Vec<_>>();
    let mut names = entries
        .iter()
        .filter(|(_, p)| *p == relative)
        .filter_map(|(key, _)| key.strip_prefix("submodule.")?.strip_suffix(".path"));
    let name = names
        .next()
        .filter(|n| valid_path(n) && names.next().is_none())
        .ok_or_else(Problem::stale)?;
    let key = format!("submodule.{name}.url");
    let mut urls = entries.iter().filter(|(k, _)| *k == key).map(|(_, v)| *v);
    let url = urls
        .next()
        .filter(|_| urls.next().is_none())
        .ok_or_else(address_error)?;
    Ok((name.to_owned(), resolve(task, url)?, indexed))
}

pub(super) fn address_error() -> Problem {
    Problem::new(
        "Use a single submodule URL without credentials, query strings or fragments. Check .gitmodules and the local configuration.",
    )
}

// Relative submodule addresses are relative to the remote repository itself,
// not to its containing directory. The default is the branch remote, then origin.
fn resolve(task: &Task<'_>, url: &str) -> Result<String, Problem> {
    if valid_url(url) {
        return Ok(url.to_owned());
    }
    if !url.starts_with("./") && !url.starts_with("../") {
        return Err(address_error());
    }
    let branch = task
        .basis
        .board
        .walk
        .tips
        .branch
        .as_deref()
        .and_then(|r| r.strip_prefix("refs/heads/"));
    let remote = default_remote(&task.read, branch)?;
    let base = setting(&task.read, &format!("remote.{remote}.url"))?
        .unwrap_or_else(|| task.read.folder.to_owned());
    if !valid_url(&base) {
        return Err(address_error());
    }
    let mut parent = base.trim_end_matches('/');
    let mut name = url;
    while let Some(rest) = name.strip_prefix("../") {
        parent = parent.rsplit_once('/').ok_or_else(address_error)?.0;
        if parent.ends_with('/') || parent.ends_with(':') {
            return Err(address_error());
        }
        name = rest;
    }
    let suffix = name.strip_prefix("./").unwrap_or(name);
    let resolved = format!("{parent}/{suffix}");
    if !valid_path(suffix) || !valid_url(&resolved) {
        return Err(address_error());
    }
    Ok(resolved)
}

pub(super) fn default_remote(run: &Run<'_>, branch: Option<&str>) -> Result<String, Problem> {
    let remote = if let Some(name) = branch {
        setting(run, &format!("branch.{name}.remote"))?
    } else {
        None
    };
    let name = remote.unwrap_or_else(|| "origin".to_owned());
    if !witty_core::git::manage::valid_name(&name) {
        return Err(address_error());
    }
    Ok(name)
}

pub(super) fn effective(run: &Run<'_>, url: &str) -> Result<String, Problem> {
    let out = complete(run, &["ls-remote", "--get-url", "--", url], MAX_PATH + 1)?;
    std::str::from_utf8(&out)
        .ok()
        .and_then(|s| s.strip_suffix('\n'))
        .filter(|s| valid_url(s))
        .map(str::to_owned)
        .ok_or_else(address_error)
}
