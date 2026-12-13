//! The window's link worker: a thread that does what links need from the file system and the desktop,
//! so none of it runs on the UI thread. It checks and sniffs files (through a [`FileReader`], cached by
//! path for [`FACTS_TTL`]) and names the desktop's apps (through a [`Desktop`]: the default
//! `text/plain` app once, a media type's default app once per type).
//!
//! The window sends [`Job`]s and drains [`Reply`]s each frame; the thread wakes the window after each
//! reply. Every `Desktop` call the window makes goes through here: opening a link or the user guides
//! is a [`Job::Open`], and its outcome comes back as a [`Reply::Opened`]. Before a file opens the
//! worker checks it again ([`Open`]), so a file deleted or changed since its hover fails with an error
//! instead of opening; a text file reaches the desktop opener only if it is no script, `.desktop`
//! file or executable, and its type's default app is the text app ([`desktop_refusal`]). A terminal editor's tab is checked here too, and the
//! window sends its `Launch` on the reply. An upgrade's relaunch runs here as well ([`Job::Relaunch`]): its `exec`
//! ends the window, and only its failure comes back. So does a new window's process ([`Job::Launch`], through the
//! window's [`OpenWindow`]), whose outcome comes back as a [`Reply::Launched`]; only the launches still queued when
//! the window exits start on the exiting thread instead (`ClientApp::flush_launches`). The `--screenshot` image is
//! saved here too ([`Job::SaveScreenshot`], through the window's [`SaveScreenshot`]: a file and a PNG encode), and its
//! outcome comes back as a [`Reply::ScreenshotSaved`], on which the window closes.
//!
//! A worker hands each job to an [`Executor`]: in production a thread, and in tests one that runs
//! the job when it is sent (see [`inline`](LinkWorker::inline)), so its reply waits in the channel
//! and a test drains it deterministically. An executor that gives a job back, or none at all,
//! turns the worker off.

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, unbounded};
use jetty_platform::{Desktop, DesktopApp, ShellEditor};
use jetty_preview::{FileFacts, FileKind, FileReader, desktop_refusal, media_desktop_refusal};
use jetty_protocol::TerminalId;

use super::{OpenWindow, SaveScreenshot, WindowLaunch, WindowTarget};
use crate::upgrade::{Relaunch, RelaunchTicket, UpgradePort};

/// How long a file's facts are reused: a file written after a check becomes a link this soon.
pub(super) const FACTS_TTL: Duration = Duration::from_secs(2);

/// Past this many cached files, expired entries are pruned on the next insert.
const FACTS_PRUNE_AT: usize = 64;

/// The most files cached, fresh or not.
const FACTS_CAP: usize = 256;

/// Why a job that needs an answer failed when no worker runs it.
const NOT_RUNNING: &str = "Jetty's link worker is not running";

/// What a [`Job::Open`] opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Open {
    /// An address, in the browser. Only `http://` and `https://` reach the desktop.
    Url(String),
    /// A file or folder the link's check found to be `kind`, with the desktop's opener. The worker
    /// checks it again first: it must still be there and still be `kind`, and never `Other`.
    Path {
        /// The file or folder.
        path: String,
        /// What the hover's check found.
        kind: FileKind,
    },
    /// A GUI editor's `argv`, started detached, opening the text file `file` (checked again as for
    /// [`Open::Path`]).
    Editor {
        /// Program and arguments, `file` one of them.
        argv: Vec<String>,
        /// The text file.
        file: String,
    },
    /// A terminal editor's `argv` on the text file `file`, for a new tab in `term`'s folder. The
    /// worker only checks `file` again (as for [`Open::Path`]); on success the window sends the
    /// `Launch`.
    InTab {
        /// Program and arguments, `file` one of them.
        argv: Vec<String>,
        /// The text file.
        file: String,
        /// The clicked terminal, whose folder the tab starts in.
        term: TerminalId,
    },
}

impl Open {
    /// What a failure's notice names: the address or the file.
    pub(super) fn target(&self) -> &str {
        match self {
            Self::Url(url) => url,
            Self::Path { path, .. } => path,
            Self::Editor { file, .. } | Self::InTab { file, .. } => file,
        }
    }
}

/// Why a [`Job::Open`] did not open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum OpenFailure {
    /// It failed; the error's text.
    Failed(String),
    /// A file the desktop opener could run (a script, a `.desktop` file, an executable): never handed
    /// to it. `text`: a text file, which an editor may open instead.
    NotForDesktop {
        /// It is a text file.
        text: bool,
    },
}

impl From<io::Error> for OpenFailure {
    fn from(e: io::Error) -> Self {
        Self::Failed(e.to_string())
    }
}

impl std::fmt::Display for OpenFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Failed(e) => f.write_str(e),
            Self::NotForDesktop { .. } => f.write_str("Jetty won't hand it to the desktop"),
        }
    }
}

