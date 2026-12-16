//! The link worker's test executors and the constructors that build a [`LinkWorker`] on them: one that runs each
//! job when it is sent, and ones whose jobs wait until the test runs them (tests only).

use std::sync::{Arc, Mutex};
use std::time::Instant;

use crossbeam_channel::{Sender, unbounded};
use jetty_platform::Desktop;
use jetty_preview::FileReader;

use super::{Executor, Job, LinkWorker, Ran, Reply, WorkerCore, run_caught};

/// A test worker's wake: none, as a test drains the replies itself.
fn no_wake() -> Arc<dyn Fn() + Send + Sync> {
    Arc::new(|| {})
}

/// Runs each job when it is sent, on the caller's thread (tests only). It catches a job's panic as the thread does,
/// then gives every later job back: `None` once stopped.
struct InlineExecutor {
    core: Option<WorkerCore>,
    replies: Sender<Reply>,
}

impl InlineExecutor {
    /// Runs `core`'s jobs when sent, answering on `replies`, late opener failures included.
    fn boxed(mut core: WorkerCore, replies: Sender<Reply>) -> Box<dyn Executor> {
        core.answer_late(&replies, no_wake());
        Box::new(Self {
            core: Some(core),
            replies,
        })
    }
}

impl Executor for InlineExecutor {
    fn run(&mut self, job: Job) -> Result<(), Job> {
        let Some(core) = self.core.as_mut() else {
            return Err(job);
        };
        let reply = match run_caught(core, job, Instant::now()) {
            Ran::Answered(reply) => reply,
            Ran::Panicked(answer) => {
                self.core = None;
                answer
            }
        };
        if let Some(reply) = reply {
            let _ = self.replies.send(reply);
        }
        Ok(())
    }
}

/// A held worker's state: its jobs wait until a test runs them (tests only). It catches a job's panic as the thread
/// does: the jobs waiting are answered as not run, and every later job is given back (`core` is `None` once
/// stopped).
struct Held {
    core: Option<WorkerCore>,
    replies: Sender<Reply>,
    jobs: std::collections::VecDeque<Job>,
}

/// The jobs of a [`LinkWorker::held`] worker, run when the test says (tests only): a worker that is busy, or stuck.
#[derive(Clone)]
pub(in crate::app) struct HeldJobs(Arc<std::sync::Mutex<Held>>);

impl HeldJobs {
    /// Jobs held for `core`, answered on `replies`, late opener failures included.
    fn new(mut core: WorkerCore, replies: Sender<Reply>) -> Self {
        core.answer_late(&replies, no_wake());
        Self(Arc::new(Mutex::new(Held {
            core: Some(core),
            replies,
            jobs: std::collections::VecDeque::new(),
        })))
    }

    /// Runs the oldest job waiting, as the worker would now; whether one waited.
    pub(in crate::app) fn run_next(&self) -> bool {
        let Ok(mut held) = self.0.lock() else {
            return false;
        };
        let held = &mut *held;
        let (Some(core), Some(job)) = (held.core.as_mut(), held.jobs.pop_front()) else {
            return false;
        };
        match run_caught(core, job, Instant::now()) {
            Ran::Answered(reply) => {
                if let Some(reply) = reply {
                    let _ = held.replies.send(reply);
                }
            }
            Ran::Panicked(answer) => {
                held.core = None;
                let unrun = held.jobs.drain(..).filter_map(|job| Reply::not_run(&job));
                for reply in answer.into_iter().chain(unrun) {
                    let _ = held.replies.send(reply);
                }
            }
        }
        true
    }
}

impl Executor for HeldJobs {
    fn run(&mut self, job: Job) -> Result<(), Job> {
        match self.0.lock() {
            Ok(mut held) if held.core.is_some() => {
                held.jobs.push_back(job);
                Ok(())
            }
            Ok(_) | Err(_) => Err(job),
        }
    }
}

impl LinkWorker {
    /// A worker that runs each job when it is sent, on the caller's thread (tests only). Each lane has its own
    /// executor and core, as each thread does.
    pub(in crate::app) fn inline(files: Arc<dyn FileReader>, desktop: Arc<dyn Desktop>) -> Self {
        Self::inline_with(files, desktop, false)
    }

    /// An [`inline`](Self::inline) worker that asks the login shell for an editor (tests only).
    pub(in crate::app) fn inline_asking_login_shell(
        files: Arc<dyn FileReader>,
        desktop: Arc<dyn Desktop>,
    ) -> Self {
        Self::inline_with(files, desktop, true)
    }

    fn inline_with(
        files: Arc<dyn FileReader>,
        desktop: Arc<dyn Desktop>,
        ask_login_shell: bool,
    ) -> Self {
        let launch_core = WorkerCore::new(Arc::clone(&files), Arc::clone(&desktop), false);
        let open_core = WorkerCore::new(Arc::clone(&files), Arc::clone(&desktop), false);
        let links_core = WorkerCore::new(files, desktop, ask_login_shell);
        Self::new(
            Box::new(|replies| Some(InlineExecutor::boxed(links_core, replies))),
            Box::new(|replies| Some(InlineExecutor::boxed(launch_core, replies))),
            Box::new(|replies| Some(InlineExecutor::boxed(open_core, replies))),
        )
    }

    /// A worker whose jobs, of all lanes, wait in one queue until the test runs them through the returned
    /// [`HeldJobs`], oldest first (tests only). The lanes share one core, so a job that panics stops all three; see
    /// [`held_apart`](Self::held_apart) for a worker whose lanes stop apart, as the threads do.
    pub(in crate::app) fn held(
        files: Arc<dyn FileReader>,
        desktop: Arc<dyn Desktop>,
    ) -> (Self, HeldJobs) {
        let (not_run, replies) = unbounded();
        let held = HeldJobs::new(WorkerCore::new(files, desktop, false), not_run.clone());
        let worker = Self {
            links: Some(Box::new(held.clone())),
            launch: Some(Box::new(held.clone())),
            open: Some(Box::new(held.clone())),
            replies,
            not_run,
        };
        (worker, held)
    }

    /// A [`held`](Self::held) worker with a queue per lane: the `Links` jobs', the `Launch` jobs', then the `Open`
    /// jobs' (tests only).
    pub(in crate::app) fn held_apart(
        files: Arc<dyn FileReader>,
        desktop: Arc<dyn Desktop>,
    ) -> (Self, HeldJobs, HeldJobs, HeldJobs) {
        let (not_run, replies) = unbounded();
        let launch_core = WorkerCore::new(Arc::clone(&files), Arc::clone(&desktop), false);
        let open_core = WorkerCore::new(Arc::clone(&files), Arc::clone(&desktop), false);
        let links = HeldJobs::new(WorkerCore::new(files, desktop, false), not_run.clone());
        let launch = HeldJobs::new(launch_core, not_run.clone());
        let open = HeldJobs::new(open_core, not_run.clone());
        let worker = Self {
            links: Some(Box::new(links.clone())),
            launch: Some(Box::new(launch.clone())),
            open: Some(Box::new(open.clone())),
            replies,
            not_run,
        };
        (worker, links, launch, open)
    }
}
