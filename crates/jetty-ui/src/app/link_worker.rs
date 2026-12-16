//! The window's link worker: three threads that do what links need from the file system and the desktop, and start
//! the window's processes, so none of it runs on the UI thread. Each [`Job`] runs on one of them ([`Lane`]):
//!
//! - `jetty-links` checks and sniffs the files a hover asks about (through a [`FileReader`], cached by path for
//!   [`FACTS_TTL`](facts_cache::FACTS_TTL)), names the desktop's apps (through a [`Desktop`]: the default `text/plain`
//!   app and a media type's default app, each asked again after [`APPS_TTL`](worker_core::APPS_TTL)), and checks
//!   whether the desktop opener may get a media file, or a text file when the window asks (cached with the facts).
//!   Before any job it may ask the login shell for `$VISUAL` and `$EDITOR`, and a file check on a slow mount holds
//!   the checks behind it.
//! - `jetty-open` runs the opens ([`Job::Open`]: their file re-check and their `Desktop` calls) and saves the
//!   `--screenshot` image ([`Job::SaveScreenshot`]). It has its own core and never asks the login shell, so neither
//!   waits behind a hover's file check nor the shell. Its jobs wait behind each other, in the order sent; only an open
//!   whose own file sits on a hung mount holds the jobs after it.
//! - `jetty-launch` runs the jobs that start or become a process: a new window's process ([`Job::Launch`]) and an
//!   upgrade's relaunch ([`Job::Relaunch`]). So neither waits behind the login shell or a file check, and one thread
//!   keeps them in the order sent.
//!
//! Jobs on different threads are not ordered against each other: a relaunch can overtake an open or a screenshot
//! save still waiting on `jetty-open`, and its `exec` then ends the window before they run.
//!
//! The window sends jobs and drains [`Reply`]s each frame, from the one channel every thread answers on; each thread
//! wakes the window after each reply. Opening a link or the user guides is a [`Job::Open`], and its outcome comes back
//! as a [`Reply::Opened`]. An opener that started and then fails within 10 s is answered by a second [`Reply::Opened`]
//! with its failure, sent from the opener's own reaper thread ([`LateReplies`]). Before a file opens the worker checks
//! it again ([`Open`]), so a file deleted or changed since its hover fails with an error instead of opening; a text
//! file reaches the desktop opener only if it is no script, `.desktop` file or executable, and its type's default app
//! is the text app ([`desktop_refusal`](jetty_preview::desktop_refusal)). A terminal editor's tab is checked here too,
//! and the window sends its `Launch` on the reply. A relaunch's `exec` ends the window, and only its failure comes
//! back. A new window's process starts through the window's [`OpenWindow`](super::OpenWindow), and its outcome comes
//! back as a [`Reply::Launched`]; only the launches still queued when the window exits start on the exiting thread
//! instead (`ClientApp::flush_launches`). The screenshot is saved through the window's
//! [`SaveScreenshot`](super::SaveScreenshot) (a file and a PNG encode; [`Job::SaveScreenshot`]), and its outcome comes
//! back as a [`Reply::ScreenshotSaved`], on which the window closes.
//!
//! A worker hands each job to its lane's [`Executor`]: in production a thread, and in tests one that runs
//! the job when it is sent (see [`inline`](LinkWorker::inline)), so its reply waits in the channel
//! and a test drains it deterministically. An executor that gives a job back, or none at all,
//! turns its lane off; the other lanes run on.
//!
//! A job that panics is answered with its failure, naming the panic, and stops its thread (logged): its state may be
//! broken. The jobs already handed to that thread are answered as not run, and so is every later job of its lane, as
//! for a lane that is off. Every executor runs its jobs through the one catch ([`run_caught`]).
//!
//! The module has three children: `jobs` (what the window sends and gets back), `worker_core` (running one job) and
//! `facts_cache` (the files' facts, kept for a moment); `test_exec` holds the test executors and their constructors.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, unbounded};
use jetty_platform::{Desktop, DesktopApp, ShellEditor};
use jetty_preview::FileReader;

mod facts_cache;
mod jobs;
#[cfg(test)]
mod test_exec;
mod worker_core;

use facts_cache::FactsCache;
use jobs::{Awaited, Lane, panic_error, prune_superseded};
pub(super) use jobs::{
    Job, Open, OpenFailure, Origin, Reply, ScreenshotSaver, UpgradeHandle, WindowOpener,
};
#[cfg(test)]
pub(super) use test_exec::HeldJobs;

