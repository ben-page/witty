//! Local, read-only Git operations for an explicitly approved workspace tab.
//! Repository identification precedes every query. Each worker owns at most one process group.

#![forbid(unsafe_code)]

use std::ffi::OsString;
use std::time::{Duration, Instant};

use witty_core::git::{Data, Failure, Identity, Query, Reader};

mod compare;
mod explore;
mod history;
mod identity;
mod parse;
mod read;
mod runner;
mod sidebar;

/// Deadline shared by all subprocesses of a query.
const BUDGET: Duration = Duration::from_secs(10);

/// Git CLI adapter. Construction does not touch a repository or start a process.
pub struct Git {
    env: Vec<(OsString, OsString)>,
}

impl Git {
    /// Keep the user's environment except for Git overrides. Capture once at startup.
    #[must_use]
    pub fn new(env: impl IntoIterator<Item = (OsString, OsString)>) -> Self {
        Self {
            env: runner::environment(env),
        }
    }
}

impl Reader for Git {
    fn read(
        &self,
        folder: &str,
        pinned: Option<&Identity>,
        query: &Query,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(Identity, Data), Failure> {
        let run = runner::Run {
            git: self,
            folder,
            deadline: Instant::now() + BUDGET,
            cancelled,
        };
        run.remaining()?;
        if pinned.is_none() && !matches!(query, Query::Snapshot) {
            return Err(Failure::Invalid);
        }
        let (id, bare) = run.identify(pinned)?;
        let data = match query {
            Query::Snapshot => Data::Snapshot(Box::new(run.snapshot(&id, bare)?)),
            Query::File {
                scope,
                path,
                original,
                options,
            } if !bare => {
                Data::Preview(run.file(&id, *scope, path, original.as_deref(), *options)?)
            }
            Query::History(q) => Data::History(Box::new(run.history(q)?)),
            Query::CheckWalk(w) => Data::Moved(run.history_moved(w)?),
            Query::Explore(q) => Data::Explore(Box::new(run.explore(q)?)),
            Query::Editor(path) if !bare => Data::Editor(compare::editor(&id, path)?),
            Query::File { .. } | Query::Editor(_) => return Err(Failure::Invalid),
            Query::Commit(oid) => Data::Preview(run.comparison(
                &witty_core::git::Comparison {
                    from: None,
                    to: oid.clone(),
                    merge_base: false,
                },
                None,
                None,
                witty_core::git::DiffOptions::default(),
            )?),
            Query::Compare {
                range,
                path,
                original,
                options,
            } => Data::Preview(run.comparison(
                range,
                path.as_deref(),
                original.as_deref(),
                *options,
            )?),
        };
        identity::check(folder, &id)?;
        run.remaining()?;
        Ok((id, data))
    }
}
