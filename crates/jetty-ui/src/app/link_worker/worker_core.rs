//! The worker's state and its jobs' work, without the thread: [`WorkerCore`] runs one [`Job`] at a time,
//! with the files' facts and their desktop checks cached for [`FACTS_TTL`]. A hover's desktop check and a
//! click's run the same checks ([`WorkerCore::refusal`]). A child of [`link_worker`](super), which holds the
//! thread that drives it.

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use jetty_platform::{
    Desktop, DesktopApp, EditorEnv, EditorSetting, OnOpenerFailure, OpenPlan, ShellEditor,
    plan_open,
};
use jetty_preview::{
    DesktopRefusal, FileFacts, FileKind, FileReader, desktop_refusal, media_desktop_refusal,
};

use super::jobs::{Job, Open, OpenFailure, Origin, Reply, is_web_url};
use super::{LateReplies, LoginEditor, WorkerCore};
use crate::links::DesktopCheck;

/// How long a file's facts are reused: a file written after a check becomes a link this soon.
pub(super) const FACTS_TTL: Duration = Duration::from_secs(2);

/// How long a type's default app is reused: a changed default app is seen this soon.
pub(super) const APPS_TTL: Duration = Duration::from_secs(30);

/// Past this many cached files, expired entries are pruned on the next insert.
const FACTS_PRUNE_AT: usize = 64;

/// The most files cached, fresh or not.
pub(super) const FACTS_CAP: usize = 256;

/// A file's facts as the worker cached them.
pub(super) struct CachedFile {
    /// When they were read.
    at: Instant,
    /// What was found.
    facts: Option<FileFacts>,
    /// The desktop check a hover asked for, once made.
    desktop: DesktopCheck,
}

