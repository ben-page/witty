//! The worker's state and its jobs' work, without the thread: [`WorkerCore`] runs one [`Job`] at a time,
//! with the files' facts cached for [`FACTS_TTL`]. A child of [`link_worker`](super), which holds the thread
//! that drives it.

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use jetty_platform::{Desktop, DesktopApp, OnOpenerFailure, ShellEditor};
use jetty_preview::{FileFacts, FileKind, FileReader, desktop_refusal, media_desktop_refusal};

use super::jobs::{Job, Open, OpenFailure, Origin, Reply, is_web_url};
use super::{LateReplies, LoginEditor, WorkerCore};

/// How long a file's facts are reused: a file written after a check becomes a link this soon.
pub(super) const FACTS_TTL: Duration = Duration::from_secs(2);

/// How long a type's default app is reused: a changed default app is seen this soon.
pub(super) const APPS_TTL: Duration = Duration::from_secs(30);

/// Past this many cached files, expired entries are pruned on the next insert.
const FACTS_PRUNE_AT: usize = 64;

/// The most files cached, fresh or not.
pub(super) const FACTS_CAP: usize = 256;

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
            late: None,
        }
    }

    /// Answers this core's opens' failures after their start on `replies`, each followed by `wake`.
    pub(super) fn answer_late(
        &mut self,
        replies: &Sender<Reply>,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) {
        self.late = Some(LateReplies {
            replies: replies.clone(),
            wake,
        });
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

    /// Does `job` at `now`.
    pub(super) fn run(&mut self, job: Job, now: Instant) -> Reply {
        match job {
            Job::Facts {
                term,
                request,
                path,
            } => {
                let facts = self.facts_of(path, now);
                let app = facts.as_ref().and_then(|f| self.app_for(f, now));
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
                let result = self.open(&open, origin, now);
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

    /// Opens `open` on the desktop for `origin`, a file only once checked again at `now`; an opener that fails
    /// after its start is answered later ([`Self::late_failure`]). An `InTab` is only checked: the window launches
    /// it.
    fn open(&mut self, open: &Open, origin: Origin, now: Instant) -> Result<(), OpenFailure> {
        let failed = self.late_failure(open, origin);
        match open {
            Open::Url(url) if is_web_url(url) => Ok(self.desktop.open_url(url, failed)?),
            Open::Url(_) => Err(OpenFailure::Failed(
                "Jetty opens http and https addresses only".to_owned(),
            )),
            Open::Path { path, kind } => {
                self.check_again(path, *kind, now)?;
                match kind {
                    FileKind::Text => self.check_for_desktop(path, now)?,
                    FileKind::Image | FileKind::Audio | FileKind::Video => {
                        self.check_media_for_desktop(path, *kind)?;
                    }
                    FileKind::Folder | FileKind::Other => {}
                }
                Ok(self.desktop.open_path(Path::new(path), failed)?)
            }
            Open::Editor { argv, file } => {
                self.check_again(file, FileKind::Text, now)?;
                Ok(self.desktop.spawn_detached(argv, failed)?)
            }
            Open::InTab { file, .. } => Ok(self.check_again(file, FileKind::Text, now)?),
        }
    }

    /// What `open`'s opener calls if it fails after its start: a second [`Reply::Opened`], with the failure, for
    /// `origin`, then the window's wake. A window gone by then (its receiver dropped) gets neither; nothing blocks or
    /// panics. With no [`LateReplies`] the failure is only logged.
    fn late_failure(&self, open: &Open, origin: Origin) -> OnOpenerFailure {
        let Some(late) = &self.late else {
            return Box::new(|error| tracing::debug!(error, "an opener failed after it started"));
        };
        let replies = late.replies.clone();
        let wake = Arc::clone(&late.wake);
        let open = open.clone();
        Box::new(move |error| {
            let reply = Reply::Opened {
                open,
                origin,
                result: Err(OpenFailure::Failed(error)),
            };
            if replies.send(reply).is_ok() {
                wake();
            }
        })
    }

    /// Requires the text file `path` to be safe for the desktop opener: no execute bit, no `#!`,
    /// no `.desktop` name or `[Desktop Entry]` line, and an `xdg-mime` type whose default app is the
    /// default `text/plain` app (asked afresh for the file's type; `text/plain`'s is the cached one);
    /// no answer from `xdg-mime` refuses ([`desktop_refusal`]).
    fn check_for_desktop(&mut self, path: &str, now: Instant) -> Result<(), OpenFailure> {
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
        let text_app = self.default_app("text/plain", now);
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
    fn app_for(&mut self, facts: &FileFacts, now: Instant) -> Option<DesktopApp> {
        let mime = match facts.kind {
            // The editor table keys on the default text app, whatever the file's own type.
            FileKind::Text => "text/plain",
            FileKind::Image | FileKind::Audio | FileKind::Video => facts.mime.as_deref()?,
            FileKind::Folder | FileKind::Other => return None,
        };
        self.default_app(mime, now)
    }

    /// The desktop's default app for `mime`, from the cache while the answer is younger than [`APPS_TTL`] at `now`.
    fn default_app(&mut self, mime: &str, now: Instant) -> Option<DesktopApp> {
        if let Some((at, app)) = self.apps.get(mime)
            && now.saturating_duration_since(*at) < APPS_TTL
        {
            return app.clone();
        }
        let app = self.desktop.default_app(mime);
        self.apps.insert(mime.to_owned(), (now, app.clone()));
        app
    }
}
