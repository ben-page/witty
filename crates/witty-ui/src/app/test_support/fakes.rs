//! The harness's fakes: a recording [`Desktop`], a table-backed [`FileReader`] and the client-state stores
//! (one that keeps nothing, one that hands each save to a channel). The parent, [`super`], builds the app over them.

use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use witty_core::{ClientState, ClientStateStore, StoreError};
use witty_platform::{Desktop, DesktopApp, OnOpenerFailure, ShellEditor};
use witty_preview::{FileFacts, FileHead, FileReader, PreviewError};

use crate::app::ClientApp;

/// One call to the recording [`FakeDesktop`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::app) enum DesktopCall {
    /// `open_url`.
    Url(String),
    /// `open_path`.
    Path(std::path::PathBuf),
    /// `spawn_detached`.
    Spawn(Vec<String>),
    /// `default_app`, with the MIME type asked about.
    DefaultApp(String),
    /// `file_type`, with the path asked about.
    FileType(std::path::PathBuf),
    /// `login_shell_editor`.
    LoginEditor,
}

/// A [`Desktop`] that records its calls instead of opening anything.
///
/// `fail` makes `open_url`, `open_path` and `spawn_detached` return an error (a `NotFound` with that text);
/// otherwise each keeps its failure callback, for [`FakeDesktop::fail_opener`] (an opener that started, then
/// failed). `apps` answers `default_app` by MIME type, and `file_types` answers `file_type` by path (`None`
/// otherwise, as with no `xdg-mime`). Clones share the same record.
#[derive(Clone, Default)]
pub(in crate::app) struct FakeDesktop {
    /// Every call, in order.
    pub(in crate::app) calls: Arc<Mutex<Vec<DesktopCall>>>,
    /// The error text to fail with, if any.
    pub(in crate::app) fail: Arc<Mutex<Option<String>>>,
    /// The default app for each MIME type.
    pub(in crate::app) apps: Arc<Mutex<Vec<(String, DesktopApp)>>>,
    /// The desktop's type for each path.
    pub(in crate::app) file_types: Arc<Mutex<Vec<(String, String)>>>,
    /// What the login shell sets `$VISUAL` and `$EDITOR` to; `None`: no answer.
    pub(in crate::app) login_editor: Arc<Mutex<Option<ShellEditor>>>,
    /// The failure callback of each open that started, oldest first.
    pub(in crate::app) openers: Arc<Mutex<Vec<OnOpenerFailure>>>,
}

impl FakeDesktop {
    /// Records `call`, then fails if told to (dropping `failed`, as a failure known at once does), else keeps
    /// `failed`.
    fn record(&self, call: DesktopCall, failed: OnOpenerFailure) -> io::Result<()> {
        self.calls.lock().expect("calls lock").push(call);
        if let Some(text) = self.fail.lock().expect("fail lock").as_deref() {
            return Err(io::Error::new(io::ErrorKind::NotFound, text.to_owned()));
        }
        self.openers.lock().expect("openers lock").push(failed);
        Ok(())
    }

    /// The oldest open still kept fails after its start with `error`, as a real opener's exit reports it; whether
    /// one was kept.
    pub(in crate::app) fn fail_opener(&self, error: &str) -> bool {
        let oldest = {
            let mut openers = self.openers.lock().expect("openers lock");
            (!openers.is_empty()).then(|| openers.remove(0))
        };
        match oldest {
            Some(failed) => {
                failed(error.to_owned());
                true
            }
            None => false,
        }
    }

    /// The calls so far.
    pub(in crate::app) fn calls(&self) -> Vec<DesktopCall> {
        self.calls.lock().expect("calls lock").clone()
    }
}

impl Desktop for FakeDesktop {
    fn open_url(&self, url: &str, failed: OnOpenerFailure) -> io::Result<()> {
        self.record(DesktopCall::Url(url.to_owned()), failed)
    }

    fn open_path(&self, path: &Path, failed: OnOpenerFailure) -> io::Result<()> {
        self.record(DesktopCall::Path(path.to_owned()), failed)
    }

    fn spawn_detached(&self, argv: &[String], failed: OnOpenerFailure) -> io::Result<()> {
        self.record(DesktopCall::Spawn(argv.to_vec()), failed)
    }

    fn default_app(&self, mime: &str) -> Option<DesktopApp> {
        self.calls
            .lock()
            .expect("calls lock")
            .push(DesktopCall::DefaultApp(mime.to_owned()));
        let apps = self.apps.lock().expect("apps lock");
        apps.iter().find(|(m, _)| m == mime).map(|(_, a)| a.clone())
    }

    fn file_type(&self, path: &Path) -> Option<String> {
        self.calls
            .lock()
            .expect("calls lock")
            .push(DesktopCall::FileType(path.to_owned()));
        let types = self.file_types.lock().expect("file types lock");
        types
            .iter()
            .find(|(p, _)| Path::new(p) == path)
            .map(|(_, t)| t.clone())
    }

    fn login_shell_editor(&self) -> Option<ShellEditor> {
        self.calls
            .lock()
            .expect("calls lock")
            .push(DesktopCall::LoginEditor);
        self.login_editor.lock().expect("login editor lock").clone()
    }
}

type OnPreview = Box<dyn Fn(&Path) + Send>;