/// Who asked to open, which says how a failure is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Origin {
    /// A Ctrl+click on a link.
    Link,
    /// Help › User Guides.
    UserGuides,
}

/// The window's upgrade port, as a [`Job::Relaunch`] carries it; two are equal when they are the same port.
#[derive(Clone)]
pub(super) struct UpgradeHandle(pub(super) Arc<dyn UpgradePort>);

impl std::fmt::Debug for UpgradeHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("UpgradeHandle")
    }
}

impl PartialEq for UpgradeHandle {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for UpgradeHandle {}

/// The window's [`OpenWindow`], as a [`Job::Launch`] carries it; two are equal when they are the same port.
#[derive(Clone)]
pub(super) struct WindowOpener(pub(super) OpenWindow);

impl std::fmt::Debug for WindowOpener {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WindowOpener")
    }
}

impl PartialEq for WindowOpener {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for WindowOpener {}

/// The window's [`SaveScreenshot`], as a [`Job::SaveScreenshot`] carries it; two are equal when they are the same
/// port.
#[derive(Clone)]
pub(super) struct ScreenshotSaver(pub(super) SaveScreenshot);

impl std::fmt::Debug for ScreenshotSaver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ScreenshotSaver")
    }
}

impl PartialEq for ScreenshotSaver {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for ScreenshotSaver {}

/// Work for the worker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Job {
    /// Check and sniff `path`, the file the server answered to request `request` in `term`, and name
    /// the app for its type.
    Facts {
        /// The terminal the link is in.
        term: TerminalId,
        /// The `LinkAt` request the link answered.
        request: u32,
        /// The file.
        path: String,
    },
    /// Open `open` on the desktop, for `origin`.
    Open {
        /// What to open.
        open: Open,
        /// Who asked.
        origin: Origin,
    },
    /// Replace this process with `relaunch`'s client through `port` ([`UpgradePort::relaunch`]: it writes the
    /// carried text's memory file and `exec`s), unless the window gave `ticket` up. Done, it never returns; only a
    /// failure is answered.
    Relaunch {
        /// The window's upgrade port.
        port: UpgradeHandle,
        /// Where the window goes, with its token and text (boxed: the largest job by far).
        relaunch: Box<Relaunch>,
        /// The window's hold on it.
        ticket: RelaunchTicket,
    },
    /// Start a new client process for `launch` through `open` ([`OpenWindow`]: it checks the binary and
    /// `fork`s and `exec`s). Its outcome is answered.
    Launch {
        /// The window's port.
        open: WindowOpener,
        /// What the new window shows, with its token.
        launch: WindowLaunch,
    },
    /// Write the `--screenshot` image through `save` ([`SaveScreenshot`]: it creates the file and encodes the PNG).
    /// Its outcome is answered.
    SaveScreenshot {
        /// The window's port.
        save: ScreenshotSaver,
        /// The picture egui took.
        image: Arc<egui::ColorImage>,
    },
}

impl Job {
    /// Whether a newer `self` makes `older` pointless: only the newest file check matters, as the
    /// window wants the file under the pointer now.
    fn supersedes(&self, older: &Self) -> bool {
        matches!((self, older), (Self::Facts { .. }, Self::Facts { .. }))
    }
}

/// What the worker answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Reply {
    /// The answer to [`Job::Facts`].
    Facts {
        /// The job's terminal.
        term: TerminalId,
        /// The job's request.
        request: u32,
        /// `None`: missing, unreadable, or neither a regular file nor a folder.
        facts: Option<FileFacts>,
        /// The desktop's app for it: the default `text/plain` app for text, the type's default
        /// app for an image, audio or video; `None` otherwise or when unknown.
        app: Option<DesktopApp>,
        /// For a text file, `$VISUAL` and `$EDITOR` as the login shell sets them, when the worker was
        /// told to ask ([`LinkWorker::spawn`]) and the shell answered.
        editor: Option<ShellEditor>,
    },
    /// The outcome of [`Job::Open`].
    Opened {
        /// The job's target.
        open: Open,
        /// The job's origin.
        origin: Origin,
        /// Why it did not open, when it did not.
        result: Result<(), OpenFailure>,
    },
    /// A [`Job::Relaunch`] failed, or did not run.
    RelaunchFailed {
        /// The job's ticket.
        ticket: RelaunchTicket,
        /// Why.
        error: String,
    },
    /// The outcome of [`Job::Launch`].
    Launched {
        /// What the new window was to show.
        shows: WindowTarget,
        /// Why it did not start, when it did not.
        result: Result<(), String>,
    },
    /// The outcome of [`Job::SaveScreenshot`].
    ScreenshotSaved {
        /// Why it was not saved, when it was not.
        result: Result<(), String>,
    },
}