/// Where a file type's default app comes from for a desktop check.
#[derive(Clone, Copy)]
enum TypeApp {
    /// The [`APPS_TTL`] cache: a hover's check, which the click makes again.
    Cached,
    /// The desktop, asked afresh: a click's check, as a stale answer could hand the file to an app that runs it.
    Fresh,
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
                desktop_check,
            } => {
                let facts = self.facts_of(path.clone(), now);
                let app = facts.as_ref().and_then(|f| self.app_for(f, now));
                let editor = if facts.as_ref().map(|f| f.kind) == Some(FileKind::Text) {
                    self.login_editor()
                } else {
                    None
                };
                // The window knows no editor of its own; the login shell's and the text app's decide here.
                let desktop_check =
                    desktop_check && goes_to_desktop(&path, app.as_ref(), editor.as_ref());
                let desktop = self.desktop_check(&path, facts.as_ref(), desktop_check, now);
                Reply::Facts {
                    term,
                    request,
                    facts,
                    app,
                    editor,
                    desktop,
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
                if let Some(why) = self.refusal(path, *kind, TypeApp::Fresh, now)? {
                    tracing::debug!(?why, ?kind, "a file was not handed to the desktop");
                    return Err(OpenFailure::NotForDesktop {
                        text: *kind == FileKind::Text,
                    });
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

    /// Whether a hover's file `path`, found to have `facts`, may go to the desktop opener: checked for an
    /// image, audio or video file always, and for a text file when `asked` (no editor would open it). The
    /// check is cached with the facts, so a facts job within [`FACTS_TTL`] makes none; one that asks after
    /// cached facts without a check makes it then. A check that cannot run (the file's head unreadable) is
    /// `NotAsked`: the click's own check then says why.
    fn desktop_check(
        &mut self,
        path: &str,
        facts: Option<&FileFacts>,
        asked: bool,
        now: Instant,
    ) -> DesktopCheck {
        let Some(kind) = facts.map(|f| f.kind) else {
            return DesktopCheck::NotAsked;
        };
        let wanted = match kind {
            FileKind::Text => asked,
            FileKind::Image | FileKind::Audio | FileKind::Video => true,
            FileKind::Folder | FileKind::Other => false,
        };
        if !wanted {
            return DesktopCheck::NotAsked;
        }
        // `facts_of` has just cached the entry, so it is fresh.
        let cached = self.facts.get(path).map(|c| c.desktop);
        if let Some(known @ (DesktopCheck::Opens | DesktopCheck::Refused)) = cached {
            return known;
        }
        let check = match self.refusal(path, kind, TypeApp::Cached, now) {
            Ok(None) => DesktopCheck::Opens,
            Ok(Some(why)) => {
                tracing::debug!(?why, ?kind, "a hovered file is not for the desktop");
                DesktopCheck::Refused
            }
            Err(e) => {
                tracing::debug!(error = %e, "a hovered file's desktop check could not run");
                DesktopCheck::NotAsked
            }
        };
        if let Some(c) = self.facts.get_mut(path) {
            c.desktop = check;
        }
        check
    }

    /// Why the file `path`, sniffed as `kind`, may not go to the desktop opener; `None` when it may. A hover
    /// and a click both ask here, so they run the same checks; only the type's default app comes from
    /// `type_app`.
    ///
    /// - Text: no execute bit, no `#!`, no `.desktop` name or `[Desktop Entry]` line, and an `xdg-mime` type
    ///   whose default app is the default `text/plain` app (that one from the [`APPS_TTL`] cache);
    ///   [`desktop_refusal`]. A head that is gone fails: "it is no longer there".
    /// - Image, audio or video: no `.desktop` name, and an `xdg-mime` type of `kind`'s own top type, not
    ///   `image/svg+xml`; [`media_desktop_refusal`]. No execute-bit check (FAT and NTFS mark every file so).
    /// - A folder, or another file: `None` (a folder goes as it is; another file never gets here).
    ///
    /// No answer from `xdg-mime` refuses.
    fn refusal(
        &mut self,
        path: &str,
        kind: FileKind,
        type_app: TypeApp,
        now: Instant,
    ) -> Result<Option<DesktopRefusal>, OpenFailure> {
        let name = Path::new(path)
            .file_name()
            .map_or_else(Default::default, |n| n.to_string_lossy());
        match kind {
            FileKind::Text => {
                let head = self
                    .files
                    .head(Path::new(path))
                    .map_err(|e| OpenFailure::Failed(e.to_string()))?
                    .ok_or_else(|| OpenFailure::Failed("it is no longer there".to_owned()))?;
                let file_type = self.desktop.file_type(Path::new(path));
                let own_app = match (file_type.as_deref(), type_app) {
                    (None, _) => None,
                    (Some(t), TypeApp::Cached) => self.default_app(t, now),
                    (Some(t), TypeApp::Fresh) => self.desktop.default_app(t),
                };
                let text_app = self.default_app("text/plain", now);
                Ok(desktop_refusal(
                    head.mode,
                    &head.head,
                    &name,
                    file_type.as_deref(),
                    own_app.as_ref().map(|a| a.id.as_str()),
                    text_app.as_ref().map(|a| a.id.as_str()),
                ))
            }
            FileKind::Image | FileKind::Audio | FileKind::Video => {
                let file_type = self.desktop.file_type(Path::new(path));
                Ok(media_desktop_refusal(kind, &name, file_type.as_deref()))
            }
            FileKind::Folder | FileKind::Other => Ok(None),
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
        if let Some(c) = self.facts.get(&path)
            && now.saturating_duration_since(c.at) < FACTS_TTL
        {
            return c.facts.clone();
        }
        let facts = self.files.facts(Path::new(&path)).unwrap_or_else(|e| {
            tracing::debug!(error = %e, "a linked file could not be checked");
            None
        });
        if self.facts.len() >= FACTS_PRUNE_AT {
            self.facts
                .retain(|_, c| now.saturating_duration_since(c.at) < FACTS_TTL);
        }
        if self.facts.len() >= FACTS_CAP {
            // All fresh (a pointer sweeping many files within 2 s): the oldest makes room.
            let oldest = self
                .facts
                .iter()
                .min_by_key(|(_, c)| c.at)
                .map(|(path, _)| path.clone());
            if let Some(oldest) = oldest {
                self.facts.remove(&oldest);
            }
        }
        self.facts.insert(
            path,
            CachedFile {
                at: now,
                facts: facts.clone(),
                desktop: DesktopCheck::NotAsked,
            },
        );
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

/// Whether a text file `path` would go to the desktop opener, not an editor, given the login shell's
/// `editor` and the default text `app`. The window's own setting and variables have named no editor.
fn goes_to_desktop(path: &str, app: Option<&DesktopApp>, editor: Option<&ShellEditor>) -> bool {
    let env = EditorEnv {
        visual: editor.and_then(|e| e.visual.as_deref()),
        editor: editor.and_then(|e| e.editor.as_deref()),
        desktop_text_app: app.map(|a| a.id.as_str()),
    };
    matches!(
        plan_open(EditorSetting::Auto, &env, path, None, None),
        OpenPlan::Desktop
    )
}
