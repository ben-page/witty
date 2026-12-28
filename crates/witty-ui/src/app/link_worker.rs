//! The window's link worker: three threads that do what links need from the file system and the desktop, and start
//! the window's processes, so none of it runs on the UI thread. Each [`Job`] runs on one of them ([`Lane`]):
//!
//! - `witty-links` checks and sniffs the files a hover asks about (through a [`FileReader`], cached by path for
//!   [`FACTS_TTL`](facts_cache::FACTS_TTL)), names the desktop's apps (through a [`Desktop`]: the default `text/plain`
//!   app and a media type's default app, each asked again after [`APPS_TTL`](desktop_check::APPS_TTL)), and checks
//!   whether the desktop opener may get a media file, or a text file when the window asks (cached with the facts).
//!   Before any job it may ask the login shell for `$VISUAL` and `$EDITOR`. Its file reads run on a thread of their
//!   own with a deadline; see "A file that does not answer" below.
//! - `witty-open` runs the opens ([`Job::Open`]: their file re-check and their `Desktop` calls) and saves the
//!   `--screenshot` image ([`Job::SaveScreenshot`]). It has its own core and never asks the login shell, so neither
//!   waits behind a hover's file check nor the shell. Before dispatching a file click, it checks the file
//!   afresh within [`OPEN_TIMEOUT`] of submission. A late check has no way to open anything.
//! - `witty-launch` runs the jobs that start or become a process: a new window's process ([`Job::Launch`]) and an
//!   upgrade's relaunch ([`Job::Relaunch`]). So neither waits behind the login shell or a file check, and one thread
//!   keeps them in the order sent.
//!
//! # A file that does not answer
//!
//! A hover's file check and its read of a file's first bytes run through [`HoverChecks`], which waits [`PROBE_TIMEOUT`]
//! for each, and as long again for the mount table after a timeout. A file on a hung mount then holds the hovers behind
//! it once, by at most that. Its check keeps its thread, and the thread after it runs the next one; at most
//! [`HOVER_THREADS`](checks::HOVER_THREADS) checks can be running or stuck between both lanes. Clicks can retry
//! a cooling path but not a still-stuck path or mount. Each lane has two separate desktop query slots.
//!
//! - *Refused*: a hover on the stuck path or on its mount, and any hover while every thread is stuck. It is answered
//!   at once with no facts, so nothing underlines, and nothing is cached: the next hover asks again. A check that
//!   panics is answered the same way, and the lane runs on.
//! - *Late*: a check past the deadline is not answered yet. Its hover is the wanted one until a newer hover comes, and
//!   a hover of a file whose check still runs waits for that check instead of asking again. When the answer comes it is
//!   cached, and if its hover is still wanted, the rest of the job runs and the reply goes out like any other.
//! - *Cooling*: after a late answer the prober refuses the path for 5 s, and for longer each time it is late again,
//!   up to [`COOL_DOWN_MAX`](witty_platform::probe::COOL_DOWN_MAX). Such a hover is answered at once from the last
//!   facts the cache has for its file, however old; with none, with no facts. So a file on a slow disk stays a link.
//!   A desktop check kept with the facts is given only if it lets the file open. A kept refusal may come from the slow
//!   disk, so the click's own check decides. The cache keeps a late answer that long.
//!
//! # Jobs, replies and failures
//!
//! Jobs on different threads are not ordered against each other: a relaunch can overtake an open or a screenshot
//! save still waiting on `witty-open`, and its `exec` then ends the window before they run.
//!
//! The window sends jobs and drains [`Reply`]s each frame, from the one channel every thread answers on; each thread
//! wakes the window after each reply. Opening a link or the user guides is a [`Job::Open`], and its outcome comes back
//! as a [`Reply::Opened`]. An opener that started and then fails within 10 s is answered by a second [`Reply::Opened`]
//! with its failure, sent from the opener's own reaper thread ([`LateReplies`]). Before a file opens the worker checks
//! it again ([`Open`]), so a file deleted or changed since its hover fails with an error instead of opening; a text
//! file needs safe permissions, name and contents. The ordinary open also requires the default text app
//! ([`desktop_refusal`](witty_preview::desktop_refusal)). The explicit HTML action goes through `browser`
//! to verify the handler and the file seen in the panel. A terminal editor's tab is checked here too,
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
//! The module's children: `jobs` (what the window sends and gets back), `thread` (a worker thread's loop),
//! `worker_core` (running one job), `checks` (a hover's file reads, with a deadline), `desktop_check` (whether the
//! desktop opener may get a file) and `facts_cache` (the files' facts, kept for a moment); `test_exec` holds the test
//! executors and their constructors.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, unbounded};
use witty_platform::probe::{PROBE_TIMEOUT, ProbeGuard, Prober};
use witty_platform::{Desktop, DesktopApp, DesktopQueries, MountTable, ShellEditor};
use witty_preview::FileReader;

mod browser;
pub(super) use browser::html_browser;
mod checks;
mod desktop_check;
mod facts_cache;
mod jobs;
#[cfg(test)]
mod test_exec;
mod thread;
mod worker_core;

