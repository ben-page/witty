//! The window's link worker: two threads that do what links need from the file system and the desktop, and start
//! the window's processes, so none of it runs on the UI thread. Each [`Job`] runs on one of them ([`Lane`]):
//!
//! - `jetty-links` checks and sniffs files (through a [`FileReader`], cached by path for
//!   [`FACTS_TTL`](worker_core::FACTS_TTL)), names the desktop's apps (through a [`Desktop`]: the default `text/plain`
//!   app once, a media type's default app once per type), makes every `Desktop` call and saves the `--screenshot`
//!   image. Before any job it may ask the login shell for `$VISUAL` and `$EDITOR`, and a file check on a slow mount
//!   holds every job behind it.
//! - `jetty-launch` runs the jobs that start or become a process: a new window's process ([`Job::Launch`]) and an
//!   upgrade's relaunch ([`Job::Relaunch`]). So neither waits behind the login shell or a file check, and one thread
//!   keeps them in the order sent.
//!
//! Jobs on different threads are not ordered against each other: a relaunch can overtake an open or a screenshot save
//! still waiting on `jetty-links`, and its `exec` then ends the window before they run.
//!
//! The window sends jobs and drains [`Reply`]s each frame, from the one channel both threads answer on; each thread
//! wakes the window after each reply. Opening a link or the user guides is a [`Job::Open`], and its outcome comes back
//! as a [`Reply::Opened`]. Before a file opens the worker checks it again ([`Open`]), so a file deleted or changed
//! since its hover fails with an error instead of opening; a text file reaches the desktop opener only if it is no
//! script, `.desktop` file or executable, and its type's default app is the text app
//! ([`desktop_refusal`](jetty_preview::desktop_refusal)). A terminal editor's tab is checked here too, and the window
//! sends its `Launch` on the reply. A relaunch's `exec` ends the window, and only its failure comes back. A new
//! window's process starts through the window's [`OpenWindow`](super::OpenWindow), and its outcome comes back as a
//! [`Reply::Launched`]; only the launches still queued when the window exits start on the exiting thread instead
//! (`ClientApp::flush_launches`). The screenshot is saved through the window's
//! [`SaveScreenshot`](super::SaveScreenshot) (a file and a PNG encode; [`Job::SaveScreenshot`]), and its outcome comes
//! back as a [`Reply::ScreenshotSaved`], on which the window closes.
//!
//! A worker hands each job to its lane's [`Executor`]: in production a thread, and in tests one that runs
//! the job when it is sent (see [`inline`](LinkWorker::inline)), so its reply waits in the channel
//! and a test drains it deterministically. An executor that gives a job back, or none at all,
//! turns its lane off; the other lane runs on.
//!
//! A job that panics is answered with its failure, naming the panic, and stops its thread (logged): its state may be
//! broken. The jobs already handed to that thread are answered as not run, and so is every later job of its lane, as
//! for a lane that is off. Every executor runs its jobs through the one catch ([`run_caught`]).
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

use jobs::{Awaited, Lane, panic_error, prune_superseded};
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
            let error = log_panic(payload.as_ref(), "a job");
            Ran::Panicked(awaited.map(|awaited| awaited.failed(error)))
        }
    }
}

/// Logs a panic in `during` on this worker thread, whose runner stops, with its full text; the failure a job it stops
/// answers with ([`panic_error`]).
fn log_panic(payload: &(dyn std::any::Any + Send), during: &str) -> String {
    let text = jetty_core::panic_text(payload);
    tracing::error!(
        thread = std::thread::current().name(),
        during,
        panic = text.unwrap_or("(no text)"),
        "the link worker panicked; this thread of it stops"
    );
    panic_error(text)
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

/// A worker thread's loop: asks the login shell first when `core` wants it, then runs the jobs from `jobs` through
/// `core`, answers each on `replies` and wakes the window, until the window drops its sender (`sender`) or its
/// replies. A panic, in the query or in a job, ends it ([`stop`]).
fn work(
    mut core: WorkerCore,
    jobs: &Receiver<Job>,
    sender: &Weak<JobSender>,
    replies: &Sender<Reply>,
    wake: &dyn Fn(),
) {
    // Before any job: the shell is slow to start, and no one points at a link this early. Under the same catch as a
    // job, and as sound: after a panic the thread ends without using `core` again.
    if let Err(payload) = catch_unwind(AssertUnwindSafe(|| core.login_editor())) {
        log_panic(payload.as_ref(), "the login shell's query");
        stop(sender, None, std::iter::empty(), jobs, replies, wake);
        return;
    }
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
                    stop(sender, answer, todo, jobs, replies, wake);
                    return;
                }
            }
        }
    }
}

