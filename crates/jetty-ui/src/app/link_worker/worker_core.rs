//! The worker's state and its jobs' work, without the thread: [`WorkerCore`] runs one [`Job`] at a time, with the
//! files' facts cached for a moment ([`FactsCache`]). A child of [`link_worker`](super), which holds the thread that
//! drives it.

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use crossbeam_channel::Sender;
use jetty_platform::{Desktop, OnOpenerFailure, ShellEditor};
use jetty_preview::{FileFacts, FileKind, FileReader};

use super::desktop_check::{TypeApp, goes_to_desktop};
use super::facts_cache::FactsCache;
use super::jobs::{Job, Open, OpenFailure, Origin, Reply, is_web_url};
use super::{LateReplies, LoginEditor, WorkerCore};

impl WorkerCore {
    pub(super) fn new(
        files: Arc<dyn FileReader>,
        desktop: Arc<dyn Desktop>,
        ask_login_shell: bool,
    ) -> Self {
        Self {
            files,
            desktop,
            facts: FactsCache::default(),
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

    /// `path`'s facts, from the cache while it keeps them ([`FactsCache::get`]).
    fn facts_of(&mut self, path: String, now: Instant) -> Option<FileFacts> {
        if let Some(facts) = self.facts.get(&path, now) {
            return facts.clone();
        }
        let facts = self.files.facts(Path::new(&path)).unwrap_or_else(|e| {
            tracing::debug!(error = %e, "a linked file could not be checked");
            None
        });
        self.facts.insert(path, facts.clone(), now);
        facts
    }
}
