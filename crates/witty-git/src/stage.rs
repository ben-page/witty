//! Staging and commits. `stamp` captures review evidence. `files` handles exact paths,
//! `partial` builds and checks selected byte patches, and `compose` owns the Git commit workflow.

use crate::write::Task;
use std::fmt::Write as _;
use witty_core::git::{
    stage::Request,
    write::{Prepared, Preview as Plan, Problem, Success},
};

mod compose;
pub(crate) mod files;
mod nested;
mod partial;
mod stamp;
pub(crate) use stamp::{checked_path, integration_proof, proof, receipt, snapshot};

pub(crate) fn label(path: &[u8]) -> String {
    let mut result = String::new();
    for chunk in path.utf8_chunks() {
        for c in chunk.valid().chars() {
            if c == '\\' || witty_core::git::label_control(c) {
                result.extend(c.escape_debug());
            } else {
                result.push(c);
            }
        }
        for b in chunk.invalid() {
            let _ = write!(result, "\\x{b:02x}");
        }
    }
    result
}

pub(crate) fn prepare(task: &Task<'_>, request: &Request) -> Result<Prepared, Problem> {
    if !matches!(request, Request::Compose { .. })
        && std::path::Path::new(&task.id.git_dir.path)
            .join("index.lock")
            .symlink_metadata()
            .is_ok()
    {
        return Err(Problem::new(
            "Git’s index is locked. Wait for the other writer or inspect the lock before retrying. Witty will not remove it.",
        ));
    }
    match request {
        Request::TrashRepository(row) => nested::prepare(task, *row).map(Prepared::Confirm),
        Request::Partial {
            action,
            review,
            selection,
        } => partial::prepare(task, *action, *review, selection).map(Prepared::Confirm),
        Request::Files { action, rows } => {
            files::prepare(task, *action, rows).map(Prepared::Confirm)
        }
        Request::Compose { template } => {
            Ok(Prepared::Details(witty_core::git::write::Details::Stage(
                Box::new(compose::details(task, template.as_deref())?),
            )))
        }
        Request::Commit(draft) => compose::prepare(task, draft).map(Prepared::Confirm),
    }
}

pub(crate) fn apply(task: &Task<'_>, request: &Request, plan: &Plan) -> Result<Success, Problem> {
    match request {
        Request::TrashRepository(row) => nested::apply(task, *row),
        Request::Partial { action, .. } => partial::execute(task, *action, plan),
        Request::Files { action, rows } => files::apply(task, *action, rows),
        Request::Commit(draft) => compose::apply(task, draft),
        Request::Compose { .. } => Err(Problem::invalid()),
    }
}
