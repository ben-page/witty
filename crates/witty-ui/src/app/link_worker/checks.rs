//! A hover's file checks with a deadline: [`HoverChecks`] runs each on a prober ([`witty_platform::probe`]), so a file
//! on a mount that answers nothing holds the lane for a moment and then one of [`HOVER_THREADS`] threads, not the
//! checks behind it. A child of [`link_worker`](super).
//!
//! A check is one walking call: it resolves the path's symlinks one announced step at a time, then reads the file's
//! facts at the canonical path. So a check that hangs names the mount it hangs on, and the other files on that mount
//! are refused at once.
//!
//! A check that outlives the deadline is *overdue*: its thread keeps it, and its answer comes later, if ever. Every
//! check has a number and sends its answer on the late channel under it, in time or not. Only the answer of an overdue
//! check is used ([`HoverChecks::take_overdue`]), so one that comes just as the deadline passes is neither lost nor
//! used twice. A check that panics, or is refused a step after its deadline, sends that too, so no check stays overdue
//! once its call is over.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, unbounded};
use witty_platform::probe::{ProbeError, ProbeGuard, Prober, Walk};
use witty_preview::{FileFacts, FileHead, FileReader, PreviewError};

/// The most active or stuck file calls for hovers and clicks together. At it every check is refused until a call returns. Room
/// for a few dead mounts, each of which takes one, and a read of the mount table that hangs too.
pub(super) const HOVER_THREADS: usize = 4;

/// The name of the thread the checks run on (15 bytes at most).
const THREAD: &str = "witty-link-chk";

/// What a check found at a path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Found {
    /// The file's facts.
    pub(super) facts: FileFacts,
    /// Where they were read: the path with every symlink resolved, or the path as asked by a core that reads
    /// directly.
    pub(super) canonical: PathBuf,
}

/// How a check went.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Checked {
    /// It answered in time: what is there, or `None` for no file or folder.
    Now(Option<Found>),
    /// It gave no answer, so nothing new is known of the file. Not for the cache.
    Not(NoAnswer),
    /// The check of this number is overdue; its answer comes on the late channel ([`HoverChecks::late`]).
    Late(u64),
}

/// Why a check gave no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NoAnswer {
    /// The path, or one its walk came to, was slow a moment ago and is refused for a while. Its mount is alive, so what
    /// was last found there still stands.
    Cooling,
    /// The path, its mount or the whole pool is stuck, the check panicked, or its thread could not start.
    Refused,
}

impl From<&ProbeError> for NoAnswer {
    fn from(e: &ProbeError) -> Self {
        match e {
            ProbeError::Cooling(_) => Self::Cooling,
            ProbeError::TimedOut(_)
            | ProbeError::Blocked(_)
            | ProbeError::MountBlocked(_)
            | ProbeError::Full(_)
            | ProbeError::Spawn(_)
            | ProbeError::Panicked(_) => Self::Refused,
        }
    }
}

/// A check's answer on the late channel.
#[derive(Debug)]
pub(super) struct LateCheck {
    /// The check's number.
    pub(super) number: u64,
    /// What it found; `None` for no file or folder.
    pub(super) found: Result<Option<Found>, NoAnswer>,
}

