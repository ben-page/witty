//! Only direct, full object names from Git can serve as a push source or lease.
//! The remote-tracking cache is for display and is never a substitute for the peer.
use super::{Preview, Problem, Task, config, name};
use crate::{parse, read::RECORD_BYTES};
use std::collections::BTreeMap;
pub(super) type Refs = BTreeMap<String, String>;

fn too_many() -> Problem {
    Problem::new("Git returned more references than can be checked in one review.")
}

fn alias(task: &Task<'_>, full: &str) -> Result<Option<String>, Problem> {
    let out = task.read.paths(
        &["symbolic-ref", "--no-recurse", "--quiet", full],
        &[],
        4096,
        true,
    )?;
    if out.cut {
        return Err(Problem::invalid());
    }
    if out.bytes.is_empty() {
        return Ok(None);
    }
    let target = std::str::from_utf8(&out.bytes)
        .ok()
        .and_then(|s| s.strip_suffix('\n'))
        .ok_or_else(Problem::invalid)?;
    Ok(Some(target.to_owned()))
}

fn symbolic() -> Problem {
    Problem::new(
        "A symbolic tracking ref could redirect this change. Inspect the remote's tracking refs in a terminal.",
    )
}

/// Explicit push and pull follow symbolic refs even if the referent is missing.
/// for-each-ref omits such dangling aliases, so check the exact destination too.
pub(super) fn direct(task: &Task<'_>, remote: &str, branch: &str) -> Result<(), Problem> {
    if alias(task, &format!("refs/remotes/{remote}/{branch}"))?.is_some() {
        return Err(symbolic());
    }
    Ok(())
}

pub(super) fn local(task: &Task<'_>, remote: &str) -> Result<Refs, Problem> {
    config::tracking(task, remote)?;
    let prefix = format!("refs/remotes/{remote}/");
    let default = alias(task, &format!("{prefix}HEAD"))?;
    if let Some(target) = &default {
        name(target.strip_prefix(&prefix).ok_or_else(symbolic)?)?;
    }
    let out = task.read.run(
        &[
            "for-each-ref",
            "--format=%(refname)%09%(objectname)%09%(symref)",
            &prefix,
        ],
        RECORD_BYTES,
    )?;
    if out.cut {
        return Err(too_many());
    }
    let mut refs = Refs::new();
    for line in std::str::from_utf8(&out.bytes)
        .map_err(|_| Problem::invalid())?
        .lines()
    {
        let mut parts = line.split('\t');
        let branch = parts
            .next()
            .and_then(|s| s.strip_prefix(&prefix))
            .ok_or_else(Problem::invalid)?;
        let oid = parts
            .next()
            .filter(|s| parse::oid(s.as_bytes()))
            .ok_or_else(Problem::invalid)?;
        match parts.next() {
            Some("") => {
                name(branch)?;
                refs.insert(branch.to_owned(), oid.to_owned());
            }
            Some(target) if branch == "HEAD" && default.as_deref() == Some(target) => {}
            _ => return Err(symbolic()),
        }
    }
    Ok(refs)
}

fn advertised(task: &Task<'_>, url: &str, pattern: &str) -> Result<Refs, Problem> {
    config::stable(task, url)?;
    task.control.progress("Checking advertised remote refs…");
    let out = task.transport(&["ls-remote", "--refs", "--symref", "--", url, pattern])?;
    if out.cut {
        return Err(too_many());
    }
    let mut refs = Refs::new();
    for line in std::str::from_utf8(&out.stdout)
        .map_err(|_| Problem::invalid())?
        .lines()
    {
        let (oid, full) = line.split_once('\t').ok_or_else(Problem::invalid)?;
        if oid.starts_with("ref: ") {
            return Err(Problem::new(
                "The remote advertises a symbolic branch or tag. Inspect the destination before continuing.",
            ));
        }
        if !parse::oid(oid.as_bytes()) || refs.insert(full.into(), oid.into()).is_some() {
            return Err(Problem::new("Git returned an ambiguous remote ref."));
        }
    }
    Ok(refs)
}

pub(super) fn branches(task: &Task<'_>, url: &str) -> Result<Refs, Problem> {
    advertised(task, url, "refs/heads/*")?
        .into_iter()
        .map(|(full, oid)| {
            let branch = full
                .strip_prefix("refs/heads/")
                .ok_or_else(Problem::invalid)?;
            name(branch)?;
            Ok((branch.to_owned(), oid))
        })
        .collect()
}

pub(super) fn remote(task: &Task<'_>, url: &str, full: &str) -> Result<Option<String>, Problem> {
    Ok(advertised(task, url, full)?.remove(full))
}

pub(super) fn current(task: &Task<'_>, full: &str) -> Result<String, Problem> {
    let out = task
        .read
        .run(&["show-ref", "--verify", "--hash", "--", full], 128)
        .map_err(|_| Problem::stale())?;
    let oid = out
        .bytes
        .strip_suffix(b"\n")
        .filter(|s| parse::oid(s))
        .ok_or_else(Problem::stale)?;
    Ok(parse::label(oid))
}

pub(super) fn pin(plan: &mut Preview, id: &str) {
    plan.proof.extend_from_slice(id.as_bytes());
    plan.proof.push(0);
}

pub(super) fn expected(plan: &Preview) -> Result<&str, Problem> {
    let value = plan
        .proof
        .split(|b| *b == 0)
        .next()
        .ok_or_else(Problem::invalid)?;
    if !value.is_empty() && !parse::oid(value) {
        return Err(Problem::invalid());
    }
    std::str::from_utf8(value).map_err(|_| Problem::invalid())
}
