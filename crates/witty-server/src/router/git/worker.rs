//! The bounded interactive read pool. A slot covers queueing, running and waiting in the router
//! inbox, so slow consumers cannot accumulate large payloads there.

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use witty_core::git::{Data, Failure, Identity, Query, Reader};
use witty_protocol::{
    GitAnswer, GitSnapshot,
    review::{Publication, explore, history},
};

use super::{Rows, Tag};
use crate::router::RouterMsg;

pub(super) const SLOTS: usize = 8;
const WORKERS: usize = 2;

pub(super) enum Access {
    Recall,
    Forget,
}

pub(super) struct Job {
    pub observe: bool,
    pub access: Option<Access>,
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
    pub update: Option<Update>,
}

/// The router installs these only after rechecking the active request.
pub(super) enum Update {
    Picker(Option<witty_core::git::Location>),
    Patch(Arc<witty_core::git::Preview>),
    Board(Identity, Box<Rows>),
    Published(Publication, Option<witty_core::git::history::Walk>),
}

impl Job {
    fn execute(self, reader: &dyn Reader, tx: &Sender<RouterMsg>) -> Result<Reply, Failure> {
        let cancelled = || self.cancel.load(Ordering::Acquire);
        if cancelled() {
            return Err(Failure::Cancelled);
        }
        let mut pin = self.pinned;
        if let Some(access) = self.access {
            let forget = match access {
                Access::Recall => None,
                Access::Forget => Some(pin.as_ref().ok_or(Failure::Invalid)?),
            };
            let saved = reader.access(&self.folder, forget)?;
            let Some(id) = saved.id else {
                return Ok(Reply {
                    answer: GitAnswer::Approval(witty_protocol::WireVec::cut(
                        saved
                            .recent
                            .into_iter()
                            .filter_map(witty_protocol::WirePath::new)
                            .collect(),
                    )),
                    update: Some(Update::Picker(forget.map(|id| id.common.clone()))),
                });
            };
            pin = Some(id);
        }
        let (id, data) = reader.read(&self.folder, pin.as_ref(), &self.query, &cancelled)?;
        if cancelled() {
            return Err(Failure::Cancelled);
        }
        let mut update = None;
        let answer = match data {
            Data::Snapshot(s) => {
                let snapshot = GitSnapshot::try_from(s.as_ref())?;
                let mut rows = Rows::new(self.tag.tab, self.tag.request, *s);
                if self.observe && !cancelled() {
                    rows.listener = super::change::Listener::new(reader, &id, self.tag, tx);
                }
                update = Some(Update::Board(id, Box::new(rows)));
                GitAnswer::Snapshot(Box::new(snapshot))
            }
            Data::History(page) => {
                let mut p = Publication::new(self.tag.request);
                let wire = history::Page::publish(&page, &mut p);
                update = Some(Update::Published(p, Some(page.walk)));
                GitAnswer::History(Box::new(wire))
            }
            Data::Explore(page) => {
                let mut p = Publication::new(self.tag.request);
                let wire = explore::Page::publish(&page, &mut p);
                update = Some(Update::Published(p, None));
                GitAnswer::Explore(Box::new(wire))
            }
            Data::Moved(moved) => GitAnswer::Moved(moved),
            Data::Editor(path) => {
                GitAnswer::Editor(witty_protocol::WirePath::new(path).ok_or(Failure::Editor)?)
            }
            Data::Preview(p) => {
                if p.evidence.is_some() {
                    update = Some(Update::Patch(Arc::new(p.clone())));
                }
                p.into()
            }
        };
        Ok(Reply { answer, update })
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
                    let result = catch_unwind(AssertUnwindSafe(|| job.execute(&*reader, &tx)))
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