/// A [`FileReader`] answering from a table of paths, counting its `facts` calls; a path not in the
/// table is unreadable (an error). A path the table has facts for has a head: the one
/// [`FakeFiles::set_head`] gave it, else [`FakeFiles::PLAIN`] (mode 0644, plain text).
#[derive(Default)]
pub(in crate::app) struct FakeFiles {
    table: Mutex<Vec<(String, Option<FileFacts>)>>,
    heads: Mutex<Vec<(String, FileHead)>>,
    calls: Mutex<usize>,
    pub(in crate::app) on_preview: Mutex<Option<OnPreview>>,
}

impl FakeFiles {
    /// The head of a file the table has facts for and no head was set for.
    pub(in crate::app) const PLAIN: (u32, &'static [u8]) = (0o100_644, b"plain text\n");

    /// A reader answering `entries` (path, facts).
    pub(in crate::app) fn with(entries: &[(&str, Option<FileFacts>)]) -> Arc<Self> {
        Arc::new(Self {
            table: Mutex::new(
                entries
                    .iter()
                    .map(|(p, f)| ((*p).to_owned(), f.clone()))
                    .collect(),
            ),
            heads: Mutex::new(Vec::new()),
            calls: Mutex::new(0),
            on_preview: Mutex::new(None),
        })
    }

    /// Gives `path` the permission bits `mode` and first bytes `head`.
    pub(in crate::app) fn set_head(&self, path: &str, mode: u32, head: &[u8]) {
        let mut heads = self.heads.lock().expect("heads lock");
        heads.retain(|(p, _)| p != path);
        heads.push((
            path.to_owned(),
            FileHead {
                mode,
                head: head.to_vec(),
            },
        ));
    }

    /// Makes `path` answer `facts` from now on (a file written, changed or deleted).
    pub(in crate::app) fn set(&self, path: &str, facts: Option<FileFacts>) {
        let mut table = self.table.lock().expect("table lock");
        table.retain(|(p, _)| p != path);
        table.push((path.to_owned(), facts));
    }

    /// How many times `facts` was called.
    pub(in crate::app) fn calls(&self) -> usize {
        *self.calls.lock().expect("calls lock")
    }
}

impl FileReader for FakeFiles {
    fn preview(
        &self,
        path: &Path,
        _cache: &mut witty_preview::PreviewCache,
    ) -> Result<Option<Arc<witty_preview::MediaPreview>>, PreviewError> {
        if let Some(on_preview) = self.on_preview.lock().unwrap().as_ref() {
            on_preview(path);
        }
        Ok(None)
    }

    fn facts(&self, path: &Path) -> Result<Option<FileFacts>, PreviewError> {
        *self.calls.lock().expect("calls lock") += 1;
        let table = self.table.lock().expect("table lock");
        match table.iter().find(|(p, _)| Path::new(p) == path) {
            Some((_, f)) => Ok(f.clone()),
            None => Err(PreviewError::Io {
                path: path.display().to_string(),
                source: io::Error::other("unreadable"),
            }),
        }
    }

    fn head(&self, path: &Path) -> Result<Option<FileHead>, PreviewError> {
        let there = self
            .table
            .lock()
            .expect("table lock")
            .iter()
            .any(|(p, f)| Path::new(p) == path && f.is_some());
        if !there {
            return Ok(None);
        }
        let heads = self.heads.lock().expect("heads lock");
        Ok(Some(
            heads
                .iter()
                .find(|(p, _)| Path::new(p) == path)
                .map_or_else(
                    || FileHead {
                        mode: Self::PLAIN.0,
                        head: Self::PLAIN.1.to_vec(),
                    },
                    |(_, h)| h.clone(),
                ),
        ))
    }
}

/// A client state store that keeps nothing.
pub(in crate::app) struct NoStore;

impl ClientStateStore for NoStore {
    fn load(&self) -> Result<ClientState, StoreError> {
        Ok(ClientState::default())
    }

    fn save(&self, _state: &ClientState) -> Result<(), StoreError> {
        Ok(())
    }
}

/// A client-state store that hands each saved state to a channel.
pub(in crate::app) struct SavesTo(pub(in crate::app) Mutex<crossbeam_channel::Sender<ClientState>>);

impl ClientStateStore for SavesTo {
    fn load(&self) -> Result<ClientState, StoreError> {
        Ok(ClientState::default())
    }
    fn save(&self, state: &ClientState) -> Result<(), StoreError> {
        let _ = self.0.lock().expect("not poisoned").send(state.clone());
        Ok(())
    }
}

impl ClientApp {
    /// Points this window's client-state saves at a channel ([`SavesTo`]):
    /// read them with [`Self::saved_states`].
    pub(in crate::app) fn saves_to_channel(&mut self) -> crossbeam_channel::Receiver<ClientState> {
        let (to_store, saved) = crossbeam_channel::unbounded();
        self.client_state_store = Arc::new(SavesTo(Mutex::new(to_store)));
        saved
    }

    /// Every client state this window has saved to `saved` since the last
    /// call. A save is spawned before the call that starts it returns, and
    /// its thread holds a clone of the store until after it has saved; so
    /// once the window holds the only reference again, every save has
    /// reached the channel.
    pub(in crate::app) fn saved_states(
        &self,
        saved: &crossbeam_channel::Receiver<ClientState>,
    ) -> Vec<ClientState> {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Arc::strong_count(&self.client_state_store) > 1 && Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert_eq!(
            Arc::strong_count(&self.client_state_store),
            1,
            "a save thread is still running"
        );
        saved.try_iter().collect()
    }
}

// The module is test-only already.
mod tests {
    use super::*;

    #[test]
    fn the_test_store_meets_the_store_contract() {
        use witty_core::conformance::{Retention, client_state_store_conformance};
        client_state_store_conformance(|| NoStore, Retention::Discards);
    }
}
