//! Local, read-only Git operations for an explicitly approved workspace tab.
//! Repository identification precedes every query. Each worker owns at most one process group.

#![forbid(unsafe_code)]

use std::ffi::OsString;
use std::time::{Duration, Instant};

use witty_core::git::{Data, Failure, Identity, Query, Reader};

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
            } if !bare => Data::Preview(run.file(&id, *scope, path, original.as_deref())?),
            Query::File { .. } => return Err(Failure::Invalid),
            Query::Commit(oid) => Data::Preview(run.commit(oid)?),
        };
        identity::check(folder, &id)?;
        run.remaining()?;
        Ok((id, data))
    }
}
