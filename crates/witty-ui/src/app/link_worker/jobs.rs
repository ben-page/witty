//! What the window sends the link worker and gets back: [`Job`]s, [`Reply`]s, what a [`Job::Open`] opens
//! ([`Open`]), who asked ([`Origin`]) and why an open failed ([`OpenFailure`]). A child of
//! [`link_worker`](super), which holds the thread and its executors.

use std::io;
use std::sync::Arc;
use std::time::Instant;

use witty_platform::{DesktopApp, ShellEditor};
use witty_preview::{FileFacts, FileKind};
use witty_protocol::TerminalId;

use crate::app::{OpenWindow, SaveScreenshot, WindowLaunch, WindowTarget};
use crate::links::DesktopCheck;
use crate::upgrade::{Relaunch, RelaunchTicket, UpgradePort};

/// Why a job that needs an answer failed when no worker runs it.
const NOT_RUNNING: &str = "Witty's link worker is not running";

/// Why a job that needs an answer failed when it panicked; the start of the panic's text follows, when it has one.
/// The failure is told after the job's own words ("Could not open a new window: …").
const PANICKED: &str = "an internal error stopped it";

/// The most characters of a panic's text a failure carries; its full text is logged.
const PANIC_TEXT_MAX: usize = 120;

/// What a [`Job::Open`] opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) enum Open {
    /// An address, in the browser. Only `http://` and `https://` reach the desktop.
    Url(String),
    /// The source panel's explicit HTML action. A new file or handler invalidates the offer.
    Browser {
        path: String,
        stamp: witty_platform::FileStamp,
        handler: String,
        deadline: Instant,
    },
    /// A file or folder the link's check found to be `kind`, with the desktop's opener. The worker
    /// checks it again first: it must still be there and still be `kind`, and never `Other`.
    Path {
        /// Last instant for dispatch, including time queued on the open lane.
        deadline: Instant,
        /// The file or folder.
        path: String,
        /// What the hover's check found.
        kind: FileKind,
    },
    /// A GUI editor's `argv`, started detached, opening the text file `file` (checked again as for
    /// [`Open::Path`]).
    Editor {
        /// Last instant for dispatch, including time queued on the open lane.
        deadline: Instant,
        /// Program and arguments, `file` one of them.
        argv: Vec<String>,
        /// The text file.
        file: String,
    },
    /// A terminal editor's `argv` on the text file `file`, for a new tab in the source folder. The
    /// worker only checks `file` again (as for [`Open::Path`]); on success the window sends the
    /// `Launch`.
    InTab {
        /// Last instant for dispatch, including time queued on the open lane.
        deadline: Instant,
        /// Program and arguments, `file` one of them.
        argv: Vec<String>,
        /// The text file.
        file: String,
        /// The checked terminal or Git tab that supplied this path.
        source: crate::app::links::Source,
    },
}

impl Open {
    /// What a failure's notice names: the address or the file.
    pub(in crate::app) fn target(&self) -> &str {
        match self {
            Self::Url(url) => url,
            Self::Path { path, .. } | Self::Browser { path, .. } => path,
            Self::Editor { file, .. } | Self::InTab { file, .. } => file,
        }
    }
}

/// Why a [`Job::Open`] did not open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) enum OpenFailure {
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
            Self::NotForDesktop { .. } => f.write_str("Witty won't hand it to the desktop"),
        }
    }
}

/// Who asked to open, which says how a failure is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Origin {
    /// A Ctrl+click on a link.
    Link,
    /// Help › User Guides.
    UserGuides,
}

/// The window's upgrade port, as a [`Job::Relaunch`] carries it; two are equal when they are the same port.
#[derive(Clone)]
pub(in crate::app) struct UpgradeHandle(pub(in crate::app) Arc<dyn UpgradePort>);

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
pub(in crate::app) struct WindowOpener(pub(in crate::app) OpenWindow);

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
pub(in crate::app) struct ScreenshotSaver(pub(in crate::app) SaveScreenshot);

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
pub(in crate::app) enum Job {
    /// Check and sniff `path`, the file the server answered to request `request` in `term`, and name
    /// the app for its type. For an image, audio or video file, and for a text file when
    /// `desktop_check` is set and no editor from the login shell or the text app would open it, check whether
    /// the desktop opener may get it, as a click would. Answered once, unless a newer one comes while its file does not
    /// answer ([`HoverChecks`](super::checks::HoverChecks)).
    Facts {
        /// The terminal the link is in.
        term: TerminalId,
        /// The `LinkAt` request the link answered.
        request: u32,
        /// The file.
        path: String,
        /// The window's own setting and variables name no editor for a text file. The worker then checks it
        /// only if the login shell's editor and the default text app name none either.
        desktop_check: bool,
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
    pub(super) fn supersedes(&self, older: &Self) -> bool {
        matches!((self, older), (Self::Facts { .. }, Self::Facts { .. }))
    }

    /// Which of the worker's threads runs it.
    pub(super) fn lane(&self) -> Lane {
        match self {
            Self::Facts { .. } => Lane::Links,
            Self::Open { .. } | Self::SaveScreenshot { .. } => Lane::Open,
            Self::Launch { .. } | Self::Relaunch { .. } => Lane::Launch,
        }
    }
}

/// Which of the link worker's three threads runs a job ([`Job::lane`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Lane {
    /// `witty-links`: the hover's file checks, after the login shell's answer.
    Links,
    /// `witty-open`: the opens, with their file re-check and their desktop calls, and the screenshot save, so none
    /// waits behind a hover's file check or the login shell.
    Open,
    /// `witty-launch`: the jobs that start or become a process (a launch, a relaunch), in the order sent.
    Launch,
}