impl Reply {
    /// The failed outcome of `job` when no worker runs it; `None` for a job that needs no answer.
    fn not_run(job: Job) -> Option<Self> {
        match job {
            Job::Facts { .. } => None,
            Job::Open { open, origin } => Some(Self::Opened {
                open,
                origin,
                result: Err(OpenFailure::Failed(NOT_RUNNING.to_owned())),
            }),
            Job::Relaunch { ticket, .. } => Some(Self::RelaunchFailed {
                ticket,
                error: NOT_RUNNING.to_owned(),
            }),
            Job::Launch { launch, .. } => Some(Self::Launched {
                shows: launch.target,
                result: Err(NOT_RUNNING.to_owned()),
            }),
            Job::SaveScreenshot { .. } => Some(Self::ScreenshotSaved {
                result: Err(NOT_RUNNING.to_owned()),
            }),
        }
    }
}

/// Whether `url` is an `http://` or `https://` address (schemes are case-insensitive).
fn is_web_url(url: &str) -> bool {
    ["https://", "http://"].iter().any(|prefix| {
        url.get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
            && url.len() > prefix.len()
    })
}

/// Drops every job a later one in `jobs` supersedes, keeping the order of the rest.
fn prune_superseded(jobs: &mut Vec<Job>) {
    let mut kept: Vec<Job> = Vec::with_capacity(jobs.len());
    for job in jobs.drain(..) {
        kept.retain(|older| !job.supersedes(older));
        kept.push(job);
    }
    *jobs = kept;
}

