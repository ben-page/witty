//! The window's link worker: a thread that does what links need from the file system and the desktop,
//! so none of it runs on the UI thread. It checks and sniffs files (through a [`FileReader`], cached by
//! path for [`FACTS_TTL`](worker_core::FACTS_TTL)) and names the desktop's apps (through a [`Desktop`]: the default
//! `text/plain` app once, a media type's default app once per type).
//!
//! The window sends [`Job`]s and drains [`Reply`]s each frame; the thread wakes the window after each
//! reply. Every `Desktop` call the window makes goes through here: opening a link or the user guides
//! is a [`Job::Open`], and its outcome comes back as a [`Reply::Opened`]. Before a file opens the
//! worker checks it again ([`Open`]), so a file deleted or changed since its hover fails with an error
//! instead of opening; a text file reaches the desktop opener only if it is no script, `.desktop`
//! file or executable, and its type's default app is the text app ([`desktop_refusal`](jetty_preview::desktop_refusal)). A terminal editor's tab is checked here too, and the
//! window sends its `Launch` on the reply. An upgrade's relaunch runs here as well ([`Job::Relaunch`]): its `exec`
//! ends the window, and only its failure comes back. So does a new window's process ([`Job::Launch`], through the
//! window's [`OpenWindow`](super::OpenWindow)), whose outcome comes back as a [`Reply::Launched`]; only the
//! launches still queued when the window exits start on the exiting thread instead (`ClientApp::flush_launches`).
//! The `--screenshot` image is saved here too ([`Job::SaveScreenshot`], through the window's
//! [`SaveScreenshot`](super::SaveScreenshot): a file and a PNG encode), and its outcome comes back as a
//! [`Reply::ScreenshotSaved`], on which the window closes.
//!
//! A worker hands each job to an [`Executor`]: in production a thread, and in tests one that runs
//! the job when it is sent (see [`inline`](LinkWorker::inline)), so its reply waits in the channel
//! and a test drains it deterministically. An executor that gives a job back, or none at all,
//! turns the worker off.
//!
//! A job that panics is answered with its failure, naming the panic, and stops the worker (logged): its state may be
//! broken. The jobs already handed to it are answered as not run, and so is every later one, as for a worker that
//! is off. Every executor runs its jobs through the one catch ([`run_caught`]).
//!
//! The module has two children: `jobs` (what the window sends and gets back) and `worker_core` (running one
//! job, with the facts cache).

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, unbounded};
use jetty_platform::{Desktop, DesktopApp, ShellEditor};
use jetty_preview::{FileFacts, FileReader};

mod jobs;
mod worker_core;

use jobs::{Awaited, panic_error, prune_superseded};
pub(super) use jobs::{
    Job, Open, OpenFailure, Origin, Reply, ScreenshotSaver, UpgradeHandle, WindowOpener,
};

/// The worker's state and its jobs' work, without the thread.
struct WorkerCore {
    files: Arc<dyn FileReader>,
    desktop: Arc<dyn Desktop>,
    /// Each file's facts and when they were read.
    facts: HashMap<String, (Instant, Option<FileFacts>)>,
    /// Each type's default app, once asked (`text/plain` for every text file).
    apps: HashMap<String, Option<DesktopApp>>,
    /// The login shell's `$VISUAL` and `$EDITOR`.
    login_editor: LoginEditor,
}

/// Whether the worker asks the login shell for `$VISUAL` and `$EDITOR`, and its answer.
enum LoginEditor {
    /// The window has its own: never ask.
    NotWanted,
    /// Wanted, not asked yet.
    Unasked,
    /// Asked once; the answer stays for the window's life.
    Known(Option<ShellEditor>),
}

/// Runs the worker's jobs: a thread in production, the caller's thread in tests.
pub(super) trait Executor {
    /// Takes `job`; its reply goes to the window's channel. `Err` gives the job back: the executor
    /// can run no more.
    fn run(&mut self, job: Job) -> Result<(), Job>;
}

/// What one job came to, run with its panic caught ([`run_caught`]).
enum Ran {
    /// It finished, with this answer.
    Answered(Reply),
    /// It panicked (logged): its failure, when it needs an answer. Its runner stops, as its state may be broken.
    Panicked(Option<Reply>),
}

/// Runs `job` through `core`, catching a panic: every executor runs its jobs through here, and stops after a
/// [`Ran::Panicked`].
fn run_caught(core: &mut WorkerCore, job: Job, now: Instant) -> Ran {
    let awaited = Awaited::of(&job);
    // `AssertUnwindSafe` is sound: after a panic its runner never uses `core` again (the thread ends, a test executor
    // stops), so no change the panic left half done is ever seen. The job's ports are the window's too, but a panic
    // leaves them the same whether it is caught here or ends the thread.
    match catch_unwind(AssertUnwindSafe(|| core.run(job, now))) {
        Ok(reply) => Ran::Answered(reply),
        Err(payload) => {
            let error = panic_error(payload.as_ref());
            tracing::error!(
                thread = std::thread::current().name(),
                %error,
                "a link worker job panicked; the worker stops"
            );
            Ran::Panicked(awaited.map(|awaited| awaited.failed(error)))
        }
    }
}