/// What the worker answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) enum Reply {
    /// The answer to [`Job::Facts`].
    Facts {
        /// The job's terminal.
        term: TerminalId,
        /// The job's request.
        request: u32,
        /// `None`: missing, unreadable, neither a regular file nor a folder, or not looked at because its path or mount
        /// hangs.
        facts: Option<FileFacts>,
        /// The desktop's app for it: the default `text/plain` app for text, the type's default
        /// app for an image, audio or video; `None` otherwise or when unknown.
        app: Option<DesktopApp>,
        /// For a text file, `$VISUAL` and `$EDITOR` as the login shell sets them, when the worker was
        /// told to ask ([`LinkWorker::spawn`](super::LinkWorker::spawn)) and the shell answered.
        editor: Option<ShellEditor>,
        /// Whether the desktop opener may get it: checked for media always, and for a text file when
        /// the job's `desktop_check` was set and the desktop, not an editor, would open it.
        desktop: DesktopCheck,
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
    pub(super) fn not_run(job: &Job) -> Option<Self> {
        Awaited::of(job).map(|awaited| awaited.failed(NOT_RUNNING.to_owned()))
    }
}

/// What a job's answer names, for a job that needs one: kept while the job runs, so a job that panics is still
/// answered.
pub(super) enum Awaited {
    /// A [`Job::Open`]'s target and origin.
    Open(Open, Origin),
    /// A [`Job::Relaunch`]'s ticket.
    Relaunch(RelaunchTicket),
    /// What a [`Job::Launch`]'s window was to show.
    Launch(WindowTarget),
    /// A [`Job::SaveScreenshot`].
    Screenshot,
}

impl Awaited {
    /// What `job`'s answer names; `None` for a job that needs no answer.
    pub(super) fn of(job: &Job) -> Option<Self> {
        match job {
            Job::Facts { .. } => None,
            Job::Open { open, origin } => Some(Self::Open(open.clone(), *origin)),
            Job::Relaunch { ticket, .. } => Some(Self::Relaunch(ticket.clone())),
            Job::Launch { launch, .. } => Some(Self::Launch(launch.target.clone())),
            Job::SaveScreenshot { .. } => Some(Self::Screenshot),
        }
    }

    /// The job's failed outcome, with `error`.
    pub(super) fn failed(self, error: String) -> Reply {
        match self {
            Self::Open(open, origin) => Reply::Opened {
                open,
                origin,
                result: Err(OpenFailure::Failed(error)),
            },
            Self::Relaunch(ticket) => Reply::RelaunchFailed { ticket, error },
            Self::Launch(shows) => Reply::Launched {
                shows,
                result: Err(error),
            },
            Self::Screenshot => Reply::ScreenshotSaved { result: Err(error) },
        }
    }
}

/// Why a job that panicked with `text` failed, for the user: [`PANICKED`], with the text's first line in brackets,
/// cut to [`PANIC_TEXT_MAX`] characters; "…" marks text left out (a cut, or more lines).
pub(super) fn panic_error(text: Option<&str>) -> String {
    let Some(text) = text else {
        return PANICKED.to_owned();
    };
    let mut lines = text.lines();
    let first = lines.next().unwrap_or_default().trim_end();
    if first.is_empty() {
        return PANICKED.to_owned();
    }
    let (kept, cut) = match first.char_indices().nth(PANIC_TEXT_MAX) {
        Some((at, _)) => (&first[..at], true),
        None => (first, false),
    };
    let more = if cut || lines.next().is_some() {
        "…"
    } else {
        ""
    };
    format!("{PANICKED} ({kept}{more})")
}

/// Whether `url` is an `http://` or `https://` address (schemes are case-insensitive).
pub(super) fn is_web_url(url: &str) -> bool {
    ["https://", "http://"].iter().any(|prefix| {
        url.get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
            && url.len() > prefix.len()
    })
}

/// Drops every job a later one in `jobs` supersedes, keeping the order of the rest.
pub(super) fn prune_superseded(jobs: &mut Vec<Job>) {
    let mut kept: Vec<Job> = Vec::with_capacity(jobs.len());
    for job in jobs.drain(..) {
        kept.retain(|older| !job.supersedes(older));
        kept.push(job);
    }
    *jobs = kept;
}
