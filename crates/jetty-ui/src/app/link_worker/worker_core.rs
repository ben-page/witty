//! The worker's state and its jobs' work, without the thread: [`WorkerCore`] runs one [`Job`] at a time,
//! with the files' facts cached for [`FACTS_TTL`]. A child of [`link_worker`](super), which holds the thread
//! that drives it.

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use jetty_platform::{Desktop, DesktopApp, ShellEditor};
use jetty_preview::{FileFacts, FileKind, FileReader, desktop_refusal, media_desktop_refusal};

use super::jobs::{Job, Open, OpenFailure, Reply, is_web_url};

/// How long a file's facts are reused: a file written after a check becomes a link this soon.
pub(super) const FACTS_TTL: Duration = Duration::from_secs(2);

/// Past this many cached files, expired entries are pruned on the next insert.
const FACTS_PRUNE_AT: usize = 64;

/// The most files cached, fresh or not.
pub(super) const FACTS_CAP: usize = 256;

/// The worker's state and its jobs' work, without the thread.
pub(super) struct WorkerCore {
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

impl WorkerCore {
    pub(super) fn new(
        files: Arc<dyn FileReader>,
        desktop: Arc<dyn Desktop>,
        ask_login_shell: bool,
    ) -> Self {
        Self {
            files,
            desktop,
            facts: HashMap::new(),
            apps: HashMap::new(),
            login_editor: if ask_login_shell {
                LoginEditor::Unasked
            } else {
                LoginEditor::NotWanted
            },
        }
    }

    /// The login shell's `$VISUAL` and `$EDITOR`, asked the first time (slow: the shell starts) and
    /// remembered; `None` when not wanted or the shell gave no answer.
    pub(super) fn login_editor(&mut self) -> Option<ShellEditor> {
        match &self.login_editor {
            LoginEditor::NotWanted => None,
            LoginEditor::Known(vars) => vars.clone(),
            LoginEditor::Unasked => {
                let vars = self.desktop.login_shell_editor();
                self.login_editor = LoginEditor::Known(vars.clone());
                vars
            }
        }
    }

    /// How many files' facts are cached (tests only: the cap's check).
    #[cfg(test)]
    pub(super) fn cached_files(&self) -> usize {
        self.facts.len()
    }

    /// Does `job` at `now`.
    pub(super) fn run(&mut self, job: Job, now: Instant) -> Reply {
        match job {
            Job::Facts {
                term,
                request,
                path,
            } => {
                let facts = self.facts_of(path, now);
                let app = facts.as_ref().and_then(|f| self.app_for(f));
                let editor = if facts.as_ref().map(|f| f.kind) == Some(FileKind::Text) {
                    self.login_editor()
                } else {
                    None
                };
                Reply::Facts {
                    term,
                    request,
                    facts,
                    app,
                    editor,
                }
            }
            Job::Open { open, origin } => {
                let result = self.open(&open, now);
                Reply::Opened {
                    open,
                    origin,
                    result,
                }
            }
            Job::Relaunch {
                port,
                relaunch,
                ticket,
            } => {
                // Bound: a job past this check runs even if the window gives up meanwhile; its answer names its
                // ticket, so it is told only to the relaunch it belongs to.
                let error = if ticket.cancelled() {
                    "the window gave up on it".to_owned()
                } else {
                    port.0.relaunch(*relaunch).to_string()
                };
                Reply::RelaunchFailed { ticket, error }
            }
            Job::Launch { open, launch } => {
                let shows = launch.target.clone();
                let result = (open.0)(launch).map_err(|e| e.to_string());
                Reply::Launched { shows, result }
            }
            Job::SaveScreenshot { save, image } => Reply::ScreenshotSaved {
                result: (save.0)(&image).map_err(|e| e.to_string()),
            },
        }
    }

    /// Opens `open` on the desktop, a file only once checked again at `now`. An `InTab` is only
    /// checked: the window launches it.
    fn open(&mut self, open: &Open, now: Instant) -> Result<(), OpenFailure> {
        match open {
            Open::Url(url) if is_web_url(url) => Ok(self.desktop.open_url(url)?),
            Open::Url(_) => Err(OpenFailure::Failed(
                "Jetty opens http and https addresses only".to_owned(),
            )),
            Open::Path { path, kind } => {
                self.check_again(path, *kind, now)?;
                match kind {
                    FileKind::Text => self.check_for_desktop(path)?,
                    FileKind::Image | FileKind::Audio | FileKind::Video => {
                        self.check_media_for_desktop(path, *kind)?;
                    }
                    FileKind::Folder | FileKind::Other => {}
                }
                Ok(self.desktop.open_path(Path::new(path))?)
            }
            Open::Editor { argv, file } => {
                self.check_again(file, FileKind::Text, now)?;
                Ok(self.desktop.spawn_detached(argv)?)
            }
            Open::InTab { file, .. } => Ok(self.check_again(file, FileKind::Text, now)?),
        }
    }

