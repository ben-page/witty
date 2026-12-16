//! The context host: one `jetty-context` thread that runs every provider.
//!
//! The router talks to it only through [`ContextService`], whose methods send
//! on an unbounded channel and return at once; answers arrive through the
//! [`ContextSink`]. On its thread the host drains every queued request before
//! resolving, resolves each distinct folder once per drain, holds a terminal's
//! refreshes to one per [`HostConfig::refresh_min`], and polls the files its
//! providers watch every [`HostConfig::watch_poll`]. An answer names the folder
//! it is for, as the request gave it. A request for another folder than the one
//! last asked for owes the terminal an answer, sent even if it equals the last one
//! (a move inside a repository, or away and back); with none owed, only a changed
//! context is sent. A lookup a provider could not answer is retried by the host
//! itself. Until it is known, a terminal never answered still gets nothing, one
//! last answered for the same place keeps that context, and any other has its old
//! context cleared, once. Providers run one at a time, so at most one `git`
//! child is ever alive (`MAX_GIT_CHILDREN`). Each check of a watched file has a
//! deadline ([`HostConfig::probe_timeout`]); a file that does not answer in time
//! is skipped for that poll.

use std::collections::HashMap;
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded, select, unbounded};
use jetty_core::{
    ContextAnswer, ContextFolder, ContextKey, ContextProvider, ContextRetry, ContextService,
    ContextSink, ContextSpawner, TerminalContext, TerminalId, panic_message,
};
use tracing::{debug, error, warn};

use jetty_platform::probe::{PROBE_TIMEOUT, ProbeError, ProbeGuard, Prober};

use crate::PROBE_THREAD;

/// The nice value the context host thread (and so every `git` child it forks) runs at.
pub(crate) const CONTEXT_NICE: i32 = 10;
/// The context host thread's name.
const THREAD_NAME: &str = "jetty-context";

/// How long dropping the host waits for its thread: it covers a lookup whose filesystem probes answer at once and whose
/// `git` runs up to its 2 s timeout. A longer one is detached with a warning, as the [`ContextHost`] doc says.
const DEFAULT_STOP_WAIT: Duration = Duration::from_secs(3);

/// The shortest refresh interval and watch poll the host uses. It bounds the loop at about 1000 resolves or polls a
/// second, so a provider answering "retry after 0" cannot busy-loop it; it does not make each pass cheap.
const MIN_REFRESH: Duration = Duration::from_millis(1);

/// The longest the host's own intervals run (the poll and the refresh spacing), so that no `Instant + Duration`
/// the host computes can overflow.
const MAX_INTERVAL: Duration = Duration::from_hours(24);

/// Ends the thread's completion signal when the thread body returns or unwinds.
struct Finished(#[allow(dead_code)] Sender<()>);

/// How often the context host polls and refreshes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct HostConfig {
    /// How often watched files are checked for a changed modification time.
    pub watch_poll: Duration,
    /// The shortest time between two refresh-driven resolves of one terminal.
    pub refresh_min: Duration,
    /// The longest dropping the host waits for its thread before detaching it.
    pub stop_wait: Duration,
    /// After this long a check of a watched file is abandoned and the file is skipped for that poll.
    pub probe_timeout: Duration,
}

impl HostConfig {
    /// A configuration polling every `watch_poll` and refreshing a terminal at most once per `refresh_min`.
    #[must_use]
    pub fn new(watch_poll: Duration, refresh_min: Duration) -> Self {
        Self {
            watch_poll,
            refresh_min,
            stop_wait: DEFAULT_STOP_WAIT,
            probe_timeout: PROBE_TIMEOUT,
        }
    }

    /// This configuration, but dropping the host waits at most `stop_wait` for its thread.
    #[must_use]
    pub fn with_stop_wait(mut self, stop_wait: Duration) -> Self {
        self.stop_wait = stop_wait;
        self
    }

    /// This configuration, but a check of a watched file is abandoned after `probe_timeout`.
    #[must_use]
    pub fn with_probe_timeout(mut self, probe_timeout: Duration) -> Self {
        self.probe_timeout = probe_timeout;
        self
    }
}

