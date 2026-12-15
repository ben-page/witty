//! [`XdgDesktop`]: the freedesktop [`Desktop`], through `xdg-open`, `xdg-mime` and the login shell.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::reaper::spawn_reaped;
use super::{Desktop, DesktopApp, ShellEditor, check_web_url, is_plain_mime};
use crate::home_dir;

/// The freedesktop implementation of [`Desktop`].
#[derive(Debug, Clone, Copy, Default)]
pub struct XdgDesktop;

impl Desktop for XdgDesktop {
    fn open_url(&self, url: &str) -> io::Result<()> {
        check_web_url(url)?;
        spawn_reaped(Command::new("xdg-open").arg(url), "open-url-reaper")
    }

    fn open_path(&self, path: &Path) -> io::Result<()> {
        // An absolute path cannot be read as an option by the opener.
        if !path.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "only an absolute path can be opened",
            ));
        }
        spawn_reaped(Command::new("xdg-open").arg(path), "open-path-reaper")
    }

    fn spawn_detached(&self, argv: &[String]) -> io::Result<()> {
        let Some((exe, rest)) = argv.split_first() else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "no program to run",
            ));
        };
        spawn_reaped(Command::new(exe).args(rest), "spawn-reaper")
    }

    fn default_app(&self, mime: &str) -> Option<DesktopApp> {
        if !is_plain_mime(mime) {
            return None;
        }
        let out = bounded_stdout(
            Command::new("xdg-mime").args(["query", "default", mime]),
            XDG_MIME_TIMEOUT,
        )?;
        let id = String::from_utf8(out).ok()?.trim().to_owned();
        if !is_desktop_id(&id) {
            return None;
        }
        let name = applications_dirs(
            std::env::var_os("XDG_DATA_HOME"),
            std::env::var_os("XDG_DATA_DIRS"),
            home_dir(),
        )
        .into_iter()
        .find_map(|dir| {
            let text = std::fs::read_to_string(dir.join(&id)).ok()?;
            desktop_entry_name(&text)
        })?;
        Some(DesktopApp { id, name })
    }

    fn login_shell_editor(&self) -> Option<ShellEditor> {
        let shell = crate::login_shell()?;
        let out = bounded_stdout(
            Command::new(shell).args(["-l", "-i", "-c", "exec env"]),
            LOGIN_SHELL_TIMEOUT,
        )?;
        Some(editor_vars(&out))
    }

    fn file_type(&self, path: &Path) -> Option<String> {
        // An absolute path cannot be read as an option by xdg-mime.
        if !path.is_absolute() {
            return None;
        }
        let out = bounded_stdout(
            Command::new("xdg-mime")
                .args(["query", "filetype"])
                .arg(path),
            XDG_MIME_TIMEOUT,
        )?;
        filetype_answer(&out)
    }
}

/// How long the login shell may take to start and print its environment: an interactive shell's startup files
/// (a framework, a prompt) can take a second or more.
const LOGIN_SHELL_TIMEOUT: Duration = Duration::from_secs(3);

/// How long an `xdg-mime` query may take before it is killed and counts as no answer: a hung one must not
/// hold up the link worker and every job behind it.
const XDG_MIME_TIMEOUT: Duration = Duration::from_secs(2);

