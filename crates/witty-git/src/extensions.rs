//! Repository tools use the existing supervised Git workers and confirmations.
//! `modules` checks nested checkouts, `signature` inspects immutable objects,
//! and `flow` and `lfs` implement the optional command families.

mod flow;
mod lfs;
mod modules;
mod signature;

use crate::{
    manage::{self, complete},
    read::RECORD_BYTES,
    runner::Run,
    write::Task,
};
use witty_core::git::{
    MAX_PATH,
    extensions::{Details, Request},
    write::{self, Prepared, Preview, Problem, Success},
};

pub(crate) fn prepare(task: &Task<'_>, action: &Request) -> Result<Prepared, Problem> {
    let info = match action {
        Request::Parent => modules::parent(task)?,
        Request::Commit(at) => signature::inspect(task, at, false)?,
        Request::Tag(row) => signature::tag(task, *row)?,
        Request::Submodule(row, op) => {
            return modules::prepare(task, *row, *op).map(Prepared::Confirm);
        }
        Request::Track(_) | Request::Lfs(..) => {
            return lfs::prepare(task, action).map(Prepared::Confirm);
        }
        Request::InitFlow | Request::Start(..) | Request::Finish(..) => {
            return flow::prepare(task, action).map(Prepared::Confirm);
        }
    };
    Ok(Prepared::Details(write::Details::Extensions(Box::new(
        info,
    ))))
}

pub(crate) fn apply(task: &Task<'_>, action: &Request, _: &Preview) -> Result<Success, Problem> {
    match action {
        Request::Submodule(row, op) => modules::apply(task, *row, *op),
        Request::Track(_) | Request::Lfs(..) => lfs::apply(task, action),
        Request::InitFlow | Request::Start(..) | Request::Finish(..) => flow::apply(task, action),
        Request::Parent | Request::Tag(_) | Request::Commit(_) => Err(Problem::invalid()),
    }
}

fn plan(title: &str, confirm: &str, description: String, proof: Vec<u8>) -> Preview {
    Preview {
        title: title.to_owned(),
        confirm: confirm.to_owned(),
        description,
        proof,
        ..Preview::default()
    }
}

fn helper(task: &Task<'_>, name: &str, guidance: &str) -> Result<Vec<u8>, Problem> {
    // Do not fall through to a repository alias when the optional binary is missing.
    let available = complete(&task.read, &["--list-cmds=main,others"], 65536)?;
    if !available
        .split(|&b| b == b'\n')
        .any(|s| s == name.as_bytes())
        || setting(&task.read, &format!("alias.{name}"))?.is_some()
    {
        return Err(Problem::new(guidance));
    }
    match complete(&task.read, &[name, "version"], 4096) {
        Ok(v) if !v.is_empty() => Ok(v),
        Err(e) if task.control.cancelled() => Err(e),
        _ => Err(Problem::new(guidance)),
    }
}

fn setting(run: &Run<'_>, key: &str) -> Result<Option<String>, Problem> {
    let out = run.paths(
        &["config", "--null", "--get-all", key],
        &[],
        MAX_PATH + 1,
        true,
    )?;
    if out.cut {
        return Err(Problem::invalid());
    }
    if out.bytes.is_empty() {
        return Ok(None);
    }
    let value = out.bytes.strip_suffix(&[0]).ok_or_else(Problem::invalid)?;
    let s = std::str::from_utf8(value).map_err(|_| Problem::invalid())?;
    if s.chars().any(witty_core::git::label_control) {
        return Err(Problem::invalid());
    }
    Ok(Some(s.to_owned()))
}

fn root_file(task: &Task<'_>, name: &str) -> Result<Option<Vec<u8>>, Problem> {
    let path = std::path::Path::new(task.read.folder).join(name);
    crate::local::disk(&path, RECORD_BYTES)
        .map(|(data, _)| data)
        .map_err(|_| {
            Problem::new(format!(
                "Check {name}. It must be a regular file of at most 2 MiB."
            ))
        })
}