impl Default for HostConfig {
    /// Polls every 2 s, refreshes a terminal at most once a second and waits 3 s for the thread on drop.
    fn default() -> Self {
        Self::new(Duration::from_secs(2), Duration::from_secs(1))
    }
}

/// Starts the context host thread with its providers. The composition root builds one.
pub struct HostSpawner {
    providers: Vec<Box<dyn ContextProvider>>,
    cfg: HostConfig,
    /// The refusal state of the host's poll prober.
    guard: ProbeGuard,
}

impl HostSpawner {
    /// A spawner whose host runs `providers`, in this order, for every folder. Its poll prober refuses through a
    /// guard of its own, which reads no mount table.
    #[must_use]
    pub fn new(providers: Vec<Box<dyn ContextProvider>>, cfg: HostConfig) -> Self {
        Self {
            providers,
            cfg,
            guard: ProbeGuard::without_mounts(Arc::new(Instant::now)),
        }
    }

    /// This spawner, but its host's poll prober refuses through `guard`, which the git provider shares at the
    /// composition root (`GitConfig::with_probe_guard`): a path stuck in either is refused by both, and one cap
    /// counts the stuck calls of both.
    #[must_use]
    pub fn with_probe_guard(mut self, guard: ProbeGuard) -> Self {
        self.guard = guard;
        self
    }

    /// The host this spawner starts, sending its answers to `sink`.
    fn into_host(self, sink: Arc<dyn ContextSink>) -> Host {
        let Self {
            providers,
            cfg,
            guard,
        } = self;
        Host::with_guard(providers, sink, cfg, guard)
    }
}

impl ContextSpawner for HostSpawner {
    /// Spawns the `jetty-context` thread. If it cannot be spawned, logs a warning and returns a service that
    /// answers nothing.
    fn start(self: Box<Self>, sink: Arc<dyn ContextSink>) -> Box<dyn ContextService> {
        let (tx, rx) = unbounded();
        let (finished_tx, finished) = bounded::<()>(0);
        let stop_wait = self.cfg.stop_wait;
        let spawned = thread::Builder::new()
            .name(THREAD_NAME.to_owned())
            .spawn(move || {
                // Dropped after the host (and its providers) on return and on unwind.
                let _finished = Finished(finished_tx);
                run_guarded((*self).into_host(sink), &rx);
            });
        let thread = match spawned {
            Ok(handle) => Some((handle, finished)),
            Err(e) => {
                // The closure, and with it the receiver, is gone: every send fails and is ignored.
                warn!(error = %e, "context host thread did not start; terminals get no context");
                None
            }
        };
        Box::new(ContextHost {
            tx,
            thread,
            stop_wait,
        })
    }
}

/// Runs the host; a panic that still ends the thread is logged, since nothing else would say terminals have
/// lost their context updates.
fn run_guarded(host: Host, rx: &Receiver<Msg>) {
    if let Err(payload) = catch_unwind(AssertUnwindSafe(|| host.run(rx))) {
        error!(
            panic = panic_message(&*payload),
            "context host thread panicked; terminals get no context until a restart"
        );
    }
}

/// Sends one answer to `sink`; `false` if the sink panicked. A sink that panics loses this send, not the host.
fn send(sink: &dyn ContextSink, answer: ContextAnswer) -> bool {
    let key = answer.key;
    match catch_unwind(AssertUnwindSafe(|| sink.context(answer))) {
        Ok(()) => true,
        Err(payload) => {
            error!(
                ?key,
                panic = panic_message(&*payload),
                "context sink panicked; this answer is lost"
            );
            false
        }
    }
}

/// A request to the host thread.
enum Msg {
    Locate(ContextKey, ContextFolder),
    Refresh(TerminalId),
    Forget(TerminalId),
    Stop,
}

