//! Use the actual status bytes for patterns and folders. Never turn a display label into a path.
use super::{Details, Problem, Task, documents, files};
use crate::{read::literal, stage};
use std::{collections::BTreeSet, path::Path};
use witty_core::git::{
    local::{Document, Ignore, MAX_TEXT},
    valid_folder,
};

pub(super) fn folder(task: &Task<'_>, row: u32) -> Result<Details, Problem> {
    let name = literal(&files::working(task, row)?.path)?;
    let path = stage::checked_path(task.read.folder, name).ok_or_else(Problem::stale)?;
    let parent = path.parent().ok_or_else(Problem::invalid)?;
    if parent.canonicalize().ok().as_deref() != Some(parent) || !parent.is_dir() {
        return Err(Problem::stale());
    }
    let path = parent
        .to_str()
        .filter(|p| valid_folder(p))
        .ok_or_else(Problem::invalid)?;
    Ok(Details::Folder(path.into()))
}

fn escape(value: &str) -> String {
    let mut out = String::new();
    for c in value.chars() {
        if matches!(c, '*' | '?' | '[' | ']' | '\\' | ' ') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn rule(path: &str, kind: Ignore) -> Result<String, Problem> {
    if path.chars().any(witty_core::git::label_control) {
        return Err(Problem::new("Choose a file without control characters."));
    }
    Ok(match kind {
        Ignore::Paths => format!("/{}", escape(path)),
        Ignore::Folders => format!(
            "/{}/",
            escape(path.rsplit_once('/').ok_or_else(Problem::invalid)?.0)
        ),
        Ignore::Extensions => {
            let ext = Path::new(path)
                .extension()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .ok_or_else(Problem::invalid)?;
            format!("*.{}", escape(ext))
        }
    })
}

pub(super) fn ignore(task: &Task<'_>, rows: &[u32], kind: Ignore) -> Result<Details, Problem> {
    if rows.is_empty() || !rows.windows(2).all(|p| p[0] < p[1]) {
        return Err(Problem::invalid());
    }
    let before = documents::read(task, Document::Ignore)?;
    let mut after = before.clone().unwrap_or_default();
    let newline = if after.contains("\r\n") { "\r\n" } else { "\n" };
    let mut rules = BTreeSet::new();
    for &row in rows {
        let path = literal(&files::working(task, row)?.path)?
            .to_str()
            .ok_or_else(Problem::invalid)?;
        let pattern = rule(path, kind)?;
        if rules.insert(pattern.clone()) {
            if !after.is_empty() && !after.ends_with('\n') {
                after.push_str(newline);
            }
            after.push_str(&pattern);
            after.push_str(newline);
            if after.len() > MAX_TEXT {
                return Err(Problem::new("Reduce the ignore file to 128 KiB."));
            }
        }
    }
    Ok(Details::Ignore(before, after))
}
