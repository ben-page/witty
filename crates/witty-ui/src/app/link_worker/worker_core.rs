//! The worker's state and its jobs' work, without the thread: [`WorkerCore`] runs one [`Job`] at a time, with the
//! files' facts cached for a moment ([`FactsCache`]). A child of [`link_worker`](super), which holds the thread that
//! drives it.

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, never};
use witty_platform::{Desktop, DesktopQueries, OnOpenerFailure, ShellEditor};
use witty_preview::{FileKind, FileReader};
use witty_protocol::TerminalId;

use super::checks::{Checked, Found, HoverChecks, LateCheck, NoAnswer};
use super::desktop_check::{METADATA_TIMEOUT, TypeApp, Unmade, goes_to_desktop};
use super::facts_cache::FactsCache;
use super::jobs::{Job, Open, OpenFailure, Origin, Reply, is_web_url};
use super::{LateReplies, LoginEditor, WorkerCore};

/// A hover that asks about a file: a [`Job::Facts`], kept while its check is overdue.
pub(super) struct Hover {
    term: TerminalId,
    request: u32,
    path: String,
    desktop_check: bool,
}

impl WorkerCore {
    /// A core that reads files directly: a call that hangs holds it.
    pub(super) fn new(
        files: Arc<dyn FileReader>,
        desktop: Arc<dyn Desktop>,
        ask_login_shell: bool,
    ) -> Self {
        Self {
            files,
            checks: None,
            clicks: None,
            queries: DesktopQueries::new(Arc::clone(&desktop)),
            wanted: None,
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

    /// This core, with its hovers' file checks run through `checks`.
    pub(super) fn with_checks(mut self, checks: HoverChecks) -> Self {
        self.checks = Some(checks);
        self
    }

    /// Where the checks' answers arrive, each for [`late_answer`](Self::late_answer); never, in a core without checks.
    pub(super) fn late_checks(&self) -> Receiver<LateCheck> {
        self.checks.as_ref().map_or_else(never, HoverChecks::late)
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
                let vars = self
                    .queries
                    .login_shell_editor(Instant::now() + Duration::from_secs(3))
                    .unwrap_or_else(|error| {
                        tracing::debug!(%error, "the login shell did not answer");
                        None
                    });
                self.login_editor = LoginEditor::Known(vars.clone());
                vars
            }
        }
    }

    /// [`answer`](Self::answer) for a job that is answered at once.
    #[cfg(test)]
    pub(super) fn run(&mut self, job: Job, now: Instant) -> Reply {
        self.answer(job, now)
            .expect("the job is answered, not left to an overdue check")
    }