/// The handle to the context host thread, returned boxed by [`HostSpawner`].
///
/// Every method sends and returns at once; a host that has stopped ignores them. Dropping it sends a stop and
/// waits at most [`HostConfig::stop_wait`] for the thread; one that has not ended by then is detached with a
/// warning and ends when its resolve returns. The `git` child is bounded by its own timeout; after `SIGKILL` its reap
/// waits up to 100 ms, then moves to a reaper thread, and with 16 of those waiting `git` is not started. The poll's
/// checks of watched files are bounded by [`HostConfig::probe_timeout`]: a stuck file is skipped and the other
/// terminals keep their updates. The git provider's filesystem calls and its spawns of `git` (the `PATH` search and the
/// exec) are bounded by `GitConfig::probe_timeout`; one that gives no answer makes the lookup `Err(retry)`, and the
/// host asks again. At the composition root the host's prober and the git provider's share one `ProbeGuard`
/// ([`HostSpawner::with_probe_guard`], `GitConfig::with_probe_guard`): a stuck call refuses its path in both
/// probers, and a stuck call on a canonical path (a watched file, a git dir) its whole mount while it is stuck; a
/// call on the shell's folder, which may go through a symlink, refuses only that folder. Both refuse every call once
/// 16 calls are stuck between them: change detection and every resolve stop until a stuck call returns. A path whose
/// stuck call returns is still refused for a cool-down: 5 s, doubling while the path keeps timing out, up to 300 s;
/// an answer in time ends it. That is one shared cap: up to 16 abandoned probe threads and 16 reaper threads, plus the
/// reap thread of each spawn that outlived its probe and then returned a child (one per such spawn, not counted).
pub struct ContextHost {
    tx: Sender<Msg>,
    /// The thread and the channel that disconnects when its body ends.
    thread: Option<(JoinHandle<()>, Receiver<()>)>,
    stop_wait: Duration,
}

impl ContextService for ContextHost {
    fn locate(&self, key: ContextKey, folder: ContextFolder) {
        let _ = self.tx.send(Msg::Locate(key, folder));
    }

    fn refresh(&self, terminal: TerminalId) {
        let _ = self.tx.send(Msg::Refresh(terminal));
    }

    fn forget(&self, terminal: TerminalId) {
        let _ = self.tx.send(Msg::Forget(terminal));
    }
}

impl Drop for ContextHost {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Stop);
        let Some((handle, finished)) = self.thread.take() else {
            return;
        };
        // Nothing is ever sent: the channel disconnects when the thread's body returns or unwinds.
        if finished.recv_timeout(self.stop_wait) == Err(RecvTimeoutError::Timeout) {
            warn!(
                wait = ?self.stop_wait,
                "context host thread did not stop in time; detaching it"
            );
            return;
        }
        if let Err(payload) = handle.join() {
            error!(
                panic = panic_message(&*payload),
                "context host thread panicked"
            );
        }
    }
}

/// A terminal the host keeps up to date.
struct Tracked {
    /// The folder last asked for.
    folder: ContextFolder,
    /// The last answer the sink took for it; `None` until the first. A lost send does not change it.
    sent: Option<ContextAnswer>,
    /// `folder` was asked for, in place of another or as the first, and the sink has taken no answer since. While
    /// this is false, `sent` is an answer for `folder`.
    owed: bool,
    /// When its last resolve started.
    last_resolve: Option<Instant>,
    /// A coalesced refresh waiting for its interval to end.
    due: Option<Instant>,
    /// When a provider that could not tell is asked again; `None` unless the last resolve was unknown.
    retry_at: Option<Instant>,
    /// The files whose change re-resolves it.
    watch: Vec<String>,
}

/// One resolve owed after a drain.
#[derive(PartialEq, Eq)]
enum Job {
    Terminal(TerminalId),
    Probe(u64, ContextFolder),
}

/// The state of the host thread.
struct Host {
    providers: Vec<Box<dyn ContextProvider>>,
    sink: Arc<dyn ContextSink>,
    cfg: HostConfig,
    /// Runs the poll's file checks, each with a deadline.
    prober: Prober,
    terminals: HashMap<TerminalId, Tracked>,
    /// Every watched file's last seen modification time (`None`: absent).
    mtimes: HashMap<String, Option<SystemTime>>,
    /// When watched files are checked next; `None` while nothing is watched.
    next_poll: Option<Instant>,
}

impl Host {
    /// A host whose poll prober refuses through a guard of its own, which reads no mount table.
    #[cfg(test)]
    fn new(
        providers: Vec<Box<dyn ContextProvider>>,
        sink: Arc<dyn ContextSink>,
        cfg: HostConfig,
    ) -> Self {
        Self::with_guard(
            providers,
            sink,
            cfg,
            ProbeGuard::without_mounts(Arc::new(Instant::now)),
        )
    }

