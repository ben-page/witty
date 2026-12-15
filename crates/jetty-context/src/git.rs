//! The git context provider: a folder's repo (through git's common dir),
//! worktree and branch.
//!
//! Discovery runs one `git rev-parse` through [`GitRunner`] and is cached per
//! folder. The branch is read from `<git dir>/HEAD`, which also revalidates
//! the cache, so a folder already known costs one small file read and no
//! process, plus the `.git` walk: one `lstat` per level (and one more for the
//! `HEAD` of a `.git` folder found) from the canonical folder up to, not
//! including, the worktree root. `resolve` also checks for the reftable stack
//! lists that `watch` names. Only reftable's placeholder `HEAD` asks git for
//! the branch.
//!
//! Every filesystem call runs as a probe through a [`Prober`], with a deadline
//! of `GitConfig::probe_timeout` (ADR-0028). The probes are: the folder check
//! and the folder's canonical path, at discovery; the `HEAD` read; the whole
//! walk (one probe); and the reftable checks (one probe). A folder on a dead
//! mount is unknown (and backs off) instead of stalling the context host. The
//! `git` spawn is a probe too, on the program: a `PATH` entry or a `git` binary
//! on a dead mount holds spawning instead of stalling the host.
//!
//! Only the probes on the git dir (the `HEAD` read, the reftable checks) are
//! canonical ([`PathKind::Canonical`]), so only their stuck calls refuse the
//! whole mount: `git rev-parse --path-format=absolute` prints the git and
//! common dirs with every symlink resolved. The folder is the shell's logical
//! one (symlinks kept), the program is as configured, and the walk climbs from
//! the canonical folder to the worktree through folders that may lie on other
//! mounts: their stuck calls refuse only their paths.

mod parse;
mod reap;
mod runner;

use std::collections::HashMap;
use std::ffi::OsString;
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use jetty_core::{Branch, ContextFact, ContextProvider, ContextRetry, GitContext, RepoId};

use crate::probe::{PROBE_TIMEOUT, PathKind, ProbeError, ProbeGuard, Prober};
use parse::{Discovery, HeadRef, output_lines, parse_head, parse_rev_parse, repo_name};
use runner::{GitRunner, RunOutcome};

/// After this long a `git` child is killed.
pub(crate) const GIT_TIMEOUT: Duration = Duration::from_secs(2);
/// The most of a `git` child's stdout that is kept; the rest is ignored.
pub(crate) const MAX_GIT_OUTPUT: usize = 64 * 1024;
/// The first suspension after a failure; it doubles per consecutive failure.
pub(crate) const BACKOFF_START: Duration = Duration::from_secs(5);
/// The longest suspension after failures.
pub(crate) const BACKOFF_MAX: Duration = Duration::from_secs(300);
/// How long spawning stays off after `git` could not be started.
pub(crate) const GIT_RECHECK: Duration = Duration::from_secs(60);
/// A `HEAD` file longer than this is not understood.
pub(crate) const MAX_HEAD_BYTES: usize = 4096;
/// The most `git` children running at once. Held by structure, not counted:
/// [`GitRunner::run`] takes `&mut self` and returns only after its child has
/// exited and been reaped, or been killed, and the context host runs providers
/// one after another on its single thread. A killed child that has not exited
/// waits on a reaper thread, at most [`MAX_UNREAPED`](reap::MAX_UNREAPED) of
/// them; a spawn that outlived its probe counts against its prober's guard's
/// stuck cap, and its child is killed when it arrives.
pub(crate) const MAX_GIT_CHILDREN: usize = 1;
const _: () = assert!(MAX_GIT_CHILDREN == 1, "GitRunner runs one child at a time");
/// Discovered folders kept; the cache is cleared when it reaches this.
const MAX_DISCOVERIES: usize = 256;

/// A `.git` entry (or its `HEAD`) whose modification time is this close to now
/// is not trusted: a change in the same timestamp tick as the snapshot, or
/// between git's run and the walk, could go unseen.
const RACY_WINDOW: Duration = Duration::from_secs(2);

/// The discovery call's arguments after `rev-parse`.
const DISCOVER_ARGS: [&str; 6] = [
    "--path-format=absolute",
    "--git-dir",
    "--git-common-dir",
    "--is-bare-repository",
    "--is-inside-work-tree",
    "--show-toplevel",
];