/// The window's end of a worker thread's channel. The thread takes it away when a job panics ([`work`]), under the
/// lock a send holds: a job sent before is in the channel, where the thread answers it as not run, and one sent after
/// is given back.
type JobSender = Mutex<Option<Sender<Job>>>;

/// Sends jobs to the worker thread.
struct ThreadExecutor(Arc<JobSender>);

impl Executor for ThreadExecutor {
    fn run(&mut self, job: Job) -> Result<(), Job> {
        match self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            Some(jobs) => jobs
                .send(job)
                .map_err(crossbeam_channel::SendError::into_inner),
            None => Err(job),
        }
    }
}

/// A worker thread's loop: runs the jobs from `jobs` through `core`, answers each on `replies` and wakes the window,
/// until the window drops its sender (`sender`) or its replies. A job that panics ends it: first it takes `sender`
/// away, so nothing more is sent; then it answers that job, the rest of its batch and every job still in the channel
/// (as not run).
fn work(
    mut core: WorkerCore,
    jobs: &Receiver<Job>,
    sender: &Weak<JobSender>,
    replies: &Sender<Reply>,
    wake: &dyn Fn(),
) {
    // Before any job: the shell is slow to start, and no one points at a link this early.
    core.login_editor();
    let mut batch = Vec::new();
    while let Ok(first) = jobs.recv() {
        batch.push(first);
        batch.extend(jobs.try_iter());
        prune_superseded(&mut batch);
        let mut todo = batch.drain(..);
        while let Some(job) = todo.next() {
            match run_caught(&mut core, job, Instant::now()) {
                Ran::Answered(reply) => {
                    if replies.send(reply).is_err() {
                        return;
                    }
                    wake();
                }
                Ran::Panicked(answer) => {
                    if let Some(sender) = sender.upgrade() {
                        sender.lock().unwrap_or_else(PoisonError::into_inner).take();
                    }
                    // With its sender gone, the channel ends after the jobs already in it.
                    let unrun = todo
                        .chain(jobs.try_iter())
                        .filter_map(|job| Reply::not_run(&job));
                    for reply in answer.into_iter().chain(unrun) {
                        if replies.send(reply).is_err() {
                            return;
                        }
                    }
                    wake();
                    return;
                }
            }
        }
    }
}

/// Runs each job when it is sent, on the caller's thread (tests only). It catches a job's panic as the thread does,
/// then gives every later job back: `None` once stopped.
#[cfg(test)]
struct InlineExecutor {
    core: Option<WorkerCore>,
    replies: Sender<Reply>,
}

