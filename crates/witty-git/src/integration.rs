//! Integrating changes in one checked-out worktree. `markers` inspects Git's operation,
//! `index` reads the stages, `working` guards the result and `resolve` handles each action.
//! `ignored` checks for collisions with excluded files before integration or stash restoration.
//! The external `tool` operates on copies. `review` checks status before `sequence` starts or resumes Git.

use crate::runner::Run;
use crate::write::Task;
use std::fmt::Write as _;
use std::path::Path;
use witty_core::git::integration::{Kind, Ongoing, Request};
use witty_core::git::write::{Details, Prepared, Preview as Plan, Problem, Success};
use witty_core::git::{Identity, Snapshot};

pub(crate) mod ignored;
mod index;
mod markers;
mod resolve;
pub(crate) mod review;
mod sequence;
mod tool;
mod working;

/// Apply the same exclusion guard to a stash and its untracked parent.
pub(crate) fn guard_ignored(
    task: &Task<'_>,
    base: Option<&str>,
    incoming: &str,
) -> Result<(), Problem> {
    ignored::Paths::read(task)?.check(task, &review::changes(task, base, incoming)?)
}

pub(crate) fn ongoing(run: &Run<'_>, id: &Identity, s: &Snapshot) -> Option<Ongoing> {
    let path = s
        .files
        .iter()
        .find(|f| f.conflict)
        .map(|f| f.path.as_slice());
    operation(run, id, path).filter(|state| {
        state.kind != Kind::Squash
            || state.unresolved
            || s.files
                .iter()
                .any(|file| !matches!(file.xy[0], b'.' | b'?'))
    })
}

fn operation(run: &Run<'_>, id: &Identity, path: Option<&[u8]>) -> Option<Ongoing> {
    markers::inspect(Path::new(&id.git_dir.path), path.is_some()).or_else(|| {
        let target = index::stash(run, path?);
        let kind = if target.is_some() {
            Kind::Stash
        } else {
            Kind::Unmerged
        };
        Some(Ongoing {
            kind,
            target,
            unresolved: true,
            ..Ongoing::default()
        })
    })
}

/// Escape controls and invalid bytes in confirmation paths without using the
/// resulting label for Git or filesystem access.
pub(crate) fn display(path: &[u8]) -> String {
    let mut text = String::new();
    for chunk in path.utf8_chunks() {
        for c in chunk.valid().chars() {
            if witty_core::git::label_control(c) || c == '\\' {
                text.extend(c.escape_debug());
            } else {
                text.push(c);
            }
        }
        for byte in chunk.invalid() {
            let _ = write!(text, "\\x{byte:02x}");
        }
    }
    text
}

pub(crate) fn prepare(task: &Task<'_>, request: &Request) -> Result<Prepared, Problem> {
    match request {
        Request::Open(path) => Ok(Prepared::Details(Details::Integration(Box::new(
            resolve::open(task, path)?,
        )))),
        Request::Resolve(ticket, action) => {
            resolve::prepare(task, ticket, action).map(Prepared::Confirm)
        }
        Request::Start(_) | Request::Transition(_) => {
            sequence::prepare(task, request).map(Prepared::Confirm)
        }
    }
}

pub(crate) fn apply(task: &Task<'_>, request: &Request, _plan: &Plan) -> Result<Success, Problem> {
    match request {
        Request::Open(_) => Err(Problem::invalid()),
        Request::Resolve(ticket, action) => resolve::apply(task, ticket, action),
        Request::Start(_) | Request::Transition(_) => sequence::apply(task, request),
    }
}
