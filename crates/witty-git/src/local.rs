//! Local repository tools. The `documents` adapter owns user preferences and root
//! files. The `files` module reads both sides for `images` and `actions`.
//! The `selection` module resolves selected ignore rules and folders.
mod actions;
mod documents;
mod files;
mod selection;
pub(crate) use files::disk;
mod images;

use crate::{manage, parse, write::Task};
pub(super) use documents::Book;
use std::{io::Write as _, path::Path};
use witty_core::git::{
    local::{self, Details, Request},
    stage::Author,
    write::{self, Prepared, Preview, Problem, Success},
};

pub(crate) fn author(task: &Task<'_>) -> Result<Option<Author>, Problem> {
    let Some(body) = task.read.git.settings.get(task)? else {
        return Ok(None);
    };
    let settings = local::Settings::parse(&body).map_err(Problem::new)?;
    Ok(settings
        .active
        .and_then(|i| settings.profiles.get(i))
        .cloned())
}

pub(crate) fn prepare(task: &Task<'_>, request: &Request) -> Result<Prepared, Problem> {
    let details = |d| Ok(Prepared::Details(write::Details::Local(Box::new(d))));
    Ok(Prepared::Confirm(match request {
        Request::Folder(row) => return details(selection::folder(task, *row)?),
        Request::Ignore { rows, kind } => return details(selection::ignore(task, rows, *kind)?),
        Request::Read(doc) => {
            return details(Details::Document(*doc, documents::read(task, *doc)?));
        }
        Request::Images(target) => return details(Details::Images(images::read(task, target)?)),
        Request::Save { doc, before, after } => {
            documents::review(task, *doc, before.as_deref(), after)?
        }
        Request::Archive { commit, path } => archive(task, commit, path)?,
        Request::Run {
            settings,
            index,
            target,
        } => actions::prepare(task, settings, *index, target)?,
    }))
}

pub(crate) fn apply(
    task: &Task<'_>,
    request: &Request,
    plan: &Preview,
) -> Result<Success, Problem> {
    match request {
        Request::Save { doc, before, after } => {
            documents::save(task, *doc, before.as_deref(), after)
        }
        Request::Archive { path, .. } => export(path, plan),
        Request::Run {
            settings,
            index,
            target,
        } => actions::run(task, settings, *index, target, plan),
        Request::Read(_) | Request::Images(_) | Request::Folder(_) | Request::Ignore { .. } => {
            Err(Problem::invalid())
        }
    }
}

fn archive(task: &Task<'_>, commit: &str, path: &str) -> Result<Preview, Problem> {
    if !parse::oid(commit.as_bytes()) || Path::new(path).starts_with(&task.id.common.path) {
        return Err(Problem::invalid());
    }
    let stamp = manage::destination(path)?;
    let out = task
        .read
        .run(&["archive", "--format=zip", commit, "--"], 15 * 1024 * 1024)?;
    if out.cut {
        return Err(Problem::new(
            "The ZIP exceeds 15 MiB. Use git archive in a terminal for a larger export.",
        ));
    }
    let description = format!(
        "Export tracked files from {commit} to a new ZIP file.\n{path}\n{} bytes",
        out.bytes.len()
    );
    let mut proof = stamp;
    proof.extend(out.bytes);
    Ok(Preview {
        title: "Export archive".into(),
        confirm: "Create ZIP".into(),
        description,
        proof,
        ..Preview::default()
    })
}

fn export(path: &str, plan: &Preview) -> Result<Success, Problem> {
    let failed =
        || Problem::new("Could not create the ZIP. Choose a new path in a writable folder.");
    let parent = Path::new(path).parent().ok_or_else(failed)?;
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|_| failed())?;
    let stamp = manage::destination(path)?;
    let bytes = plan
        .proof
        .strip_prefix(stamp.as_slice())
        .ok_or_else(Problem::stale)?;
    file.write_all(bytes).map_err(|_| failed())?;
    file.as_file().sync_all().map_err(|_| failed())?;
    file.persist_noclobber(path).map_err(|_| failed())?;
    Ok(Success::new("Exported ZIP archive"))
}