    /// Requires the text file `path` to be safe for the desktop opener: no execute bit, no `#!`,
    /// no `.desktop` name or `[Desktop Entry]` line, and an `xdg-mime` type whose default app is the
    /// default `text/plain` app (asked afresh for the file's type; `text/plain`'s is the cached one);
    /// no answer from `xdg-mime` refuses ([`desktop_refusal`]).
    fn check_for_desktop(&mut self, path: &str) -> Result<(), OpenFailure> {
        let head = self
            .files
            .head(Path::new(path))
            .map_err(|e| OpenFailure::Failed(e.to_string()))?
            .ok_or_else(|| OpenFailure::Failed("it is no longer there".to_owned()))?;
        let file_type = self.desktop.file_type(Path::new(path));
        // Not cached: a stale answer for the file's type could hand it to an app that runs it.
        let type_app = file_type
            .as_deref()
            .and_then(|t| self.desktop.default_app(t));
        let text_app = self.default_app("text/plain");
        let name = Path::new(path)
            .file_name()
            .map_or_else(Default::default, |n| n.to_string_lossy());
        match desktop_refusal(
            head.mode,
            &head.head,
            &name,
            file_type.as_deref(),
            type_app.as_ref().map(|a| a.id.as_str()),
            text_app.as_ref().map(|a| a.id.as_str()),
        ) {
            None => Ok(()),
            Some(why) => {
                tracing::debug!(?why, "a text file was not handed to the desktop");
                Err(OpenFailure::NotForDesktop { text: true })
            }
        }
    }

    /// Requires the image, audio or video file `path` (sniffed as `kind`) to be safe for the desktop
    /// opener: no `.desktop` name, and an `xdg-mime` type of `kind`'s own top type, not
    /// `image/svg+xml`; no answer from `xdg-mime` refuses ([`media_desktop_refusal`]). No execute-bit
    /// check (FAT and NTFS mark every file so).
    fn check_media_for_desktop(&self, path: &str, kind: FileKind) -> Result<(), OpenFailure> {
        let file_type = self.desktop.file_type(Path::new(path));
        let name = Path::new(path)
            .file_name()
            .map_or_else(Default::default, |n| n.to_string_lossy());
        match media_desktop_refusal(kind, &name, file_type.as_deref()) {
            None => Ok(()),
            Some(why) => {
                tracing::debug!(?why, "a media file was not handed to the desktop");
                Err(OpenFailure::NotForDesktop { text: false })
            }
        }
    }

    /// Reads `path`'s facts afresh (not from the cache) and requires it to still be there and still
    /// be `kind`, which is never `Other`.
    fn check_again(&mut self, path: &str, kind: FileKind, now: Instant) -> io::Result<()> {
        if kind == FileKind::Other {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Jetty opens text and media files and folders only",
            ));
        }
        self.facts.remove(path);
        match self.facts_of(path.to_owned(), now) {
            Some(f) if f.kind == kind => Ok(()),
            Some(_) => Err(io::Error::other("it changed since Jetty checked it")),
            None => Err(io::Error::new(
                io::ErrorKind::NotFound,
                "it is no longer there",
            )),
        }
    }

    /// `path`'s facts, from the cache while they are younger than [`FACTS_TTL`].
    fn facts_of(&mut self, path: String, now: Instant) -> Option<FileFacts> {
        if let Some((at, facts)) = self.facts.get(&path)
            && now.saturating_duration_since(*at) < FACTS_TTL
        {
            return facts.clone();
        }
        let facts = self.files.facts(Path::new(&path)).unwrap_or_else(|e| {
            tracing::debug!(error = %e, "a linked file could not be checked");
            None
        });
        if self.facts.len() >= FACTS_PRUNE_AT {
            self.facts
                .retain(|_, (at, _)| now.saturating_duration_since(*at) < FACTS_TTL);
        }
        if self.facts.len() >= FACTS_CAP {
            // All fresh (a pointer sweeping many files within 2 s): the oldest makes room.
            let oldest = self
                .facts
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(path, _)| path.clone());
            if let Some(oldest) = oldest {
                self.facts.remove(&oldest);
            }
        }
        self.facts.insert(path, (now, facts.clone()));
        facts
    }

    /// The desktop's app for a file with `facts`.
    fn app_for(&mut self, facts: &FileFacts) -> Option<DesktopApp> {
        let mime = match facts.kind {
            // The editor table keys on the default text app, whatever the file's own type.
            FileKind::Text => "text/plain",
            FileKind::Image | FileKind::Audio | FileKind::Video => facts.mime.as_deref()?,
            FileKind::Folder | FileKind::Other => return None,
        };
        self.default_app(mime)
    }

    /// The desktop's default app for `mime`, asked once per type.
    fn default_app(&mut self, mime: &str) -> Option<DesktopApp> {
        if let Some(app) = self.apps.get(mime) {
            return app.clone();
        }
        let app = self.desktop.default_app(mime);
        self.apps.insert(mime.to_owned(), app.clone());
        app
    }
}