    /// A host whose poll prober refuses through `guard`.
    fn with_guard(
        providers: Vec<Box<dyn ContextProvider>>,
        sink: Arc<dyn ContextSink>,
        cfg: HostConfig,
        guard: ProbeGuard,
    ) -> Self {
        let cfg = HostConfig {
            watch_poll: cfg.watch_poll.clamp(MIN_REFRESH, MAX_INTERVAL),
            refresh_min: cfg.refresh_min.clamp(MIN_REFRESH, MAX_INTERVAL),
            ..cfg
        };
        Self {
            providers,
            sink,
            prober: Prober::with_guard(cfg.probe_timeout, guard).named(PROBE_THREAD),
            cfg,
            terminals: HashMap::new(),
            mtimes: HashMap::new(),
            next_poll: None,
        }
    }

    /// Serves requests until [`Msg::Stop`] or until every sender is gone.
    fn run(mut self, rx: &Receiver<Msg>) {
        if let Err(e) = jetty_platform::lower_thread_priority(CONTEXT_NICE) {
            debug!(error = %e, "context host keeps its priority");
        }
        loop {
            let first = match self.next_wake() {
                None => match rx.recv() {
                    Ok(msg) => Some(msg),
                    Err(_) => return,
                },
                Some(at) => {
                    let left = at.saturating_duration_since(Instant::now());
                    select! {
                        recv(rx) -> msg => match msg {
                            Ok(msg) => Some(msg),
                            Err(_) => return,
                        },
                        default(left) => None,
                    }
                }
            };
            let now = Instant::now();
            let mut jobs = Vec::new();
            for msg in first.into_iter().chain(rx.try_iter()) {
                if !self.apply(msg, now, &mut jobs) {
                    return;
                }
            }
            self.take_due(now, &mut jobs);
            self.poll(now, &mut jobs);
            self.resolve_all(jobs);
        }
    }

    /// The earliest of the next poll, every coalesced refresh and every owed retry.
    fn next_wake(&self) -> Option<Instant> {
        self.terminals
            .values()
            .flat_map(|t| [t.due, t.retry_at])
            .flatten()
            .chain(self.next_poll)
            .min()
    }

    /// Applies one request; `false` means stop.
    fn apply(&mut self, msg: Msg, now: Instant, jobs: &mut Vec<Job>) -> bool {
        match msg {
            Msg::Locate(ContextKey::Terminal(t), folder) => {
                let tracked = self.terminals.entry(t).or_insert_with(|| Tracked {
                    folder: folder.clone(),
                    sent: None,
                    owed: true,
                    last_resolve: None,
                    due: None,
                    retry_at: None,
                    watch: Vec::new(),
                });
                tracked.owed |= tracked.folder != folder;
                tracked.folder = folder;
                tracked.due = None;
                tracked.retry_at = None;
                push_once(jobs, Job::Terminal(t));
            }
            Msg::Locate(ContextKey::Probe(id), folder) => jobs.push(Job::Probe(id, folder)),
            Msg::Refresh(t) => {
                let Some(tracked) = self.terminals.get_mut(&t) else {
                    return true;
                };
                let job = Job::Terminal(t);
                // A resolve already owed in this drain starts now, so it counts as the last one.
                let last = if jobs.contains(&job) {
                    Some(now)
                } else {
                    tracked.last_resolve
                };
                match last {
                    Some(last) if now < last + self.cfg.refresh_min => {
                        tracked.due.get_or_insert(last + self.cfg.refresh_min);
                    }
                    _ => {
                        tracked.due = None;
                        jobs.push(job);
                    }
                }
            }
            Msg::Forget(t) => {
                self.terminals.remove(&t);
                jobs.retain(|j| *j != Job::Terminal(t));
            }
            Msg::Stop => return false,
        }
        true
    }

    /// Owes a resolve to every terminal whose coalesced refresh or retry is due.
    fn take_due(&mut self, now: Instant, jobs: &mut Vec<Job>) {
        for (&t, tracked) in &mut self.terminals {
            if tracked.due.is_some_and(|due| due <= now) {
                tracked.due = None;
                push_once(jobs, Job::Terminal(t));
            }
            if tracked.retry_at.is_some_and(|at| at <= now) {
                tracked.retry_at = None;
                push_once(jobs, Job::Terminal(t));
            }
        }
    }