    /// Does `job` at `now`. `None`: a hover whose file check is overdue, answered by
    /// [`late_answer`](Self::late_answer) unless a newer hover comes first.
    pub(super) fn answer(&mut self, job: Job, now: Instant) -> Option<Reply> {
        Some(match job {
            Job::Facts {
                term,
                request,
                path,
                desktop_check,
            } => {
                let hover = Hover {
                    term,
                    request,
                    path,
                    desktop_check,
                };
                return self.hover(hover, now);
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
        })
    }

    /// Answers `hover`, the newest one: no older one is waited for any more. `None` while its file's check is overdue;
    /// it is then the wanted one. A file whose check gives no answer is answered from what is known of it
    /// ([`unchecked_reply`](Self::unchecked_reply)), and the next hover asks again.
    fn hover(&mut self, hover: Hover, now: Instant) -> Option<Reply> {
        self.wanted = None;
        // First what has arrived: this hover's file may be in it, and a check that has answered is not overdue.
        for late in self.late_checks().try_iter() {
            self.late_answer(late, now);
        }
        match self.check(&hover.path, now) {
            Checked::Now(found) => Some(self.facts_reply(hover, found, Unmade::Make, now)),
            Checked::Not(why) => Some(self.unchecked_reply(hover, why, now)),
            Checked::Late(number) => {
                self.wanted = Some((number, hover));
                None
            }
        }
    }

    /// Takes the answer of a check that arrived at `now`. One that was used in time changes nothing. An overdue one is
    /// cached, unless it found no answer, and answers the hover that waits for it, if one still does.
    pub(super) fn late_answer(&mut self, late: LateCheck, now: Instant) -> Option<Reply> {
        let LateCheck { number, found } = late;
        let path = self.checks.as_mut()?.take_overdue(number)?;
        if let Ok(found) = &found {
            self.facts.insert_late(path, found.clone(), now);
        }
        let (_, hover) = self.wanted.take_if(|(wanted, _)| *wanted == number)?;
        Some(match found {
            Ok(found) => self.facts_reply(hover, found, Unmade::Make, now),
            Err(why) => self.unchecked_reply(hover, why, now),
        })
    }

    /// The answer to `hover`, whose check gave none because of `why`. A path that cools down is slow, not dead: without
    /// its last facts a file on a slow disk would be no link for longer and longer. So those answer, however old, and
    /// the desktop check made with them if it said the file opens. A kept refusal is `NotAsked` instead, so the
    /// click's own check decides: the slow disk may have caused it. No check is made now, as it would read the slow
    /// file. Any other file has no facts.
    fn unchecked_reply(&mut self, hover: Hover, why: NoAnswer, now: Instant) -> Reply {
        let found = match why {
            NoAnswer::Cooling => self.facts.last(&hover.path),
            NoAnswer::Refused => None,
        };
        self.facts_reply(hover, found, Unmade::Leave, now)
    }

    /// The answer to `hover`, with `found` at its file: names the file's app and the login shell's editor, and gives
    /// the desktop check; `unmade` says whether to make one when none it can use is kept.
    fn facts_reply(
        &mut self,
        hover: Hover,
        found: Option<Found>,
        unmade: Unmade,
        now: Instant,
    ) -> Reply {
        let Hover {
            term,
            request,
            path,
            desktop_check,
        } = hover;
        let editor = if found.as_ref().map(|f| f.facts.kind) == Some(FileKind::Text) {
            self.login_editor()
        } else {
            None
        };
        let deadline = Instant::now() + METADATA_TIMEOUT;
        let app = found
            .as_ref()
            .and_then(|f| self.app_for(&path, &f.facts, unmade, now, deadline));
        // The window knows no editor of its own; the login shell's and the text app's decide here.
        let desktop_check = desktop_check && goes_to_desktop(&path, app.as_ref(), editor.as_ref());
        let desktop =
            self.desktop_check(&path, found.as_ref(), desktop_check, unmade, now, deadline);
        Reply::Facts {
            term,
            request,
            facts: found.map(|f| f.facts),
            app,
            editor,
            desktop,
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
                "Witty opens http and https addresses only".to_owned(),
            )),
            Open::Browser {
                path,
                stamp,
                handler,
                deadline,
            } => {
                self.check_again(path, FileKind::Text, now, *deadline)?;
                self.check_browser(path, *stamp, handler, *deadline)?;
                in_time(*deadline)?;
                Ok(self.desktop.open_path(Path::new(path), failed)?)
            }
            Open::Path {
                path,
                kind,
                deadline,
            } => {
                let found = self.check_again(path, *kind, now, *deadline)?;
                if let Some(why) = self.refusal(path, &found, TypeApp::Fresh(*deadline), now)? {
                    tracing::debug!(?why, ?kind, "a file was not handed to the desktop");
                    return Err(OpenFailure::NotForDesktop {
                        text: *kind == FileKind::Text,
                    });
                }
                in_time(*deadline)?;
                Ok(self.desktop.open_path(Path::new(path), failed)?)
            }
            Open::Editor {
                argv,
                file,
                deadline,
            } => {
                self.check_again(file, FileKind::Text, now, *deadline)?;
                in_time(*deadline)?;
                Ok(self.desktop.spawn_detached(argv, failed)?)
            }
            Open::InTab { file, deadline, .. } => {
                self.check_again(file, FileKind::Text, now, *deadline)?;
                in_time(*deadline)?;
                Ok(())
            }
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

    /// Reads `path` afresh and requires it to still be there and still be `kind`,
    /// which is never `Other`.
    fn check_again(
        &mut self,
        path: &str,
        kind: FileKind,
        now: Instant,
        deadline: Instant,
    ) -> io::Result<Found> {
        in_time(deadline)?;
        if kind == FileKind::Other {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Witty opens text, PDFs, media and folders only",
            ));
        }
        self.facts.remove(path);
        let found = if let Some(prober) = &mut self.clicks {
            let files = Arc::clone(&self.files);
            let asked = Path::new(path).to_owned();
            prober
                .run_walk_until(path, deadline, move |walk| {
                    super::checks::look(&*files, &asked, walk)
                })
                .map_err(disk_error)?
        } else {
            self.read(path, now)
        };
        match found {
            Some(found) if found.facts.kind == kind => Ok(found),
            Some(_) => Err(io::Error::other("it changed since Witty checked it")),
            None => Err(io::Error::new(
                io::ErrorKind::NotFound,
                "it is no longer there",
            )),
        }
    }

    /// What is at `path`, from the cache while it keeps it ([`FactsCache::get`]), else through the checks; a core
    /// without them reads it directly.
    fn check(&mut self, path: &str, now: Instant) -> Checked {
        if let Some(found) = self.facts.get(path, now) {
            return Checked::Now(found.clone());
        }
        let Some(checks) = &mut self.checks else {
            return Checked::Now(self.read(path, now));
        };
        let checked = checks.check(path);
        if let Checked::Now(found) = &checked {
            self.facts.insert(path.to_owned(), found.clone(), now);
        }
        checked
    }

    /// Reads `path` on this thread, and caches what is there.
    fn read(&mut self, path: &str, now: Instant) -> Option<Found> {
        let facts = self.files.facts(Path::new(path)).unwrap_or_else(|e| {
            tracing::debug!(error = %e, "a linked file could not be checked");
            None
        });
        let found = facts.map(|facts| Found {
            facts,
            canonical: path.into(),
        });
        self.facts.insert(path.to_owned(), found.clone(), now);
        found
    }
}

/// Check at dispatch too. A worker can answer before expiry but its caller wake up later.
fn in_time(deadline: Instant) -> io::Result<()> {
    if Instant::now() >= deadline {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "the file check expired",
        ));
    }
    Ok(())
}

pub(super) fn disk_error(error: witty_platform::probe::ProbeError) -> io::Error {
    use witty_platform::probe::ProbeError;
    match error {
        ProbeError::TimedOut(_) | ProbeError::Blocked(_) | ProbeError::MountBlocked(_) => {
            io::Error::new(io::ErrorKind::TimedOut, "the disk is not answering")
        }
        ProbeError::Full(_) => {
            io::Error::new(io::ErrorKind::WouldBlock, "all file checks are busy")
        }
        other => io::Error::other(other),
    }
}
