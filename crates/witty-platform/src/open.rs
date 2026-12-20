//! Opening things with the desktop: web addresses, files and folders through `xdg-open`, detached programs, and
//! the desktop's default app for a file type.
//!
//! Nothing here goes through a shell: every program is spawned with its arguments as separate argv elements.
//!
//! This file is the port and the checks every desktop shares. [`XdgDesktop`] (`xdg.rs`) is the freedesktop
//! implementation; `reaper.rs` spawns a program, reaps it and reports a failure soon after its start.

use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

mod queries;
pub use queries::DesktopQueries;
mod reaper;
mod xdg;

pub use xdg::XdgDesktop;
pub(crate) use xdg::login_shell_stdout;

/// Told why an opener that started then failed: a program the desktop ran for [`Desktop::open_url`],
/// [`Desktop::open_path`] or [`Desktop::spawn_detached`].
///
/// The contract every [`Desktop`] keeps: it calls the callback at most once, from any thread, and only when the
/// program started and then reported a failure (a non-zero exit, a signal) within 10 s of its start. Otherwise it
/// drops the callback uncalled. A failure known at once (the program cannot start, a refused argument, a platform
/// call's error return such as `ShellExecute`'s) is the method's `Err`, and the callback is dropped.
pub type OnOpenerFailure = Box<dyn FnOnce(String) + Send>;

/// How long after its start an opener's failure is still reported ([`OnOpenerFailure`]). `xdg-open` in generic mode
/// waits for the app it starts, so a viewer closed later with a non-zero code is no failed open (logged at `debug`).
const OPENER_FAILURE_WINDOW: Duration = Duration::from_secs(10);

/// What the UI asks of the desktop. A trait so the UI spawns no process itself and tests record calls.
pub trait Desktop: Send + Sync {
    /// Opens an `http://` or `https://` address in the desktop's browser; an opener that then fails is told to
    /// `failed` ([`OnOpenerFailure`]).
    ///
    /// # Errors
    /// `InvalidInput` for any other scheme; the spawn error if the opener cannot start.
    fn open_url(&self, url: &str, failed: OnOpenerFailure) -> io::Result<()>;

    /// Opens a file or folder with the desktop's handler for it (`xdg-open`, the path as one argument); an opener
    /// that then fails is told to `failed` ([`OnOpenerFailure`]).
    ///
    /// # Errors
    /// `InvalidInput` for a path that is not absolute; the spawn error if the opener cannot start.
    fn open_path(&self, path: &Path, failed: OnOpenerFailure) -> io::Result<()>;

    /// Spawns `argv` (program first) detached, with no shell, and reaps it on a thread; a program that then fails is
    /// told to `failed` ([`OnOpenerFailure`]).
    ///
    /// # Errors
    /// `InvalidInput` for an empty `argv` or an empty program; the spawn error if the program cannot start.
    fn spawn_detached(&self, argv: &[String], failed: OnOpenerFailure) -> io::Result<()>;

    /// The desktop's default app for `mime` (`xdg-mime query default`), with its desktop file's `Name`; `None`
    /// when there is none, the tools are missing or take over 2 s, or `mime` is not a plain `type/subtype`.
    fn default_app(&self, mime: &str) -> Option<DesktopApp>;

    /// The desktop's MIME type for the file at `path` (`xdg-mime query filetype`, the path as one argument),
    /// lowercased; `None` for a path that is not absolute, when the tools are missing, fail or take over
    /// 2 s, or when the answer is not a plain `type/subtype`.
    fn file_type(&self, path: &Path) -> Option<String>;

    /// `$VISUAL` and `$EDITOR` as the user's login shell sets them, for a window started from the desktop, whose
    /// own environment never ran the shell's startup files. The shell runs once per call as an interactive login
    /// shell (zsh reads `~/.zshrc`, fish `config.fish`, bash its profile), with no terminal, and is killed with
    /// everything it started after 3 s; `None` when there is no login shell, it fails, or it takes longer. Slow:
    /// call it off the render loop, once.
    fn login_shell_editor(&self) -> Option<ShellEditor> {
        None
    }

    /// [`Self::default_app`] for a [`DesktopQueries`] worker. Backends with helpers should apply the
    /// remaining deadline and reap before returning, keeping the slot until cleanup finishes.
    fn default_app_until(&self, mime: &str, _deadline: Instant) -> Option<DesktopApp> {
        self.default_app(mime)
    }

    /// [`Self::file_type`] on a worker, with the same contract as [`Self::default_app_until`].
    fn file_type_until(&self, path: &Path, _deadline: Instant) -> Option<String> {
        self.file_type(path)
    }

    /// [`Self::login_shell_editor`] on a worker, with the same contract as [`Self::default_app_until`].
    fn login_shell_editor_until(&self, _deadline: Instant) -> Option<ShellEditor> {
        self.login_shell_editor()
    }
}

/// `$VISUAL` and `$EDITOR` as the user's login shell sets them ([`Desktop::login_shell_editor`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShellEditor {
    /// `$VISUAL`; `None` when unset or empty.
    pub visual: Option<String>,
    /// `$EDITOR`; `None` when unset or empty.
    pub editor: Option<String>,
}

/// A desktop application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopApp {
    /// The desktop file's id, `org.kde.kate.desktop`.
    pub id: String,
    /// Its `Name`, `Kate`.
    pub name: String,
}

/// Refuses anything but an `http://` or `https://` URL with something after the scheme.
fn check_web_url(url: &str) -> io::Result<()> {
    // URI schemes are case-insensitive (RFC 3986 section 3.1).
    let rest = [("https://", 8), ("http://", 7)]
        .iter()
        .find_map(|&(prefix, n)| {
            url.get(..n)
                .filter(|head| head.eq_ignore_ascii_case(prefix))
                .map(|_| &url[n..])
        });
    match rest {
        Some(rest) if !rest.is_empty() => Ok(()),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("only http:// and https:// addresses can be opened, not {url:?}"),
        )),
    }
}

/// `type/subtype` of letters, digits and `. + -` (no leading `-`), nothing else.
fn is_plain_mime(mime: &str) -> bool {
    let part = |p: &str| {
        !p.is_empty()
            && !p.starts_with('-')
            && p.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-'))
    };
    mime.split_once('/')
        .is_some_and(|(t, s)| part(t) && part(s))
}

#[cfg(test)]
mod tests;
