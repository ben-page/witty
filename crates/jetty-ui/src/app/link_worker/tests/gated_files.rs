//! A file reader whose calls hang where the test says, as on a dead mount.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use jetty_preview::{FileHead, PreviewError};

use super::*;

/// Longer than any test waits: a gate left shut ends by itself.
const GATE_LIMIT: Duration = Duration::from_secs(30);

/// Answers from a [`FakeFiles`], by canonical path, and resolves a table of symlinks one step at a time. The next touch
/// of a path given to [`hang`](Self::hang) waits for the test.
pub(super) struct GatedFiles {
    /// The files' facts and heads.
    pub(super) inner: Arc<FakeFiles>,
    links: Mutex<HashMap<PathBuf, PathBuf>>,
    gates: Mutex<HashMap<PathBuf, Gate>>,
    panics: Mutex<HashSet<PathBuf>>,
    asked: Mutex<Vec<PathBuf>>,
    touched: Mutex<Vec<PathBuf>>,
}

/// The reader's side of a [`Hang`].
struct Gate {
    entered: Sender<()>,
    open: Receiver<()>,
}

/// A call that will hang.
pub(super) struct Hang {
    /// Gets a message once the call hangs.
    pub(super) entered: Receiver<()>,
    /// Lets the call go on, by a message or by its drop.
    pub(super) open: Sender<()>,
}

impl Hang {
    /// Waits until the call hangs.
    pub(super) fn await_entered(&self) {
        self.entered
            .recv_timeout(Duration::from_secs(10))
            .expect("the call reached the gate");
    }
}

fn locked<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl GatedFiles {
    /// A reader answering `entries` (path, facts), with nothing that hangs and no link.
    pub(super) fn with(entries: &[(&str, Option<FileFacts>)]) -> Arc<Self> {
        Arc::new(Self {
            inner: FakeFiles::with(entries),
            links: Mutex::default(),
            gates: Mutex::default(),
            panics: Mutex::default(),
            asked: Mutex::default(),
            touched: Mutex::default(),
        })
    }

    /// Makes `at` a symlink to the absolute `target`.
    pub(super) fn link(&self, at: &str, target: &str) {
        locked(&self.links).insert(at.into(), target.into());
    }

    /// Makes the next touch of `path`, and no later one, wait until the test opens the gate.
    pub(super) fn hang(&self, path: &str) -> Hang {
        let (entered_tx, entered) = unbounded();
        let (open, gate) = unbounded();
        let gate = Gate {
            entered: entered_tx,
            open: gate,
        };
        locked(&self.gates).insert(path.into(), gate);
        Hang { entered, open }
    }

    /// Makes `facts` panic at `path`.
    pub(super) fn panic_at(&self, path: &str) {
        locked(&self.panics).insert(path.into());
    }

    /// How many times `path` was asked about, as a hover names it.
    pub(super) fn asked(&self, path: &str) -> usize {
        let path = Path::new(path);
        locked(&self.asked).iter().filter(|p| *p == path).count()
    }

    /// How many times `path` was touched, by any call.
    pub(super) fn touches(&self, path: &str) -> usize {
        let path = Path::new(path);
        locked(&self.touched).iter().filter(|p| *p == path).count()
    }

    /// Touches `path`, after its gate.
    fn touch(&self, path: &Path) {
        locked(&self.touched).push(path.to_path_buf());
        let gate = locked(&self.gates).remove(path);
        if let Some(gate) = gate {
            let _ = gate.entered.send(());
            let _ = gate.open.recv_timeout(GATE_LIMIT);
        }
    }
}

impl FileReader for GatedFiles {
    fn facts(&self, path: &Path) -> Result<Option<FileFacts>, PreviewError> {
        self.touch(path);
        let panics = locked(&self.panics).contains(path);
        assert!(!panics, "cannot read {}", path.display());
        self.inner.facts(path)
    }

    fn head(&self, path: &Path) -> Result<Option<FileHead>, PreviewError> {
        self.touch(path);
        self.inner.head(path)
    }

    fn canonical(
        &self,
        path: &Path,
        step: &mut dyn FnMut(&Path) -> bool,
    ) -> Result<Option<PathBuf>, PreviewError> {
        locked(&self.asked).push(path.to_path_buf());
        let mut at = PathBuf::new();
        let mut rest = path.to_path_buf();
        loop {
            let mut names = rest.components();
            let Some(name) = names.next() else { break };
            let left = names.as_path().to_path_buf();
            // The root of a link's target replaces what came before it.
            at.push(name);
            if name == Component::RootDir {
                rest = left;
                continue;
            }
            if !step(&at) {
                return Ok(None);
            }
            self.touch(&at);
            let target = locked(&self.links).get(&at).cloned();
            rest = target.map_or(left.clone(), |target| target.join(&left));
        }
        Ok(Some(at))
    }
}