#[cfg(test)]
impl Executor for InlineExecutor {
    fn run(&mut self, job: Job) -> Result<(), Job> {
        let Some(core) = self.core.as_mut() else {
            return Err(job);
        };
        let reply = match run_caught(core, job, Instant::now()) {
            Ran::Answered(reply) => Some(reply),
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
#[cfg(test)]
struct Held {
    core: Option<WorkerCore>,
    replies: Sender<Reply>,
    jobs: std::collections::VecDeque<Job>,
}

/// The jobs of a [`LinkWorker::held`] worker, run when the test says (tests only): a worker that is busy, or stuck.
#[cfg(test)]
#[derive(Clone)]
pub(super) struct HeldJobs(Arc<std::sync::Mutex<Held>>);

#[cfg(test)]
impl HeldJobs {
    /// Runs the oldest job waiting, as the worker would now; whether one waited.
    pub(super) fn run_next(&self) -> bool {
        let Ok(mut held) = self.0.lock() else {
            return false;
        };
        let held = &mut *held;
        let (Some(core), Some(job)) = (held.core.as_mut(), held.jobs.pop_front()) else {
            return false;
        };
        match run_caught(core, job, Instant::now()) {
            Ran::Answered(reply) => {
                let _ = held.replies.send(reply);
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

#[cfg(test)]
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

/// The window's handle on the worker; see the module docs.
pub(super) struct LinkWorker {
    /// `None`: no worker runs (it did not start, or stopped): jobs are dropped (file links never hover).
    executor: Option<Box<dyn Executor>>,
    replies: Receiver<Reply>,
    /// Answers a job no worker runs (an open's, a relaunch's, a launch's or a screenshot save's failure), so the window
    /// still hears of it.
    not_run: Sender<Reply>,
}

impl LinkWorker {
    /// A worker whose jobs run on what `start` builds, given the sender its replies go to. `start`
    /// returns `None` when nothing could start: the worker is off.
    pub(super) fn new(start: impl FnOnce(Sender<Reply>) -> Option<Box<dyn Executor>>) -> Self {
        let (not_run, replies) = unbounded();
        Self {
            executor: start(not_run.clone()),
            replies,
            not_run,
        }
    }

    /// Starts the worker thread; `wake` runs after each reply (a repaint request). If the thread
    /// cannot start, the worker is off (logged): file links never hover, and opens, relaunches, launches and screenshot
    /// saves fail.
    ///
    /// With `ask_login_shell` (the window's own environment has neither `$VISUAL` nor `$EDITOR`),
    /// the thread first asks the login shell for them ([`Desktop::login_shell_editor`]), and text
    /// files' facts carry the answer.
    pub(super) fn spawn(
        files: Arc<dyn FileReader>,
        desktop: Arc<dyn Desktop>,
        ask_login_shell: bool,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        Self::new(move |replies_tx| {
            let (jobs_tx, jobs_rx) = unbounded::<Job>();
            let sender = Arc::new(Mutex::new(Some(jobs_tx)));
            let weak = Arc::downgrade(&sender);
            let core = WorkerCore::new(files, desktop, ask_login_shell);
            let spawned = std::thread::Builder::new()
                .name("jetty-links".into())
                .spawn(move || work(core, &jobs_rx, &weak, &replies_tx, &wake));
            match spawned {
                Ok(_) => Some(Box::new(ThreadExecutor(sender)) as Box<dyn Executor>),
                Err(e) => {
                    tracing::warn!(error = %e, "the link worker did not start; file links will not show");
                    None
                }
            }
        })
    }

    /// A worker that runs each job when it is sent, on the caller's thread (tests only).
    #[cfg(test)]
    pub(super) fn inline(files: Arc<dyn FileReader>, desktop: Arc<dyn Desktop>) -> Self {
        Self::inline_with(files, desktop, false)
    }

    /// An [`inline`](Self::inline) worker that asks the login shell for an editor (tests only).
    #[cfg(test)]
    pub(super) fn inline_asking_login_shell(
        files: Arc<dyn FileReader>,
        desktop: Arc<dyn Desktop>,
    ) -> Self {
        Self::inline_with(files, desktop, true)
    }

    #[cfg(test)]
    fn inline_with(
        files: Arc<dyn FileReader>,
        desktop: Arc<dyn Desktop>,
        ask_login_shell: bool,
    ) -> Self {
        Self::new(|replies| {
            Some(Box::new(InlineExecutor {
                core: Some(WorkerCore::new(files, desktop, ask_login_shell)),
                replies,
            }))
        })
    }

    /// A worker whose jobs wait until the test runs them through the returned [`HeldJobs`] (tests only).
    #[cfg(test)]
    pub(super) fn held(files: Arc<dyn FileReader>, desktop: Arc<dyn Desktop>) -> (Self, HeldJobs) {
        let mut jobs = None;
        let worker = Self::new(|replies| {
            let held = HeldJobs(Arc::new(std::sync::Mutex::new(Held {
                core: Some(WorkerCore::new(files, desktop, false)),
                replies,
                jobs: std::collections::VecDeque::new(),
            })));
            jobs = Some(held.clone());
            Some(Box::new(held) as Box<dyn Executor>)
        });
        let Some(jobs) = jobs else {
            unreachable!("`new` runs its start at once");
        };
        (worker, jobs)
    }

    /// Hands `job` to the worker; its reply comes from [`try_recv`](Self::try_recv). With no worker
    /// running, an open, a relaunch, a launch or a screenshot save fails at once (its reply says so)
    /// and a file check is dropped.
    pub(super) fn send(&mut self, job: Job) {
        let unsent = match self.executor.as_mut() {
            Some(executor) => executor.run(job).err().inspect(|_| {
                tracing::warn!("the link worker stopped; file links will not show");
                self.executor = None;
            }),
            None => Some(job),
        };
        if let Some(reply) = unsent.and_then(|job| Reply::not_run(&job)) {
            let _ = self.not_run.send(reply);
        }
    }

    /// The next reply that arrived, if any.
    pub(super) fn try_recv(&self) -> Option<Reply> {
        self.replies.try_recv().ok()
    }

    /// The next reply, waiting at most `timeout` for one (only the window's exit waits).
    pub(super) fn recv_timeout(&self, timeout: Duration) -> Option<Reply> {
        self.replies.recv_timeout(timeout).ok()
    }
}

#[cfg(test)]
mod tests;