/// `command`'s standard output when it exits successfully within `deadline`; `None` when it cannot start,
/// fails, writes more than [`BOUNDED_OUTPUT_MAX`], or is still running at the deadline.
///
/// The child runs in a process group of its own. At the deadline the whole group is killed (a helper's own
/// children with it) and the child is reaped. The output is read while the child runs and, once it has exited,
/// until the pipe closes or the deadline: a background process the child left behind that holds the pipe open
/// can't hold up the answer.
fn bounded_stdout(command: &mut Command, deadline: Duration) -> Option<Vec<u8>> {
    use std::io::Read;
    use std::os::unix::process::CommandExt;
    /// The longest wait between checks on the child.
    const POLL: Duration = Duration::from_millis(5);
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .ok()?;
    let started = Instant::now();
    let mut stdout = child.stdout.take();
    let mut out = Vec::new();
    let mut chunk = [0_u8; 4096];
    let mut exited = None;
    loop {
        if exited.is_none() {
            match child.try_wait() {
                Ok(status) => exited = status,
                Err(_) => break,
            }
        }
        let left = deadline.saturating_sub(started.elapsed());
        match (exited, &stdout) {
            // Exited and read to the end, or exited and out of time: the answer is what it wrote.
            (Some(status), None) => return status.success().then_some(out),
            (Some(status), Some(_)) if left.is_zero() => return status.success().then_some(out),
            (None, _) if left.is_zero() => break,
            _ => {}
        }
        let Some(pipe) = &mut stdout else {
            std::thread::sleep(POLL.min(left));
            continue;
        };
        match crate::wait_readable(&*pipe, Some(POLL.min(left))) {
            Ok(false) => {}
            Ok(true) => match pipe.read(&mut chunk) {
                Ok(0) | Err(_) => stdout = None,
                Ok(n) if out.len() + n > BOUNDED_OUTPUT_MAX => break,
                Ok(n) => out.extend_from_slice(&chunk[..n]),
            },
            Err(_) => stdout = None,
        }
    }
    // Still running at the deadline, too much output, or it cannot be waited on: stop the group and reap it.
    if exited.is_none() {
        crate::unix::child::kill_group(&child);
        let _ = child.kill();
        let _ = child.wait();
    }
    None
}

/// The most output [`bounded_stdout`] keeps: an `xdg-mime` answer is one short line, and `env` a few KiB.
const BOUNDED_OUTPUT_MAX: usize = 1024 * 1024;

/// `VISUAL` and `EDITOR` in `env`'s output, one `NAME=value` per line. Whatever a startup file printed comes
/// before it, so the last line for a name wins; an empty value, or one that isn't UTF-8, is none.
fn editor_vars(env: &[u8]) -> ShellEditor {
    let mut vars = ShellEditor::default();
    for line in env.split(|&b| b == b'\n') {
        let Ok(line) = std::str::from_utf8(line) else {
            continue;
        };
        let value = |v: &str| (!v.is_empty()).then(|| v.to_owned());
        if let Some(v) = line.strip_prefix("VISUAL=") {
            vars.visual = value(v);
        } else if let Some(v) = line.strip_prefix("EDITOR=") {
            vars.editor = value(v);
        }
    }
    vars
}

/// `xdg-mime query filetype`'s output as a MIME type: trimmed and lowercased, `None` unless plain.
fn filetype_answer(stdout: &[u8]) -> Option<String> {
    let answer = std::str::from_utf8(stdout)
        .ok()?
        .trim()
        .to_ascii_lowercase();
    is_plain_mime(&answer).then_some(answer)
}

/// A desktop file id is one file name: no separators, no `..`.
fn is_desktop_id(id: &str) -> bool {
    id.ends_with(".desktop")
        && !id.contains('/')
        && !id.starts_with('.')
        && id.chars().all(|c| !c.is_control())
}

/// The `applications` directories to search, in order: `$XDG_DATA_HOME` (default `~/.local/share`), then each of
/// `$XDG_DATA_DIRS` (default `/usr/local/share:/usr/share`).
fn applications_dirs(
    data_home: Option<OsString>,
    data_dirs: Option<OsString>,
    home: Option<PathBuf>,
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    match data_home.filter(|d| !d.is_empty()) {
        Some(d) => dirs.push(PathBuf::from(d)),
        None => dirs.extend(home.map(|h| h.join(".local/share"))),
    }
    let data_dirs = data_dirs
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| OsString::from("/usr/local/share:/usr/share"));
    dirs.extend(std::env::split_paths(&data_dirs));
    dirs.into_iter()
        .filter(|d| d.is_absolute())
        .map(|d| d.join("applications"))
        .collect()
}

/// The unlocalised `Name=` of the `[Desktop Entry]` group in a desktop file's text; the first one wins.
fn desktop_entry_name(text: &str) -> Option<String> {
    let mut in_entry = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
        } else if in_entry && let Some(name) = line.strip_prefix("Name=") {
            let name = name.trim();
            return (!name.is_empty()).then(|| name.to_owned());
        }
    }
    None
}

#[cfg(test)]
mod tests;
