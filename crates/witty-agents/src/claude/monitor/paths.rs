//! Claude's folders, and the check every watched path passes.

use std::path::{Path, PathBuf};

use crate::paths::lexical;

/// Claude's folders, as UTF-8 paths.
pub(super) struct Paths {
    /// `<config_dir>/sessions`, where the pidfiles are.
    pub(super) sessions: PathBuf,
    /// `<config_dir>/projects`, normalised: every watched transcript lies inside it.
    pub(super) projects: PathBuf,
    /// `projects` as a string, the root of every `Find`.
    pub(super) projects_str: String,
}

impl Paths {
    /// The folders of the config folder at `config_dir`; `None` when they are not UTF-8.
    pub(super) fn new(config_dir: &Path) -> Option<Self> {
        let projects = lexical(config_dir.join("projects").to_str()?)?;
        Some(Self {
            sessions: config_dir.join("sessions"),
            projects_str: projects.to_str()?.to_owned(),
            projects,
        })
    }
}

/// `p` as a string, if it is UTF-8.
pub(super) fn path_str(p: &Path) -> Option<String> {
    p.to_str().map(str::to_owned)
}

/// `path`, normalised, if it is an absolute `.jsonl` file strictly inside `projects`.
pub(super) fn inside(projects: &Path, path: &str) -> Option<String> {
    let norm = lexical(path)?;
    let ok = norm.starts_with(projects)
        && norm != projects
        && norm.extension().is_some_and(|e| e == "jsonl");
    if ok { path_str(&norm) } else { None }
}