use checks::{HoverChecks, LateCheck};
use facts_cache::FactsCache;
use jobs::{Awaited, Lane, panic_error};
pub(super) use jobs::{
    Job, Open, OpenFailure, Origin, Reply, ScreenshotSaver, UpgradeHandle, WindowOpener,
};
#[cfg(test)]
pub(super) use test_exec::HeldJobs;
use thread::spawn_thread;
use worker_core::Hover;

/// A file click can authorize a launch only within this long of submission.
pub(super) const OPEN_TIMEOUT: Duration = Duration::from_secs(3);

/// The worker's state and its jobs' work, without the thread.
struct WorkerCore {
    /// Reads files on the calling thread.
    files: Arc<dyn FileReader>,
    /// Runs a hover's reads with a deadline instead; `None`: a hover reads directly too.
    checks: Option<HoverChecks>,
    /// The open lane's independent prober, sharing the hover guard.
    clicks: Option<Prober>,
    /// An independent budget for desktop queries on this lane.
    queries: DesktopQueries,
    /// The hover that waits for an overdue check, with the check's number. Only the newest hover ever does.
    wanted: Option<(u64, Hover)>,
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

/// Where an opener that started, then failed, is answered ([`OnOpenerFailure`](witty_platform::OnOpenerFailure)):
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
    /// It finished, with this answer; `None`: a hover whose file check is overdue, or a late check no hover waits for.
    Answered(Option<Reply>),
    /// It panicked (logged): its failure, when it needs an answer. Its runner stops, as its state may be broken.
    Panicked(Option<Reply>),
}

/// Runs `job` through `core`, catching a panic: every executor runs its jobs through here, and stops after a
/// [`Ran::Panicked`].
fn run_caught(core: &mut WorkerCore, job: Job, now: Instant) -> Ran {
    let awaited = Awaited::of(&job);
    caught(awaited, || core.answer(job, now))
}

/// Takes the late check `late` through `core`, with the same catch as [`run_caught`]: the rest of the hover that waits
/// for it runs here. A hover needs no failure.
fn late_caught(core: &mut WorkerCore, late: LateCheck, now: Instant) -> Ran {
    caught(None, || core.late_answer(late, now))
}

/// Runs `job`, some work of a core, catching a panic; `awaited` is answered with the failure.
fn caught(awaited: Option<Awaited>, job: impl FnOnce() -> Option<Reply>) -> Ran {
    // `AssertUnwindSafe` is sound: after a panic its runner never uses the core again (the thread ends, a test executor
    // stops), so no change the panic left half done is ever seen. The job's ports are the window's too, but a panic
    // leaves them the same whether it is caught here or ends the thread.
    match catch_unwind(AssertUnwindSafe(job)) {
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
    let text = witty_core::panic_text(payload);
    tracing::error!(
        thread = std::thread::current().name(),
        during,
        panic = text.unwrap_or("(no text)"),
        "the link worker panicked; this thread of it stops"
    );
    panic_error(text)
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

    /// Starts the worker's three threads, `witty-links`, `witty-launch` and `witty-open`; `wake` runs after each
    /// reply (a repaint request). A thread that cannot start leaves its lane off (logged): with no `witty-links`,
    /// file links never hover; with no `witty-launch`, launches and relaunches fail; with no `witty-open`, opens and
    /// screenshot saves fail.
    ///
    /// With `ask_login_shell` (the window's own environment has neither `$VISUAL` nor `$EDITOR`),
    /// `witty-links` first asks the login shell for them ([`Desktop::login_shell_editor`]), and text
    /// files' facts carry the answer.
    ///
    /// `mounts` tells a hover's file check that hangs which mount it hangs on ([`HoverChecks`]). Call this once per
    /// process: each call starts checks that know nothing of another's stuck mounts.
    pub(super) fn spawn(
        files: Arc<dyn FileReader>,
        desktop: Arc<dyn Desktop>,
        mounts: Arc<dyn MountTable>,
        ask_login_shell: bool,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let checks = HoverChecks::new(Arc::clone(&files), ProbeGuard::new(mounts), PROBE_TIMEOUT);
        Self::spawn_with(checks, files, desktop, ask_login_shell, wake)
    }

    /// [`spawn`](Self::spawn) with the hover's checks ready made, so a test can set their deadline.
    fn spawn_with(
        checks: HoverChecks,
        files: Arc<dyn FileReader>,
        desktop: Arc<dyn Desktop>,
        ask_login_shell: bool,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        // The launch thread's jobs use neither port: its core only runs them. The open thread never asks the login
        // shell: only a hover's facts carry its answer.
        let launch_core = WorkerCore::new(Arc::clone(&files), Arc::clone(&desktop), false);
        let mut open_core = WorkerCore::new(Arc::clone(&files), Arc::clone(&desktop), false);
        open_core.clicks = Some(checks.click_prober());
        let links_core = WorkerCore::new(files, desktop, ask_login_shell).with_checks(checks);
        let launch_wake = Arc::clone(&wake);
        let open_wake = Arc::clone(&wake);
        Self::new(
            Box::new(move |replies| spawn_thread("witty-links", links_core, replies, wake)),
            Box::new(move |replies| {
                spawn_thread("witty-launch", launch_core, replies, launch_wake)
            }),
            Box::new(move |replies| spawn_thread("witty-open", open_core, replies, open_wake)),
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