/// The worker's state and its jobs' work, without the thread.
struct WorkerCore {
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
    fn new(files: Arc<dyn FileReader>, desktop: Arc<dyn Desktop>, ask_login_shell: bool) -> Self {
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
    fn login_editor(&mut self) -> Option<ShellEditor> {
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
    fn run(&mut self, job: Job, now: Instant) -> Reply {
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

/// Runs the worker's jobs: a thread in production, the caller's thread in tests.
pub(super) trait Executor {
    /// Takes `job`; its reply goes to the window's channel. `Err` gives the job back: the executor
    /// can run no more.
    fn run(&mut self, job: Job) -> Result<(), Job>;
}

/// Sends jobs to the worker thread.
struct ThreadExecutor(Sender<Job>);

impl Executor for ThreadExecutor {
    fn run(&mut self, job: Job) -> Result<(), Job> {
        self.0
            .send(job)
            .map_err(crossbeam_channel::SendError::into_inner)
    }
}

/// Runs each job when it is sent, on the caller's thread (tests only).
#[cfg(test)]
struct InlineExecutor {
    core: WorkerCore,
    replies: Sender<Reply>,
}

#[cfg(test)]
impl Executor for InlineExecutor {
    fn run(&mut self, job: Job) -> Result<(), Job> {
        let _ = self.replies.send(self.core.run(job, Instant::now()));
        Ok(())
    }
}

/// A held worker's state: its jobs wait until a test runs them (tests only).
#[cfg(test)]
struct Held {
    core: WorkerCore,
    replies: Sender<Reply>,
    jobs: std::collections::VecDeque<Job>,
}

/// The jobs of a [`LinkWorker::held`] worker, run when the test says (tests only): a worker that is busy, or stuck.
#[cfg(test)]
#[derive(Clone)]
pub(super) struct HeldJobs(Arc<std::sync::Mutex<Held>>);

#[cfg(test)]
impl HeldJobs {
    /// Runs the oldest job waiting, as the worker would now; whether one waited.
    pub(super) fn run_next(&self) -> bool {
        let Ok(mut held) = self.0.lock() else {
            return false;
        };
        let Some(job) = held.jobs.pop_front() else {
            return false;
        };
        let reply = held.core.run(job, Instant::now());
        let _ = held.replies.send(reply);
        true
    }
}

#[cfg(test)]
impl Executor for HeldJobs {
    fn run(&mut self, job: Job) -> Result<(), Job> {
        match self.0.lock() {
            Ok(mut held) => {
                held.jobs.push_back(job);
                Ok(())
            }
            Err(_) => Err(job),
        }
    }
}

/// The window's handle on the worker; see the module docs.
pub(super) struct LinkWorker {
    /// `None`: no worker runs (it did not start, or stopped): jobs are dropped (file links never hover).
    executor: Option<Box<dyn Executor>>,
    replies: Receiver<Reply>,
    /// Answers a job no worker runs (an open's, a relaunch's, a launch's or a screenshot save's failure), so the window
    /// still hears of it.
    not_run: Sender<Reply>,
}

impl LinkWorker {
    /// A worker whose jobs run on what `start` builds, given the sender its replies go to. `start`
    /// returns `None` when nothing could start: the worker is off.
    pub(super) fn new(start: impl FnOnce(Sender<Reply>) -> Option<Box<dyn Executor>>) -> Self {
        let (not_run, replies) = unbounded();
        Self {
            executor: start(not_run.clone()),
            replies,
            not_run,
        }
    }

    /// Starts the worker thread; `wake` runs after each reply (a repaint request). If the thread
    /// cannot start, the worker is off (logged): file links never hover, and opens, relaunches, launches and screenshot
    /// saves fail.
    ///
    /// With `ask_login_shell` (the window's own environment has neither `$VISUAL` nor `$EDITOR`),
    /// the thread first asks the login shell for them ([`Desktop::login_shell_editor`]), and text
    /// files' facts carry the answer.
    pub(super) fn spawn(
        files: Arc<dyn FileReader>,
        desktop: Arc<dyn Desktop>,
        ask_login_shell: bool,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        Self::new(move |replies_tx| {
            let (jobs_tx, jobs_rx) = unbounded::<Job>();
            let mut core = WorkerCore::new(files, desktop, ask_login_shell);
            let spawned = std::thread::Builder::new()
                .name("jetty-links".into())
                .spawn(move || {
                    // Before any job: the shell is slow to start, and no one points at a link this early.
                    core.login_editor();
                    let mut batch = Vec::new();
                    // Ends when the window drops its sender.
                    while let Ok(first) = jobs_rx.recv() {
                        batch.push(first);
                        batch.extend(jobs_rx.try_iter());
                        prune_superseded(&mut batch);
                        for job in batch.drain(..) {
                            if replies_tx.send(core.run(job, Instant::now())).is_err() {
                                return;
                            }
                            wake();
                        }
                    }
                });
            match spawned {
                Ok(_) => Some(Box::new(ThreadExecutor(jobs_tx)) as Box<dyn Executor>),
                Err(e) => {
                    tracing::warn!(error = %e, "the link worker did not start; file links will not show");
                    None
                }
            }
        })
    }

    /// A worker that runs each job when it is sent, on the caller's thread (tests only).
    #[cfg(test)]
    pub(super) fn inline(files: Arc<dyn FileReader>, desktop: Arc<dyn Desktop>) -> Self {
        Self::inline_with(files, desktop, false)
    }

    /// An [`inline`](Self::inline) worker that asks the login shell for an editor (tests only).
    #[cfg(test)]
    pub(super) fn inline_asking_login_shell(
        files: Arc<dyn FileReader>,
        desktop: Arc<dyn Desktop>,
    ) -> Self {
        Self::inline_with(files, desktop, true)
    }

    #[cfg(test)]
    fn inline_with(
        files: Arc<dyn FileReader>,
        desktop: Arc<dyn Desktop>,
        ask_login_shell: bool,
    ) -> Self {
        Self::new(|replies| {
            Some(Box::new(InlineExecutor {
                core: WorkerCore::new(files, desktop, ask_login_shell),
                replies,
            }))
        })
    }

    /// A worker whose jobs wait until the test runs them through the returned [`HeldJobs`] (tests only).
    #[cfg(test)]
    pub(super) fn held(files: Arc<dyn FileReader>, desktop: Arc<dyn Desktop>) -> (Self, HeldJobs) {
        let mut jobs = None;
        let worker = Self::new(|replies| {
            let held = HeldJobs(Arc::new(std::sync::Mutex::new(Held {
                core: WorkerCore::new(files, desktop, false),
                replies,
                jobs: std::collections::VecDeque::new(),
            })));
            jobs = Some(held.clone());
            Some(Box::new(held) as Box<dyn Executor>)
        });
        let Some(jobs) = jobs else {
            unreachable!("`new` runs its start at once");
        };
        (worker, jobs)
    }

    /// Hands `job` to the worker; its reply comes from [`try_recv`](Self::try_recv). With no worker
    /// running, an open, a relaunch, a launch or a screenshot save fails at once (its reply says so)
    /// and a file check is dropped.
    pub(super) fn send(&mut self, job: Job) {
        let unsent = match self.executor.as_mut() {
            Some(executor) => executor.run(job).err().inspect(|_| {
                tracing::warn!("the link worker stopped; file links will not show");
                self.executor = None;
            }),
            None => Some(job),
        };
        if let Some(reply) = unsent.and_then(Reply::not_run) {
            let _ = self.not_run.send(reply);
        }
    }

    /// The next reply that arrived, if any.
    pub(super) fn try_recv(&self) -> Option<Reply> {
        self.replies.try_recv().ok()
    }

    /// The next reply, waiting at most `timeout` for one (only the window's exit waits).
    pub(super) fn recv_timeout(&self, timeout: Duration) -> Option<Reply> {
        self.replies.recv_timeout(timeout).ok()
    }
}

#[cfg(test)]
mod tests;
