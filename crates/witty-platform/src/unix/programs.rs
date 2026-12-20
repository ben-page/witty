//! Installed interactive shells and commands on the user's login PATH.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::{Found, FoundShell, ProgramFinder};

const SHELLS: &[(&str, &str)] = &[
    ("bash", "Bash"),
    ("zsh", "Zsh"),
    ("fish", "Fish"),
    ("nu", "Nushell"),
    ("pwsh", "PowerShell"),
    ("elvish", "Elvish"),
    ("xonsh", "Xonsh"),
    ("tcsh", "tcsh"),
    ("ksh", "ksh"),
];

const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(5);

/// A Unix program finder. Construction does no I/O. Each system scan queries the login shell anew.
pub struct UnixPrograms {
    etc_shells: PathBuf,
    extra_dirs: Vec<PathBuf>,
    login: Login,
}

enum Login {
    System,
    Fixed {
        path: Option<OsString>,
        default_shell: Option<PathBuf>,
    },
}

impl UnixPrograms {
    /// Reads `/etc/shells` and asks the login shell from the user database for its PATH.
    #[must_use]
    pub fn system() -> Self {
        Self {
            etc_shells: "/etc/shells".into(),
            extra_dirs: Vec::new(),
            login: Login::System,
        }
    }

    /// Adds directories to search for interactive shells, such as Homebrew's bin directories.
    #[must_use]
    pub fn with_extra_dirs(mut self, dirs: Vec<PathBuf>) -> Self {
        self.extra_dirs.extend(dirs);
        self
    }

    /// Scans a supplied shell list with a fixed login environment. A missing PATH represents
    /// a failed login query. No shell is run.
    #[must_use]
    pub fn at(
        etc_shells: PathBuf,
        extra_dirs: Vec<PathBuf>,
        login_path: Option<OsString>,
        default_shell: Option<PathBuf>,
    ) -> Self {
        Self {
            etc_shells,
            extra_dirs,
            login: Login::Fixed {
                path: login_path,
                default_shell,
            },
        }
    }
}

impl ProgramFinder for UnixPrograms {
    fn find(&self, commands: &[String], deadline: Instant) -> Found {
        self.find_for_shell(commands, deadline, None)
    }

    fn find_for_shell(&self, commands: &[String], deadline: Instant, shell: Option<&str>) -> Found {
        let deadline = deadline.min(Instant::now() + DISCOVERY_TIMEOUT);
        let listed = shell_list(&self.etc_shells);
        let (default_shell, path) = match &self.login {
            Login::System => {
                let shell = crate::login_shell().map(PathBuf::from);
                let path = shell.as_deref().and_then(|s| login_path(s, deadline));
                (shell, path)
            }
            Login::Fixed {
                path,
                default_shell,
            } => (default_shell.clone(), path.clone()),
        };
        let (dirs, extra_dirs) = if let Some(path) = path {
            let dirs: Vec<_> = std::env::split_paths(&path).collect();
            (dirs, self.extra_dirs.as_slice())
        } else {
            if Instant::now() >= deadline {
                tracing::warn!("login shell timed out, using only /etc/shells");
            } else {
                tracing::warn!("login shell PATH query failed, using only /etc/shells");
            }
            (Vec::new(), &[][..])
        };
        let selected = shell.map(Path::new).or(default_shell.as_deref());
        let shells = installed_shells(&listed, &dirs, extra_dirs, selected, deadline);
        let commands = commands
            .iter()
            .filter_map(|name| {
                executables_on_path(name, &dirs, deadline)
                    .next()
                    .map(|path| (name.clone(), path))
            })
            .collect();
        Found { shells, commands }
    }
}

fn shell_list(file: &Path) -> Vec<PathBuf> {
    const MAX_BYTES: usize = 1024 * 1024;
    let mut bytes = Vec::new();
    let Ok(file) = crate::open_regular(file) else {
        return Vec::new();
    };
    if file
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() > MAX_BYTES
    {
        return Vec::new();
    }
    bytes
        .split(|&b| b == b'\n')
        .filter_map(|line| line.split(|&b| b == b'#').next())
        .map(|path| PathBuf::from(OsStr::from_bytes(path.trim_ascii())))
        .filter(|path| path.is_absolute())
        .collect()
}

fn installed_shells(
    listed: &[PathBuf],
    dirs: &[PathBuf],
    extra_dirs: &[PathBuf],
    default_shell: Option<&Path>,
    deadline: Instant,
) -> Vec<FoundShell> {
    let mut seen = HashSet::new();
    if let Some(path) = default_shell
        .filter(|p| p.is_absolute())
        .and_then(|p| p.canonicalize().ok())
    {
        seen.insert(path);
    }
    let mut shells = Vec::new();
    for &(name, display) in SHELLS {
        // A bare configured name, such as "fish", has no path to canonicalize.
        if default_shell == Some(Path::new(name)) {
            continue;
        }
        let search = match name {
            "nu" | "pwsh" => dirs,
            _ => &[],
        };
        // Reject the default and aliases before choosing the first installation of each shell.
        let path = listed
            .iter()
            .filter(|p| p.file_name().is_some_and(|n| n == name) && executable_file(p))
            .cloned()
            .chain(executables_on_path(name, search, deadline))
            .chain(executables_on_path(name, extra_dirs, deadline))
            .find(|p| p.canonicalize().is_ok_and(|real| seen.insert(real)));
        if let Some(path) = path {
            shells.push(FoundShell {
                name,
                display,
                path,
            });
        }
    }
    shells
}

fn executables_on_path(
    name: &str,
    dirs: &[PathBuf],
    deadline: Instant,
) -> impl Iterator<Item = PathBuf> {
    let dirs = if name.contains('/') { &[] } else { dirs };
    dirs.iter()
        .take_while(move |_| Instant::now() < deadline)
        .filter(|p| p.is_absolute())
        .map(move |dir| dir.join(name))
        .filter(|p| executable_file(p))
}

fn executable_file(path: &Path) -> bool {
    path.is_file() && rustix::fs::access(path, rustix::fs::Access::EXEC_OK).is_ok()
}

/// Queries the interactive login shell for its PATH. Blocks until the earlier of `deadline`
/// and five seconds. Returns `None` on lookup failure, query failure or timeout.
#[must_use]
pub fn login_shell_path_until(deadline: Instant) -> Option<OsString> {
    login_path(Path::new(&crate::login_shell()?), deadline)
}

fn login_path(shell: &Path, deadline: Instant) -> Option<OsString> {
    // Fish stores PATH as a list. Join explicitly to preserve spaces inside a directory name.
    let script = if shell.file_name().is_some_and(|n| n == "fish") {
        r"printf '\n__WITTY_PATH__%s\n' (string join : -- $PATH)"
    } else {
        r#"printf '\n__WITTY_PATH__%s\n' "$PATH""#
    };
    let output = crate::open::login_shell_stdout(shell, script, DISCOVERY_TIMEOUT, Some(deadline))?;
    let path = output
        .split(|&b| b == b'\n')
        .rev()
        .find_map(|line| line.strip_prefix(b"__WITTY_PATH__"))?;
    Some(OsString::from_vec(path.to_vec()))
}

#[cfg(test)]
mod tests;