/// How [`GitProvider`] runs `git`.
#[derive(Clone)]
#[non_exhaustive]
pub struct GitConfig {
    /// The `git` program: a name looked up on `env`'s `PATH`, or a path.
    pub program: PathBuf,
    /// After this long a child is killed.
    pub timeout: Duration,
    /// The environment children start from; every `GIT_*` variable is dropped
    /// from it and the wrapper's fixed variables are added.
    pub env: Vec<(OsString, OsString)>,
    /// The first suspension after a failure.
    pub backoff_start: Duration,
    /// The longest suspension after consecutive failures.
    pub backoff_max: Duration,
    /// How long spawning stays off after `git` could not be started.
    pub recheck: Duration,
    /// The clock for back-off and recheck times.
    pub now: Arc<dyn Fn() -> Instant + Send + Sync>,
    /// After this long a filesystem call is abandoned and its folder is
    /// unknown.
    pub probe_timeout: Duration,
    /// The refusal state the provider's filesystem calls share with other
    /// probers (the context host's poll); `None`: a guard of its own, which
    /// reads no mount table.
    pub probe_guard: Option<ProbeGuard>,
}

impl GitConfig {
    /// `git` from `PATH`, the server's environment, the wrapper's constants
    /// and the real clock.
    #[must_use]
    pub fn from_env() -> Self {
        Self {
            program: PathBuf::from("git"),
            timeout: GIT_TIMEOUT,
            env: std::env::vars_os().collect(),
            backoff_start: BACKOFF_START,
            backoff_max: BACKOFF_MAX,
            recheck: GIT_RECHECK,
            now: Arc::new(Instant::now),
            probe_timeout: PROBE_TIMEOUT,
            probe_guard: None,
        }
    }

    /// This configuration, but the provider's filesystem calls refuse through
    /// `guard`, which the context host's poll shares at the composition root:
    /// a folder stuck in either is refused by both, and one cap counts the
    /// stuck calls of both. The probe cool-downs, and the time a stuck call
    /// returned, then run on the guard's clock, not on [`now`](Self::now);
    /// the `git` back-off and recheck keep `now`.
    #[must_use]
    pub fn with_probe_guard(mut self, guard: ProbeGuard) -> Self {
        self.probe_guard = Some(guard);
        self
    }
}

impl fmt::Debug for GitConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GitConfig")
            .field("program", &self.program)
            .field("timeout", &self.timeout)
            .field("env", &format_args!("[{} variables]", self.env.len()))
            .field("backoff_start", &self.backoff_start)
            .field("backoff_max", &self.backoff_max)
            .field("recheck", &self.recheck)
            .field("probe_timeout", &self.probe_timeout)
            .field("probe_guard", &self.probe_guard)
            .finish_non_exhaustive()
    }
}

/// What `symlink_metadata` says about a file or folder.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Stamp {
    is_dir: bool,
    len: u64,
    modified: SystemTime,
}

/// A `.git` entry between a folder and its worktree root, which git skipped
/// (it is not a valid repo): the entry's stamp and, for a folder, its `HEAD`'s
/// (`None` when absent).
#[derive(Clone, Debug, PartialEq, Eq)]
struct GitEntry {
    path: PathBuf,
    stamp: Stamp,
    head: Option<Stamp>,
}

/// A folder's discovery, and where to look for a repo made since.
struct Cached {
    /// What git found for the folder.
    discovery: Discovery,
    /// The canonical folder, set only when it is strictly under the
    /// discovery's worktree: a `.git` between it and the worktree (excluded)
    /// is a repo or linked worktree made after the discovery, unless it was
    /// already there and skipped.
    walk_from: Option<String>,
    /// The `.git` entries the walk found at discovery, all skipped by git.
    /// `None` with a `walk_from`: the walk could not be trusted, so the folder
    /// is discovered again on every lookup. `None` without one: there is
    /// nothing to walk, and the cache answers.
    entries: Option<Vec<GitEntry>>,
}