    /// When the poll is due, checks each distinct watched file once and owes a resolve to every terminal that
    /// watches a changed one.
    fn poll(&mut self, now: Instant, jobs: &mut Vec<Job>) {
        if self.next_poll.is_none_or(|at| at > now) {
            return;
        }
        let mut watchers: HashMap<&str, Vec<TerminalId>> = HashMap::new();
        for (&t, tracked) in &self.terminals {
            for file in &tracked.watch {
                watchers.entry(file.as_str()).or_default().push(t);
            }
        }
        for (&file, terms) in &watchers {
            // A file that cannot be checked in time is skipped: no job, and its last seen time stays.
            let Ok(seen) = probe_modified(&mut self.prober, file) else {
                continue;
            };
            let before = self.mtimes.insert(file.to_owned(), seen);
            if before.is_some_and(|before| before != seen) {
                for &t in terms {
                    push_once(jobs, Job::Terminal(t));
                }
            }
        }
        self.mtimes
            .retain(|file, _| watchers.contains_key(file.as_str()));
        self.next_poll = (!watchers.is_empty()).then(|| now + self.cfg.watch_poll);
    }

    /// Resolves every owed job, each distinct folder once, and sends the answers, each naming its folder. A
    /// terminal is sent its context when an answer is owed or the context is not the last one sent.
    ///
    /// A terminal whose lookup is unknown is resolved again after the retry time. Until then:
    ///
    /// - Never answered, it gets nothing and is still owed: a first answer says where a terminal started, and an
    ///   empty one would make the real one look like a move.
    /// - Last answered for the same place ([`same_place`]), its context stands and it keeps its watches. That context
    ///   is sent again, for the folder now asked for, only when an answer is owed.
    /// - Last answered for another place (after a `cd`), its context is stale: its watches are dropped and the empty
    ///   context is sent, once, even if the last one was empty too.
    ///
    /// A probe's unknown is answered with the empty context.
    fn resolve_all(&mut self, jobs: Vec<Job>) {
        let mut done: HashMap<ContextFolder, (Instant, Resolved)> = HashMap::new();
        for job in jobs {
            match job {
                Job::Probe(id, folder) => {
                    let ctx = match self.resolve_once(&mut done, &folder).1 {
                        Resolved::Known(ctx, _) => ctx,
                        Resolved::Unknown(_) => TerminalContext::default(),
                    };
                    let key = ContextKey::Probe(id);
                    send(&*self.sink, ContextAnswer { key, folder, ctx });
                }
                Job::Terminal(t) => {
                    let Some(tracked) = self.terminals.get_mut(&t) else {
                        continue;
                    };
                    tracked.retry_at = None;
                    let folder = tracked.folder.clone();
                    let (started, resolved) = self.resolve_once(&mut done, &folder);
                    let Some(tracked) = self.terminals.get_mut(&t) else {
                        continue;
                    };
                    // `due` stays: a refresh coalesced into this resolve still owes its trailing one, which waits
                    // `refresh_min` after this resolve, not after the drain that coalesced it.
                    tracked.last_resolve = Some(started);
                    let trailing = started + self.cfg.refresh_min;
                    tracked.due = tracked.due.map(|due| due.max(trailing));
                    let (ctx, watch) = match resolved {
                        Resolved::Known(ctx, watch) => (ctx, watch),
                        Resolved::Unknown(at) => {
                            tracked.retry_at = at;
                            match &tracked.sent {
                                Some(sent) if same_place(&sent.folder, &folder) => {
                                    (sent.ctx.clone(), tracked.watch.clone())
                                }
                                Some(_) => (TerminalContext::default(), Vec::new()),
                                None => {
                                    tracked.watch.clear();
                                    continue;
                                }
                            }
                        }
                    };
                    tracked.watch.clone_from(&watch);
                    // The baseline is read after the provider read the file, so a change in between is not seen
                    // as one: it is noticed at the file's next change, or at the next refresh.
                    for file in &watch {
                        if !self.mtimes.contains_key(file)
                            && let Ok(seen) = probe_modified(&mut self.prober, file)
                        {
                            self.mtimes.insert(file.clone(), seen);
                        }
                    }
                    if !watch.is_empty() && self.next_poll.is_none() {
                        self.next_poll = Some(Instant::now() + self.cfg.watch_poll);
                    }
                    let key = ContextKey::Terminal(t);
                    let answer = ContextAnswer { key, folder, ctx };
                    let news = tracked.owed || tracked.sent.as_ref() != Some(&answer);
                    // A lost send is not recorded, so the next resolve sends again.
                    if news && send(&*self.sink, answer.clone()) {
                        tracked.sent = Some(answer);
                        tracked.owed = false;
                    }
                }
            }
        }
    }

