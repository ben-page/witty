//! The bounded interactive read pool. A slot covers queueing, running and waiting in the router
//! inbox, so slow consumers cannot accumulate large payloads there.

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use witty_core::git::{Data, Failure, Identity, Query, Reader};
use witty_protocol::{GitAnswer, GitSnapshot};

use super::{Rows, Tag};
use crate::router::RouterMsg;

pub(super) const SLOTS: usize = 8;
const WORKERS: usize = 2;

pub(super) struct Job {
    pub tag: Tag,
    pub folder: String,
    pub pinned: Option<Identity>,
    pub query: Query,
    pub cancel: Arc<AtomicBool>,
}

pub(crate) struct Completion {
    pub(super) tag: Tag,
    pub(super) result: Result<Reply, Failure>,
}

pub(super) struct Reply {
    pub answer: GitAnswer,
    pub board: Option<(Identity, Rows)>,
}

impl Job {
    fn execute(self, reader: &dyn Reader) -> Result<Reply, Failure> {
        let cancelled = || self.cancel.load(Ordering::Acquire);
        if cancelled() {
            return Err(Failure::Cancelled);
        }
        let (id, data) =
            reader.read(&self.folder, self.pinned.as_ref(), &self.query, &cancelled)?;
        if cancelled() {
            return Err(Failure::Cancelled);
        }
        match data {
            Data::Snapshot(s) => {
                let snapshot = GitSnapshot::try_from(s.as_ref())?;
                let rows = Rows {
                    tab: self.tag.tab,
                    generation: self.tag.request,
                    worktrees: s
                        .worktrees
                        .into_iter()
                        .filter(|tree| !tree.prunable)
                        .map(|tree| tree.path)
                        .collect(),
                    files: s.files,
                    references: s.references.into_iter().map(|r| r.oid).collect(),
                    commits: s.commits.into_iter().map(|c| c.oid).collect(),
                };
                Ok(Reply {
                    answer: GitAnswer::Snapshot(Box::new(snapshot)),
                    board: Some((id, rows)),
                })
            }
            Data::Preview(p) => Ok(Reply {
                answer: p.into(),
                board: None,
            }),
        }
    }
}

pub(super) struct Pool {
    pub jobs: Sender<Job>,
    stopped: Receiver<()>,
}

impl Pool {
    /// Nothing is sent through `stopped`. The last worker releases its sender after
    /// its child is reaped. A stuck filesystem must not hold up a server exit.
    pub fn stop(self) {
        drop(self.jobs);
        if self
            .stopped
            .recv_timeout(std::time::Duration::from_millis(500))
            == Err(RecvTimeoutError::Timeout)
        {
            tracing::warn!("Git read worker did not stop before the shutdown deadline");
        }
    }
}

pub(super) fn start(reader: &Arc<dyn Reader>, tx: &Sender<RouterMsg>) -> std::io::Result<Pool> {
    let (jobs, rx) = bounded::<Job>(SLOTS);
    let (alive, stopped) = bounded(0);
    for n in 0..WORKERS {
        let alive = alive.clone();
        let (rx, tx, reader) = (rx.clone(), tx.clone(), reader.clone());
        std::thread::Builder::new()
            .name(format!("git-read-{n}"))
            .spawn(move || {
                let _alive = alive;
                for job in rx {
                    let tag = job.tag;
                    let result = catch_unwind(AssertUnwindSafe(|| job.execute(&*reader)))
                        .unwrap_or(Err(Failure::Read));
                    if tx
                        .send(RouterMsg::Git(Box::new(Completion { tag, result })))
                        .is_err()
                    {
                        break;
                    }
                }
            })?;
    }
    Ok(Pool { jobs, stopped })
}