/// Resolves a folder's git context by running only `git rev-parse`, under the
/// defensive wrapper, and reading `HEAD`.
///
/// Blocking: a call may wait for one `git` child for up to the configured
/// timeout, then for its exit after `SIGKILL` for up to 100 ms (a reaper thread
/// takes it after that), and for each filesystem call and each spawn of `git`
/// for up to the probe timeout. Run it only on the context host's thread.
pub struct GitProvider {
    runner: GitRunner,
    /// Runs every filesystem call with a deadline.
    prober: Prober,
    /// The first back-off, the least a full prober asks the host to wait.
    backoff_start: Duration,
    /// Discoveries by folder.
    discoveries: HashMap<String, Cached>,
    /// The fact the last `resolve` returned and the files `watch` names for it.
    last: Option<(ContextFact, Vec<String>)>,
}

impl GitProvider {
    /// A provider with [`GitConfig::from_env`].
    #[must_use]
    pub fn new() -> Self {
        Self::with_config(GitConfig::from_env())
    }

    /// A provider with `cfg`.
    #[must_use]
    pub fn with_config(cfg: GitConfig) -> Self {
        let prober = match &cfg.probe_guard {
            Some(guard) => Prober::with_guard(cfg.probe_timeout, guard.clone()),
            None => Prober::with_clock(cfg.probe_timeout, Arc::clone(&cfg.now)),
        };
        Self {
            prober,
            backoff_start: cfg.backoff_start,
            runner: GitRunner::new(cfg),
            discoveries: HashMap::new(),
            last: None,
        }
    }

    /// Unknown, to be asked again when the runner would run git for `key`.
    fn unknown(&self, key: &str) -> ContextRetry {
        ContextRetry {
            after: self.runner.retry_after(key),
        }
    }

    /// `f`, which touches `path` as the caller got it ([`PathKind::AsGiven`]),
    /// through the prober. A probe that gives no value is unknown. A timeout,
    /// a refusal for a stuck or cooling path or mount, a spawn error or a
    /// panic is a failure for `key`: it backs off. A refusal for a full prober
    /// (`ProbeError::Full`) says nothing about this folder, so it is not a
    /// failure: the answer is `Err(retry)` at the folder's current back-off,
    /// and at least the configured start value, and the back-off does not
    /// grow.
    fn probe<T: Send + 'static>(
        &mut self,
        key: &str,
        path: &str,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, ContextRetry> {
        self.probe_as(key, path, PathKind::AsGiven, f)
    }

    /// [`probe`](Self::probe) on a canonical `path` (a git dir git printed):
    /// a stuck call refuses its whole mount.
    fn probe_canonical<T: Send + 'static>(
        &mut self,
        key: &str,
        path: &str,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, ContextRetry> {
        self.probe_as(key, path, PathKind::Canonical, f)
    }

    /// [`probe`](Self::probe) or [`probe_canonical`](Self::probe_canonical),
    /// as `kind` says.
    fn probe_as<T: Send + 'static>(
        &mut self,
        key: &str,
        path: &str,
        kind: PathKind,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, ContextRetry> {
        self.prober.run_as(path, kind, f).map_err(|e: ProbeError| {
            tracing::debug!(path, error = %e, "filesystem probe gave no answer");
            if matches!(e, ProbeError::Full(_)) {
                return ContextRetry {
                    after: self.unknown(key).after.max(self.backoff_start),
                };
            }
            self.runner.failed(key);
            self.unknown(key)
        })
    }

