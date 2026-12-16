//! One of the link worker's threads: its loop ([`work`]), what a panic does to it ([`stop`]) and the executor that
//! sends it jobs. A child of [`link_worker`](super).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Instant;

use crossbeam_channel::{Receiver, Sender, select, unbounded};

use super::jobs::{Job, Reply, prune_superseded};
use super::{Executor, Ran, WorkerCore, late_caught, log_panic, run_caught};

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

/// A worker thread's loop: asks the login shell first when `core` wants it, then runs the jobs from `jobs` and takes
/// the late answers of `core`'s file checks, sends each reply on `replies` and wakes the window, until the window drops
/// its sender (`sender`) or its replies. It waits for no stuck check, then or before. A panic, in the query, in a job
/// or in what a late answer leads to, ends it ([`stop`]).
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
    // Sends `reply`, if there is one, and wakes the window; false once the window is gone.
    let answered = |reply: Option<Reply>| {
        let Some(reply) = reply else { return true };
        let sent = replies.send(reply).is_ok();
        if sent {
            wake();
        }
        sent
    };
    let late_checks = core.late_checks();
    let mut batch = Vec::new();
    loop {
        select! {
            recv(jobs) -> first => {
                let Ok(first) = first else { return };
                batch.push(first);
                batch.extend(jobs.try_iter());
                prune_superseded(&mut batch);
                let mut todo = batch.drain(..);
                while let Some(job) = todo.next() {
                    match run_caught(&mut core, job, Instant::now()) {
                        Ran::Answered(reply) => if !answered(reply) { return },
                        Ran::Panicked(answer) => {
                            stop(sender, answer, todo, jobs, replies, wake);
                            return;
                        }
                    }
                }
            }
            recv(late_checks) -> late => {
                // Not expected: the core holds a sender, so this channel stays open.
                let Ok(late) = late else { return };
                match late_caught(&mut core, late, Instant::now()) {
                    Ran::Answered(reply) => if !answered(reply) { return },
                    Ran::Panicked(answer) => {
                        stop(sender, answer, std::iter::empty(), jobs, replies, wake);
                        return;
                    }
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
pub(super) fn spawn_thread(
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