    /// `folder`'s result from this drain, resolving it if it has none yet.
    fn resolve_once(
        &mut self,
        done: &mut HashMap<ContextFolder, (Instant, Resolved)>,
        folder: &ContextFolder,
    ) -> (Instant, Resolved) {
        if let Some(found) = done.get(folder) {
            return found.clone();
        }
        let started = Instant::now();
        let resolved = self.resolve(folder);
        done.insert(folder.clone(), (started, resolved.clone()));
        (started, resolved)
    }

    /// Runs every provider for `folder`, one after another. A provider that panics logs an error and counts as no
    /// fact. If any provider cannot tell, the answer is unknown, with the earliest retry time among them.
    fn resolve(&mut self, folder: &ContextFolder) -> Resolved {
        let cwd = folder.logical.as_str();
        let mut facts = Vec::new();
        let mut watch = Vec::new();
        let mut unknown: Option<Duration> = None;
        for provider in &mut self.providers {
            let id = provider.id();
            let found = catch_unwind(AssertUnwindSafe(|| {
                let Some(fact) = provider.resolve(folder)? else {
                    return Ok(None);
                };
                let files = provider.watch(&fact);
                Ok::<_, ContextRetry>(Some((fact, files)))
            }));
            match found {
                Ok(Ok(Some((fact, files)))) => {
                    facts.push(fact);
                    watch.extend(files);
                }
                Ok(Ok(None)) => {}
                Ok(Err(retry)) => {
                    debug!(provider = id, cwd, after = ?retry.after, "context unknown");
                    unknown = Some(unknown.map_or(retry.after, |u| u.min(retry.after)));
                }
                Err(payload) => error!(
                    provider = id,
                    cwd,
                    panic = panic_message(&*payload),
                    "context provider panicked; no fact"
                ),
            }
        }
        if let Some(after) = unknown {
            // One deadline for every terminal in this folder, so they are due in the same drain.
            return Resolved::Unknown(Instant::now().checked_add(after.max(self.cfg.refresh_min)));
        }
        watch.sort_unstable();
        watch.dedup();
        Resolved::Known(TerminalContext::from_facts(facts), watch)
    }
}

/// What the providers made of a folder.
#[derive(Clone)]
enum Resolved {
    /// The context, and the files whose change makes it stale.
    Known(TerminalContext, Vec<String>),
    /// At least one provider could not tell; ask again then (never sooner than `refresh_min` after now).
    Unknown(Option<Instant>),
}

/// Whether `a` and `b` are one place as far as is known: equal logical paths, and canonical paths that are equal or
/// not both known. Learning the canonical path of a folder is then not a move.
fn same_place(a: &ContextFolder, b: &ContextFolder) -> bool {
    a.is_covered_by(b) || b.is_covered_by(a)
}

/// Adds `job` unless it is already owed.
fn push_once(jobs: &mut Vec<Job>, job: Job) {
    if !jobs.contains(&job) {
        jobs.push(job);
    }
}

/// `file`'s modification time, or `None` if it cannot be read (absent, for one).
fn modified(file: &str) -> Option<SystemTime> {
    fs::metadata(file).and_then(|m| m.modified()).ok()
}

/// [`modified`] with a deadline: an error if the check did not finish in time or was refused. A watched file is
/// canonical (`ContextProvider::watch`), so a stuck check refuses its whole mount.
fn probe_modified(prober: &mut Prober, file: &str) -> Result<Option<SystemTime>, ProbeError> {
    let path = file.to_owned();
    prober.run_canonical(file, move || modified(&path))
}

#[cfg(test)]
mod guard_tests;
#[cfg(test)]
mod symlink_tests;
#[cfg(test)]
mod tests;