    /// The folder's discovery and `HEAD`: from the cache while its `HEAD` is
    /// readable and the `.git` walk finds what it found at discovery (the
    /// `HEAD` read and the whole walk are one probe each), otherwise from
    /// git. `Ok(None)`: not a repository. `Err`: git or the filesystem could
    /// not tell (the discovery stays cached).
    fn discover(&mut self, cwd: &str) -> Result<Option<(Discovery, HeadRef)>, ContextRetry> {
        // The back-off is the folder's own: another folder's failure or answer
        // says nothing about this one, even in the same repo.
        let key = cwd.to_owned();
        if let Some(hit) = self.cache_hit(&key, cwd)? {
            return Ok(Some(hit));
        }
        let dir = cwd.to_owned();
        if !self.probe(&key, cwd, move || Path::new(&dir).is_dir())? {
            self.discoveries.remove(cwd);
            return Ok(None);
        }
        let before_git = SystemTime::now();
        let RunOutcome::Output { code, stdout } =
            self.runner.run(&mut self.prober, &key, cwd, &DISCOVER_ARGS)
        else {
            return Err(self.unknown(&key));
        };
        if code == 128 && output_lines(&stdout).count() < 4 {
            // Not a repository (or one git refuses, such as another user's):
            // an answer, not a failure.
            tracing::debug!(cwd, "not in a git repository");
            self.runner.succeeded(&key);
            self.discoveries.remove(cwd);
            return Ok(None);
        }
        let Some(d) = parse_rev_parse(&stdout) else {
            tracing::debug!(cwd, code, "git rev-parse output not understood");
            self.runner.failed(&key);
            return Err(self.unknown(&key));
        };
        self.runner.succeeded(&key);
        let (dir, top) = (cwd.to_owned(), d.worktree.clone());
        let (walk_from, entries) = self.probe(&key, cwd, move || {
            walk_at_discovery(&dir, top.as_deref(), before_git)
        })?;
        if self.discoveries.len() >= MAX_DISCOVERIES {
            self.discoveries.clear();
        }
        let cached = Cached {
            discovery: d.clone(),
            walk_from,
            entries,
        };
        self.discoveries.insert(cwd.to_owned(), cached);
        let git_dir = d.git_dir.clone();
        let head = self.probe_canonical(&key, &d.git_dir, move || read_head(&git_dir))?;
        let head = head.map_or(HeadRef::Unknown, |h| parse_head(&h));
        Ok(Some((d, head)))
    }

    /// The cached folder's discovery and `HEAD` when the cache still answers:
    /// `HEAD` is readable and, for a folder under its worktree, the `.git`
    /// entries between them are the ones, with the stamps, recorded at
    /// discovery (a new, removed or changed one, and an untrusted walk, are a
    /// miss). Two probes: `HEAD` (on the git dir), then the walk (on the
    /// folder it starts from); none when the walk at discovery was not
    /// trusted, which always misses. `Ok(None)`: discover again.
    fn cache_hit(
        &mut self,
        key: &str,
        cwd: &str,
    ) -> Result<Option<(Discovery, HeadRef)>, ContextRetry> {
        let Some(c) = self.discoveries.get(cwd) else {
            return Ok(None);
        };
        if c.walk_from.is_some() && c.entries.is_none() {
            return Ok(None);
        }
        let discovery = c.discovery.clone();
        let walk = c.walk_from.clone().zip(discovery.worktree.clone());
        let git_dir = discovery.git_dir.clone();
        let Some(head) =
            self.probe_canonical(key, &discovery.git_dir, move || read_head(&git_dir))?
        else {
            return Ok(None);
        };
        if let Some((from, top)) = walk {
            let path = from.clone();
            let now = self.probe(key, &path, move || {
                git_entries_between(&from, &top, SystemTime::now())
            })?;
            let known = self.discoveries.get(cwd).and_then(|c| c.entries.as_ref());
            if now.is_none() || now.as_ref() != known {
                return Ok(None);
            }
        }
        Ok(Some((discovery, parse_head(&head))))
    }

    /// Stalls this provider's filesystem calls at or under `prefix` until the
    /// returned sender is dropped.
    #[cfg(test)]
    pub(crate) fn stall_probes_under(&mut self, prefix: &str) -> crossbeam_channel::Sender<()> {
        self.prober.stall_under(prefix)
    }

    /// How many of this provider's filesystem calls are stuck.
    #[cfg(test)]
    pub(crate) fn stuck_probes(&self) -> usize {
        self.prober.stuck()
    }

    /// Waits up to `within` for the stuck filesystem calls to end; true when
    /// none are left.
    #[cfg(test)]
    pub(crate) fn settle_probes(&mut self, within: Duration) -> bool {
        self.prober.settle(within)
    }

    /// The branch `head` names; reftable's placeholder asks git.
    fn branch(&mut self, cwd: &str, key: &str, head: HeadRef) -> Result<Branch, ContextRetry> {
        Ok(match head {
            HeadRef::Branch(name) => Branch::Named(name),
            HeadRef::Detached(id) => Branch::Detached(id.chars().take(7).collect()),
            HeadRef::Placeholder => self.ask_branch(cwd, key)?,
            HeadRef::Unknown => Branch::Unknown,
        })
    }

