//! Exact binary-capable Git patches. Keep the bytes behind the preview on the
//! server, so changing the file after approval cannot substitute another patch.

//! The `selection` module checks exact working files and builds binary diffs.
mod selection;
use super::{Preview, Problem, Success, Task, commit, complete, preview};
use crate::{integration, manage, parse};
use std::{
    io::{Read as _, Write as _},
    path::Path,
};
use witty_core::git::{MAX_PATCH, recovery::Source, valid_folder};

const OPTIONS: [&str; 10] = [
    "--binary",
    "--full-index",
    "--no-ext-diff",
    "--no-textconv",
    "--no-color",
    "--submodule=short",
    "--src-prefix=a/",
    "--dst-prefix=b/",
    "--no-relative",
    "--no-renames",
];

pub(super) fn export(task: &Task<'_>, source: &Source, path: &str) -> Result<Preview, Problem> {
    if Path::new(path).starts_with(&task.id.common.path) {
        return Err(Problem::invalid());
    }
    let stamp = manage::destination(path)?;
    let mut origin = String::new();
    let data = match source {
        Source::Files { staged, rows } => {
            origin.push_str(if *staged {
                "Selected staged changes"
            } else {
                "Selected unstaged changes"
            });
            selection::files(task, rows, *staged, &mut origin)?
        }
        Source::Range(range) => {
            let (from, to) = task.read.bases(range)?;
            let from = from.ok_or_else(Problem::invalid)?;
            origin = format!("{from} to {to}");
            let mut args = vec!["diff"];
            args.extend(OPTIONS);
            args.extend([&from, &to, "--"]);
            complete(&task.read, &args, MAX_PATCH)?
        }
        Source::Working | Source::Staged | Source::Commit(_) => {
            let mut args = match source {
                Source::Commit(at) => {
                    commit(task, at)?;
                    let parents =
                        complete(&task.read, &["rev-list", "--parents", "-1", at], 16384)?;
                    if parents.split(|b| *b == b' ').count() > 2 {
                        return Err(Problem::new("Choose a non-merge commit for patch export."));
                    }
                    origin.clone_from(at);
                    vec!["diff-tree", "--root", "-r", "-p", "--no-commit-id"]
                }
                Source::Staged => {
                    origin.push_str("Staged changes");
                    vec!["diff", "--cached"]
                }
                _ => {
                    origin.push_str("Tracked working files");
                    vec!["diff"]
                }
            };
            args.extend(OPTIONS);
            if let Source::Commit(at) = source {
                args.push(at);
            }
            args.push("--");
            complete(&task.read, &args, MAX_PATCH)?
        }
    };
    if data.is_empty() {
        return Err(Problem::new(
            "There are no changes to export from this selection.",
        ));
    }
    let text = format!(
        "{origin} → {path}\n{} bytes\n\n{}",
        data.len(),
        display(&data)
    );
    Ok(preview(
        "Export patch",
        "Save patch",
        text,
        proof(data, &stamp),
        false,
    ))
}

pub(super) fn save(path: &str, plan: &Preview) -> Result<Success, Problem> {
    let data = bytes(plan)?;
    let failed =
        || Problem::new("Cannot save a new patch file here. Choose a different name or folder.");
    let parent = Path::new(path).parent().ok_or_else(failed)?;
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|_| failed())?;
    if proof(data.to_vec(), &manage::destination(path)?) != plan.proof {
        return Err(Problem::stale());
    }
    file.write_all(data)
        .and_then(|()| file.as_file().sync_all())
        .map_err(|_| failed())?;
    file.persist_noclobber(path).map_err(|_| failed())?;
    Ok(Success::new(format!(
        "Exported {} bytes to {path}",
        data.len()
    )))
}

pub(super) fn import(task: &Task<'_>, path: &str) -> Result<Preview, Problem> {
    manage::idle(task)?;
    if Path::new(path).starts_with(&task.id.common.path) {
        return Err(Problem::invalid());
    }
    let (_, stamp) = integration::review::checked(task)?;
    let data = read(path)?;
    task.paths(&["apply","--check","--index","--whitespace=nowarn","-"],&[],&data)
        .map_err(|_|Problem::new("This patch does not apply cleanly to both the index and the working files. Check the base and local changes."))?;
    let report = task.paths(&["apply", "--stat", "--summary", "-"], &[], &data)?;
    if report.cut {
        return Err(Problem::new("Too many patch changes to review."));
    }
    let text = format!(
        "{path}\nApplicability check passed. Apply to the working copy and stage these changes.\n\n{}\n{}",
        display(&report.stdout),
        display(&data)
    );
    Ok(preview(
        "Import patch",
        "Apply and stage",
        text,
        proof(data, &stamp),
        false,
    ))
}

pub(super) fn apply(task: &Task<'_>, plan: &Preview) -> Result<Success, Problem> {
    task.paths(
        &["apply", "--index", "--whitespace=nowarn", "-"],
        &[],
        bytes(plan)?,
    )?;
    Ok(Success::new("Applied and staged the patch"))
}

fn read(path: &str) -> Result<Vec<u8>, Problem> {
    let file = Path::new(path);
    if !valid_folder(path)
        || path.split('/').any(|s| s == ".git")
        || file.canonicalize().ok().as_deref() != Some(file)
    {
        return Err(Problem::new(
            "Choose an absolute patch path without symlinks outside Git's metadata.",
        ));
    }
    let failed = || Problem::new("Choose a readable, nonempty patch file no larger than 512 KiB.");
    let handle = witty_platform::open_read_no_follow(file).map_err(|_| failed())?;
    if !handle.metadata().is_ok_and(|m| m.is_file()) {
        return Err(failed());
    }
    let mut data = Vec::new();
    handle
        .take(MAX_PATCH as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| failed())?;
    if data.len() > MAX_PATCH || data.is_empty() {
        return Err(failed());
    }
    Ok(data)
}

fn display(data: &[u8]) -> String {
    data.split(|b| *b == b'\n')
        .map(parse::label)
        .collect::<Vec<_>>()
        .join("\n")
}

fn proof(mut data: Vec<u8>, stamp: &[u8]) -> Vec<u8> {
    let size = data.len();
    data.extend_from_slice(stamp);
    data.extend_from_slice(&size.to_le_bytes());
    data
}

fn bytes(plan: &Preview) -> Result<&[u8], Problem> {
    let (data, size) = plan
        .proof
        .split_at_checked(plan.proof.len().saturating_sub(size_of::<usize>()))
        .ok_or_else(Problem::invalid)?;
    let len = usize::from_le_bytes(size.try_into().map_err(|_| Problem::invalid())?);
    data.get(..len).ok_or_else(Problem::invalid)
}
