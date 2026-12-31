//! Typed Git operations for an explicitly approved workspace tab.
//! Repository identification precedes every query. Each worker owns at most one process group.

use std::ffi::OsString;
use std::time::{Duration, Instant};

use witty_core::git::{Data, Failure, Identity, Preview, Query, Reader, Scope};

pub mod askpass;
mod compare;
mod explore;
mod extensions;
mod history;
mod identity;
mod integration;
mod local;
mod manage;
mod parse;
mod read;
mod recovery;
mod remote;
mod rewrite;
mod runner;
mod sidebar;
mod stage;
mod trash;
mod trust;
mod watch;
mod write;

/// Default time limit shared by all subprocesses of a query.
const READ_LIMIT: Duration = Duration::from_secs(10);

/// Git CLI adapter. Construction does not touch a repository or start a process.
pub struct Git {
    env: Vec<(OsString, OsString)>,
    trust: trust::Book,
    settings: local::Book,
    observers: watch::Budget,
    askpass: Option<std::path::PathBuf>,
    read_limit: Duration,
}

impl Git {
    /// Attach the private preferences store shared by linked checkouts.
    #[must_use]
    pub fn with_settings(mut self, store: Box<dyn witty_core::git::local::Store>) -> Self {
        self.settings.store = Some(store);
        self
    }

    /// Use a server binary which dispatches `askpass::handle` before normal startup.
    #[must_use]
    pub fn with_askpass(mut self, program: Option<std::path::PathBuf>) -> Self {
        self.askpass = program;
        self
    }

    /// Keep repository approvals across server restarts using Witty's private state.
    #[must_use]
    pub fn with_trust(mut self, store: Box<dyn witty_core::git::trust::Store>) -> Self {
        self.trust.store = Some(store);
        self
    }

    /// Give each query this long instead of the default 10 seconds. The server's own wait
    /// (`Intervals::git_read`) should be longer, so that the reader stops its child and answers first.
    #[must_use]
    pub fn with_read_limit(mut self, limit: Duration) -> Self {
        self.read_limit = limit;
        self
    }

    /// Keep the user's environment except for Git overrides. Capture once at startup.
    #[must_use]
    pub fn new(env: impl IntoIterator<Item = (OsString, OsString)>) -> Self {
        Self {
            env: runner::environment(env),
            trust: trust::Book::default(),
            settings: local::Book::default(),
            observers: watch::Budget::default(),
            askpass: None,
            read_limit: READ_LIMIT,
        }
    }
}

impl Reader for Git {
    fn access(
        &self,
        folder: &str,
        forget: Option<&Identity>,
    ) -> Result<witty_core::git::trust::Access, Failure> {
        self.trust.access(folder, forget)
    }

    fn observe(&self, id: &Identity, changed: Box<dyn Fn() + Send>) -> Option<Box<dyn Send>> {
        self.trust.check(id).ok()?;
        identity::check(&id.root.path, id).ok()?;
        self.observers.install(id, changed)
    }

    fn writer(&self) -> Option<&dyn witty_core::git::write::Writer> {
        Some(self)
    }

    fn remotes(
        &self,
        pin: &Identity,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<witty_core::git::remote::Peer>, Failure> {
        let run = runner::Run {
            git: self,
            folder: &pin.root.path,
            deadline: Instant::now() + self.read_limit,
            cancelled,
        };
        run.remaining()?;
        self.trust.check(pin)?;
        let (id, _) = run.identify(Some(pin))?;
        let peers = remote::list_peers(&run)?;
        identity::check(&pin.root.path, &id)?;
        Ok(peers)
    }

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
            deadline: Instant::now() + self.read_limit,
            cancelled,
        };
        run.remaining()?;
        if pinned.is_none() && !matches!(query, Query::Snapshot) {
            return Err(Failure::Invalid);
        }
        if let Some(pin) = pinned {
            self.trust.check(pin)?;
        }
        let (id, bare) = run.identify(pinned)?;
        let data = match query {
            Query::Snapshot => Data::Snapshot(Box::new(run.snapshot(&id, bare)?)),
            // Even with --untracked-files=all, Git reports a nested repository as
            // a directory. Explain the status row without diffing it or issuing a staging receipt.
            Query::File {
                scope: Scope::Untracked,
                path,
                original: None,
                ..
            } if !bare && path.ends_with(b"/") => {
                read::literal(&path[..path.len() - 1])?;
                Data::Preview(Preview {
                    text: "Untracked directory. Git lists this folder as one entry.\nOpen the nested repository separately to see its changes, or right-click its row to review moving it to Trash.".into(),
                    truncated: false,
                    evidence: None,
                })
            }
            Query::File {
                scope,
                path,
                original,
                options,
            } if !bare => {
                let mut patch = run.file(&id, *scope, path, original.as_deref(), *options)?;
                patch.evidence = stage::receipt(&run, &id, query, &patch).map(Box::new);
                Data::Preview(patch)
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
        if pinned.is_none() {
            self.trust.remember(folder, &id)?;
        } else {
            self.trust.check(&id)?;
        }
        Ok((id, data))
    }
}