    /// `git rev-parse --abbrev-ref HEAD`: a branch name, or `HEAD` when
    /// detached (then the short id). An unborn branch exits 128: `Unknown`.
    fn ask_branch(&mut self, cwd: &str, key: &str) -> Result<Branch, ContextRetry> {
        match self
            .runner
            .run(&mut self.prober, key, cwd, &["--abbrev-ref", "HEAD"])
        {
            RunOutcome::Output { code: 0, stdout } => match one_word(&stdout) {
                Some("HEAD") => self.ask_short_id(cwd, key),
                Some(name) => {
                    self.runner.succeeded(key);
                    Ok(Branch::Named(name.to_owned()))
                }
                None => {
                    self.runner.failed(key);
                    Err(self.unknown(key))
                }
            },
            RunOutcome::Output { .. } => {
                self.runner.succeeded(key);
                Ok(Branch::Unknown)
            }
            _ => Err(self.unknown(key)),
        }
    }

    /// `git rev-parse --short=7 HEAD`: the detached `HEAD`'s short id.
    fn ask_short_id(&mut self, cwd: &str, key: &str) -> Result<Branch, ContextRetry> {
        match self
            .runner
            .run(&mut self.prober, key, cwd, &["--short=7", "HEAD"])
        {
            RunOutcome::Output { code: 0, stdout } => match one_word(&stdout) {
                Some(id) if is_short_id(id) => {
                    self.runner.succeeded(key);
                    Ok(Branch::Detached(id.to_owned()))
                }
                _ => {
                    self.runner.failed(key);
                    Err(self.unknown(key))
                }
            },
            RunOutcome::Output { .. } => {
                self.runner.succeeded(key);
                Ok(Branch::Unknown)
            }
            _ => Err(self.unknown(key)),
        }
    }
}

impl Default for GitProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl ContextProvider for GitProvider {
    fn id(&self) -> &'static str {
        "git"
    }

    fn resolve(&mut self, cwd: &str) -> Result<Option<ContextFact>, ContextRetry> {
        // No answer (none, or unknown) leaves nothing for `watch` to name.
        self.last = None;
        if !Path::new(cwd).is_absolute() {
            return Ok(None);
        }
        let Some((d, head)) = self.discover(cwd)? else {
            return Ok(None);
        };
        let branch = self.branch(cwd, cwd, head)?;
        let (git_dir, common_dir) = (d.git_dir.clone(), d.common_dir.clone());
        let files =
            self.probe_canonical(cwd, &d.git_dir, move || watch_files(&git_dir, &common_dir))?;
        // A full answer ends the folder's run of failures, so a later stall
        // backs off from the start, not doubled. It comes after any git run
        // (reftable's placeholder), so a git back-off is never undone before
        // git has answered: every failure above returns early. Only this
        // folder's: another folder of the repo keeps its own.
        self.runner.succeeded(cwd);
        let fact = ContextFact::Git(GitContext {
            repo: RepoId::new(d.common_dir.clone()),
            repo_name: repo_name(&d.common_dir),
            worktree: d.worktree,
            branch,
        });
        self.last = Some((fact.clone(), files));
        Ok(Some(fact))
    }

    /// The files computed by the last `resolve`, when `fact` is the fact it
    /// returned; otherwise none.
    fn watch(&self, fact: &ContextFact) -> Vec<String> {
        match &self.last {
            Some((last, files)) if last == fact => files.clone(),
            _ => Vec::new(),
        }
    }
}

/// `<git dir>/HEAD`, plus the reftable stack lists that exist:
/// `<git dir>/reftable/tables.list` (a linked worktree keeps its own `HEAD`
/// there, and in reftable its `HEAD` file never changes) and
/// `<common dir>/reftable/tables.list` (the branches). The two are one file in
/// the main worktree, listed once.
fn watch_files(git_dir: &str, common_dir: &str) -> Vec<String> {
    let mut files = vec![format!("{git_dir}/HEAD")];
    for dir in [git_dir, common_dir] {
        let tables = format!("{dir}/reftable/tables.list");
        if !files.contains(&tables) && Path::new(&tables).is_file() {
            files.push(tables);
        }
    }
    files
}