/// Why a file's head could not be read.
#[derive(Debug, thiserror::Error)]
pub(super) enum HeadError {
    /// The read gave no answer in time, was refused or panicked.
    #[error(transparent)]
    Probe(#[from] ProbeError),
    /// The read failed.
    #[error(transparent)]
    Read(#[from] PreviewError),
}

/// A check that outlived the deadline and has not answered yet.
struct Overdue {
    number: u64,
    path: String,
}

/// Runs a window's hover checks with a deadline; see the module docs. Dropping it waits for nothing: a stuck thread
/// ends when its call returns.
pub(super) struct HoverChecks {
    prober: Prober,
    guard: ProbeGuard,
    deadline: Duration,
    files: Arc<dyn FileReader>,
    /// Where each check sends its answer; every check gets a clone.
    late_tx: Sender<LateCheck>,
    late: Receiver<LateCheck>,
    /// The checks whose answer is awaited, at most one per path. Each has a stuck thread, so there are at most
    /// [`HOVER_THREADS`], plus the ones that answered since the late channel was last read.
    overdue: Vec<Overdue>,
    /// The next check's number.
    next: u64,
}

impl HoverChecks {
    /// Checks through `files`, each waited for up to `deadline` (and once more when a timeout reads the mount table).
    /// `guard` keeps the stuck paths of hover and click checks, at most [`HOVER_THREADS`], so a window has one of these.
    pub(super) fn new(files: Arc<dyn FileReader>, guard: ProbeGuard, deadline: Duration) -> Self {
        let guard = guard.with_max_active(HOVER_THREADS);
        let (late_tx, late) = unbounded();
        Self {
            prober: Prober::with_guard(deadline, guard.clone()).named(THREAD),
            guard,
            deadline,
            files,
            late_tx,
            late,
            overdue: Vec::new(),
            next: 0,
        }
    }

    /// A click retries slow paths but shares active slots and refusals for stuck mounts.
    pub(super) fn click_prober(&self) -> Prober {
        Prober::with_guard(self.deadline, self.guard.clone().retry_slow()).named("witty-open-chk")
    }

    /// Where the checks' answers arrive. It stays open as long as `self`.
    pub(super) fn late(&self) -> Receiver<LateCheck> {
        self.late.clone()
    }

    /// Checks `path`, or joins its check when that is overdue: a path is never asked about twice at once.
    pub(super) fn check(&mut self, path: &str) -> Checked {
        if let Some(overdue) = self.overdue.iter().find(|o| o.path == path) {
            return Checked::Late(overdue.number);
        }
        let number = self.next;
        self.next += 1;
        let files = Arc::clone(&self.files);
        let late = self.late_tx.clone();
        let asked = PathBuf::from(path);
        let walked = self.prober.run_walk(path, move |walk| {
            // Caught here, not left to the prober: the late channel must hear of a panic too.
            let found = catch_unwind(AssertUnwindSafe(|| look(&*files, &asked, walk)))
                .unwrap_or_else(|payload| {
                    let text = witty_core::panic_message(&*payload);
                    tracing::error!(panic = text, "a hovered file's check panicked");
                    Err(ProbeError::Panicked(text.to_owned()))
                });
            let answer = match &found {
                Ok(found) => Ok(found.clone()),
                Err(e) => Err(NoAnswer::from(e)),
            };
            // Before the call returns, so an answer the deadline just missed is there already.
            let _ = late.send(LateCheck {
                number,
                found: answer,
            });
            found
        });
        match walked {
            Ok(found) => Checked::Now(found),
            Err(ProbeError::TimedOut(_)) => {
                self.overdue.push(Overdue {
                    number,
                    path: path.to_owned(),
                });
                Checked::Late(number)
            }
            Err(e) => {
                tracing::debug!(error = %e, "a hovered file was not checked");
                Checked::Not(NoAnswer::from(&e))
            }
        }
    }

    /// The path of check `number` if it is overdue; it no longer is. `None`: its answer was used in time.
    pub(super) fn take_overdue(&mut self, number: u64) -> Option<String> {
        let at = self.overdue.iter().position(|o| o.number == number)?;
        Some(self.overdue.swap_remove(at).path)
    }

    /// The mode and first bytes of the file at `canonical`, a path a check gave.
    ///
    /// # Errors
    /// [`HeadError`]: no answer in time, a refusal, a panic, or a read that failed.
    pub(super) fn head(&mut self, canonical: &Path) -> Result<Option<FileHead>, HeadError> {
        let files = Arc::clone(&self.files);
        let at = canonical.to_path_buf();
        let head = self
            .prober
            .run_canonical(&canonical.to_string_lossy(), move || files.head(&at))?;
        Ok(head?)
    }

    /// Puts `late` back on the late channel, as if it had just arrived.
    #[cfg(test)]
    pub(super) fn send_late(&self, late: LateCheck) {
        let _ = self.late_tx.send(late);
    }

    /// Waits until all but `left` of the stuck threads have ended: a path cools down from then on, not from its late
    /// answer, which is a moment earlier.
    #[cfg(test)]
    pub(super) fn settle_to(&mut self, left: usize) {
        witty_platform::probe::test_support::settle_to(&mut self.prober, left);
    }

    /// How many checks are overdue.
    #[cfg(test)]
    pub(super) fn overdue(&self) -> usize {
        self.overdue.len()
    }
}

/// What is at `path`, each path named on `walk` before it is touched; `Err` is the step `walk` refused. A read that
/// fails finds nothing (logged).
pub(super) fn look(
    files: &dyn FileReader,
    path: &Path,
    walk: &Walk,
) -> Result<Option<Found>, ProbeError> {
    let mut refused = None;
    // A mount point is UTF-8 and a name that is not cannot be one, so a lossy path still names its mount.
    let canonical = files.canonical(path, &mut |at| match walk.step(&at.to_string_lossy()) {
        Ok(()) => true,
        Err(e) => {
            refused = Some(e);
            false
        }
    });
    if let Some(e) = refused {
        return Err(e);
    }
    let found = canonical.and_then(|canonical| {
        let Some(canonical) = canonical else {
            return Ok(None);
        };
        // The last path named, so the walk stands at it.
        let facts = files.facts(&canonical)?;
        Ok(facts.map(|facts| Found { facts, canonical }))
    });
    Ok(found.unwrap_or_else(|e| {
        tracing::debug!(error = %e, "a linked file could not be checked");
        None
    }))
}