/// Ends a worker thread after a panic, as its state may be broken: first it takes `sender` away, so nothing more is
/// sent; then it answers `answer` (the failure of the job that panicked, when it needs one) and, as not run, `rest`
/// (the rest of its batch) and every job still in the channel; then it wakes the window.
fn stop(
    sender: &Weak<JobSender>,
    answer: Option<Reply>,
    rest: impl Iterator<Item = Job>,
    jobs: &Receiver<Job>,
    replies: &Sender<Reply>,
    wake: &dyn Fn(),
) {
    if let Some(sender) = sender.upgrade() {
        sender.lock().unwrap_or_else(PoisonError::into_inner).take();
    }
    // With its sender gone, the channel ends after the jobs already in it.
    let unrun = rest
        .chain(jobs.try_iter())
        .filter_map(|job| Reply::not_run(&job));
    for reply in answer.into_iter().chain(unrun) {
        if replies.send(reply).is_err() {
            return;
        }
    }
    wake();
}

/// Starts the worker thread `name`, which runs its jobs through `core` ([`work`]), answers on `replies` and calls
/// `wake` after each answer; its executor, or `None` when it cannot start (logged).
fn spawn_thread(
    name: &str,
    core: WorkerCore,
    replies: Sender<Reply>,
    wake: Arc<dyn Fn() + Send + Sync>,
) -> Option<Box<dyn Executor>> {
    let (jobs_tx, jobs_rx) = unbounded::<Job>();
    let sender = Arc::new(Mutex::new(Some(jobs_tx)));
    let weak = Arc::downgrade(&sender);
    let spawned = std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || work(core, &jobs_rx, &weak, &replies, &*wake));
    match spawned {
        Ok(_) => Some(Box::new(ThreadExecutor(sender))),
        Err(e) => {
            tracing::warn!(thread = name, error = %e, "a link worker thread did not start; its jobs will fail");
            None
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
    /// Jobs held for `core`, answered on `replies`.
    fn new(core: WorkerCore, replies: Sender<Reply>) -> Self {
        Self(Arc::new(Mutex::new(Held {
            core: Some(core),
            replies,
            jobs: std::collections::VecDeque::new(),
        })))
    }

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
    /// The `Links` lane's executor. `None`: it does not run (it did not start, or stopped): its file checks are
    /// dropped (file links never hover), and its other jobs fail.
    links: Option<Box<dyn Executor>>,
    /// The `Launch` lane's executor; `None` as for `links`.
    launch: Option<Box<dyn Executor>>,
    replies: Receiver<Reply>,
    /// Answers a job no executor runs (an open's, a relaunch's, a launch's or a screenshot save's failure), so the
    /// window still hears of it.
    not_run: Sender<Reply>,
}

/// What builds one lane's executor, given the sender its replies go to; `None` when nothing could start.
pub(super) type Start<'a> = Box<dyn FnOnce(Sender<Reply>) -> Option<Box<dyn Executor>> + 'a>;

impl LinkWorker {
    /// A worker whose `Links` jobs run on what `links` builds and whose `Launch` jobs run on what `launch` builds
    /// ([`Lane`]). A lane whose start returns `None` is off.
    pub(super) fn new(links: Start<'_>, launch: Start<'_>) -> Self {
        let (not_run, replies) = unbounded();
        Self {
            links: links(not_run.clone()),
            launch: launch(not_run.clone()),
            replies,
            not_run,
        }
    }

    /// A worker with neither lane running: every job that needs an answer fails at once (tests only).
    #[cfg(test)]
    pub(super) fn off() -> Self {
        Self::new(Box::new(|_| None), Box::new(|_| None))
    }

    /// Starts the worker's two threads, `jetty-links` and `jetty-launch`; `wake` runs after each reply (a repaint
    /// request). A thread that cannot start leaves its lane off (logged): with no `jetty-links`, file links never
    /// hover, and opens and screenshot saves fail; with no `jetty-launch`, launches and relaunches fail.
    ///
    /// With `ask_login_shell` (the window's own environment has neither `$VISUAL` nor `$EDITOR`),
    /// `jetty-links` first asks the login shell for them ([`Desktop::login_shell_editor`]), and text
    /// files' facts carry the answer.
    pub(super) fn spawn(
        files: Arc<dyn FileReader>,
        desktop: Arc<dyn Desktop>,
        ask_login_shell: bool,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        // The launch thread's jobs use neither port: its core only runs them.
        let launch_core = WorkerCore::new(Arc::clone(&files), Arc::clone(&desktop), false);
        let links_core = WorkerCore::new(files, desktop, ask_login_shell);
        let launch_wake = Arc::clone(&wake);
        Self::new(
            Box::new(move |replies| spawn_thread("jetty-links", links_core, replies, wake)),
            Box::new(move |replies| {
                spawn_thread("jetty-launch", launch_core, replies, launch_wake)
            }),
        )
    }

    /// A worker that runs each job when it is sent, on the caller's thread (tests only). Each lane has its own
    /// executor and core, as each thread does.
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
        let launch_core = WorkerCore::new(Arc::clone(&files), Arc::clone(&desktop), false);
        let links_core = WorkerCore::new(files, desktop, ask_login_shell);
        Self::new(
            Box::new(|replies| {
                Some(Box::new(InlineExecutor {
                    core: Some(links_core),
                    replies,
                }))
            }),
            Box::new(|replies| {
                Some(Box::new(InlineExecutor {
                    core: Some(launch_core),
                    replies,
                }))
            }),
        )
    }

    /// A worker whose jobs, of both lanes, wait in one queue until the test runs them through the returned
    /// [`HeldJobs`], oldest first (tests only). The lanes share one core, so a job that panics stops both; see
    /// [`held_apart`](Self::held_apart) for a worker whose lanes stop apart, as the threads do.
    #[cfg(test)]
    pub(super) fn held(files: Arc<dyn FileReader>, desktop: Arc<dyn Desktop>) -> (Self, HeldJobs) {
        let (not_run, replies) = unbounded();
        let held = HeldJobs::new(WorkerCore::new(files, desktop, false), not_run.clone());
        let worker = Self {
            links: Some(Box::new(held.clone())),
            launch: Some(Box::new(held.clone())),
            replies,
            not_run,
        };
        (worker, held)
    }

    /// A [`held`](Self::held) worker with a queue per lane: the `Links` jobs', then the `Launch` jobs' (tests only).
    #[cfg(test)]
    pub(super) fn held_apart(
        files: Arc<dyn FileReader>,
        desktop: Arc<dyn Desktop>,
    ) -> (Self, HeldJobs, HeldJobs) {
        let (not_run, replies) = unbounded();
        let launch_core = WorkerCore::new(Arc::clone(&files), Arc::clone(&desktop), false);
        let links = HeldJobs::new(WorkerCore::new(files, desktop, false), not_run.clone());
        let launch = HeldJobs::new(launch_core, not_run.clone());
        let worker = Self {
            links: Some(Box::new(links.clone())),
            launch: Some(Box::new(launch.clone())),
            replies,
            not_run,
        };
        (worker, links, launch)
    }

    /// Hands `job` to its lane's executor; its reply comes from [`try_recv`](Self::try_recv). With the lane not
    /// running, an open, a relaunch, a launch or a screenshot save fails at once (its reply says so) and a file check
    /// is dropped.
    pub(super) fn send(&mut self, job: Job) {
        let lane = job.lane();
        let executor = match lane {
            Lane::Links => &mut self.links,
            Lane::Launch => &mut self.launch,
        };
        let unsent = match executor.as_mut() {
            Some(running) => running.run(job).err().inspect(|_| {
                tracing::warn!(?lane, "a link worker thread stopped; its jobs will fail");
                *executor = None;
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