/// The walk at discovery: the canonical `cwd` when it lies strictly under
/// `top` (the worktree as git printed it), and the `.git` entries between
/// them, judged against `before_git`, the time just before git ran. Both are
/// `None` otherwise (nothing to walk).
fn walk_at_discovery(
    cwd: &str,
    top: Option<&str>,
    before_git: SystemTime,
) -> (Option<String>, Option<Vec<GitEntry>>) {
    let Some(top) = top else {
        return (None, None);
    };
    let Some(canonical) = walk_start(cwd, top) else {
        return (None, None);
    };
    let entries = git_entries_between(&canonical, top, before_git);
    (Some(canonical), entries)
}

/// The canonical `cwd`, when it lies strictly under `top` (the worktree as
/// git printed it, which is canonical); else `None`.
fn walk_start(cwd: &str, top: &str) -> Option<String> {
    let canonical = std::fs::canonicalize(cwd)
        .ok()?
        .into_os_string()
        .into_string()
        .ok()?;
    let under = canonical
        .strip_prefix(top)
        .is_some_and(|rest| rest.starts_with('/'));
    under.then_some(canonical)
}

/// The stamp of `meta`; `None` when its modification time cannot be read,
/// is later than now or is within [`RACY_WINDOW`] of it.
fn stamp(meta: &std::fs::Metadata, now: SystemTime) -> Option<Stamp> {
    let modified = meta.modified().ok()?;
    let age = now.duration_since(modified).ok()?;
    (age >= RACY_WINDOW).then_some(Stamp {
        is_dir: meta.is_dir(),
        len: meta.len(),
        modified,
    })
}

/// The `.git` entries (and the `HEAD` of each folder) in every folder from
/// `from` up to `top` (excluded), nearest first. `None` when the walk cannot be
/// trusted: an error other than `NotFound`, a modification time that cannot be
/// read or is racy (see [`RACY_WINDOW`]), or a symlink, whose target can change
/// unseen. A stamp is racy when its time is within [`RACY_WINDOW`] of `now`.
fn git_entries_between(from: &str, top: &str, now: SystemTime) -> Option<Vec<GitEntry>> {
    let mut entries = Vec::new();
    let mut dir = Path::new(from);
    let top = Path::new(top);
    while dir != top {
        let path = dir.join(".git");
        match std::fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return None,
            Ok(meta) if meta.file_type().is_symlink() => return None,
            Ok(meta) => {
                let entry = stamp(&meta, now)?;
                let head = if entry.is_dir {
                    match std::fs::symlink_metadata(path.join("HEAD")) {
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                        Err(_) => return None,
                        Ok(h) => Some(stamp(&h, now)?),
                    }
                } else {
                    None
                };
                entries.push(GitEntry {
                    path,
                    stamp: entry,
                    head,
                });
            }
        }
        dir = dir.parent()?;
    }
    Some(entries)
}

/// The bytes of `<git_dir>/HEAD`, at most one past [`MAX_HEAD_BYTES`] (so an
/// over-long file is seen as such); `None` if it is not a readable file.
fn read_head(git_dir: &str) -> Option<Vec<u8>> {
    let path = Path::new(git_dir).join("HEAD");
    // Before the open: a FIFO or device is never opened (its open can have effects).
    if !std::fs::metadata(&path).ok()?.is_file() {
        return None;
    }
    // One non-blocking open (never waits), then a check of the open file: it narrows the window
    // after the check above and guards what is read (a file swapped in is checked again).
    let file = jetty_platform::open_read_nonblocking(&path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let limit = u64::try_from(MAX_HEAD_BYTES + 1).unwrap_or(u64::MAX);
    let mut bytes = Vec::new();
    file.take(limit).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// The output's only line when it is one word (no spaces or control
/// characters), else `None`.
fn one_word(stdout: &str) -> Option<&str> {
    let line = stdout.strip_suffix('\n').unwrap_or(stdout);
    let ok = !line.is_empty() && !line.chars().any(|c| c.is_whitespace() || c.is_control());
    ok.then_some(line)
}

/// An abbreviated object id: 4 to 64 hex digits.
fn is_short_id(id: &str) -> bool {
    (4..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod mount_tests;
#[cfg(test)]
mod tests;