/// The worker's state and its jobs' work, without the thread.
struct WorkerCore {
    files: Arc<dyn FileReader>,
    desktop: Arc<dyn Desktop>,
    /// Each file's facts, when they were read and their desktop check.
    facts: FactsCache,
    /// Each type's default app and when it was asked (`text/plain` for every text file).
    apps: HashMap<String, (Instant, Option<DesktopApp>)>,
    /// The login shell's `$VISUAL` and `$EDITOR`.
    login_editor: LoginEditor,
    /// Where an opener's failure after its start is answered; `None`: only logged (a core run directly, in tests).
    late: Option<LateReplies>,
}

/// Where an opener that started, then failed, is answered ([`OnOpenerFailure`](jetty_platform::OnOpenerFailure)):
/// a second [`Reply::Opened`] on the window's channel, then its wake. It is sent from the opener's own thread, so it
/// may arrive before the job's own `Ok` answer, which shows nothing; a window gone by then drops it.
struct LateReplies {
    replies: Sender<Reply>,
    wake: Arc<dyn Fn() + Send + Sync>,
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
/// `wake` after each answer, an opener's late failure included; its executor, or `None` when it cannot start
/// (logged).
fn spawn_thread(
    name: &str,
    mut core: WorkerCore,
    replies: Sender<Reply>,
    wake: Arc<dyn Fn() + Send + Sync>,
) -> Option<Box<dyn Executor>> {
    core.answer_late(&replies, Arc::clone(&wake));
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

/// The window's handle on the worker; see the module docs.
pub(super) struct LinkWorker {
    /// The `Links` lane's executor. `None`: it does not run (it did not start, or stopped): its file checks are
    /// dropped (file links never hover).
    links: Option<Box<dyn Executor>>,
    /// The `Launch` lane's executor; `None` as for `links`, but its launches and relaunches fail.
    launch: Option<Box<dyn Executor>>,
    /// The `Open` lane's executor; `None` as for `links`, but its opens and screenshot saves fail.
    open: Option<Box<dyn Executor>>,
    replies: Receiver<Reply>,
    /// Answers a job no executor runs (an open's, a relaunch's, a launch's or a screenshot save's failure), so the
    /// window still hears of it.
    not_run: Sender<Reply>,
}

/// What builds one lane's executor, given the sender its replies go to; `None` when nothing could start.
pub(super) type Start<'a> = Box<dyn FnOnce(Sender<Reply>) -> Option<Box<dyn Executor>> + 'a>;

impl LinkWorker {
    /// A worker whose `Links` jobs run on what `links` builds, its `Launch` jobs on what `launch` builds and its
    /// `Open` jobs on what `open` builds ([`Lane`]). A lane whose start returns `None` is off.
    pub(super) fn new(links: Start<'_>, launch: Start<'_>, open: Start<'_>) -> Self {
        let (not_run, replies) = unbounded();
        Self {
            links: links(not_run.clone()),
            launch: launch(not_run.clone()),
            open: open(not_run.clone()),
            replies,
            not_run,
        }
    }

    /// A worker with no lane running: every job that needs an answer fails at once (tests only).
    #[cfg(test)]
    pub(super) fn off() -> Self {
        Self::new(Box::new(|_| None), Box::new(|_| None), Box::new(|_| None))
    }

    /// Starts the worker's three threads, `jetty-links`, `jetty-launch` and `jetty-open`; `wake` runs after each
    /// reply (a repaint request). A thread that cannot start leaves its lane off (logged): with no `jetty-links`,
    /// file links never hover; with no `jetty-launch`, launches and relaunches fail; with no `jetty-open`, opens and
    /// screenshot saves fail.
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
        // The launch thread's jobs use neither port: its core only runs them. The open thread never asks the login
        // shell: only a hover's facts carry its answer.
        let launch_core = WorkerCore::new(Arc::clone(&files), Arc::clone(&desktop), false);
        let open_core = WorkerCore::new(Arc::clone(&files), Arc::clone(&desktop), false);
        let links_core = WorkerCore::new(files, desktop, ask_login_shell);
        let launch_wake = Arc::clone(&wake);
        let open_wake = Arc::clone(&wake);
        Self::new(
            Box::new(move |replies| spawn_thread("jetty-links", links_core, replies, wake)),
            Box::new(move |replies| {
                spawn_thread("jetty-launch", launch_core, replies, launch_wake)
            }),
            Box::new(move |replies| spawn_thread("jetty-open", open_core, replies, open_wake)),
        )
    }

    /// Hands `job` to its lane's executor; its reply comes from [`try_recv`](Self::try_recv). With the lane not
    /// running, an open, a relaunch, a launch or a screenshot save fails at once (its reply says so) and a file check
    /// is dropped.
    pub(super) fn send(&mut self, job: Job) {
        let lane = job.lane();
        let executor = match lane {
            Lane::Links => &mut self.links,
            Lane::Launch => &mut self.launch,
            Lane::Open => &mut self.open,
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
