//! The Alacritty target: the reference terminal, one process.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::process::{Children, CommandLine};
use super::{Running, SHELL, Target, TargetError};

/// Where the spike benchmarks keep their own Alacritty build, relative to the
/// repository root.
pub const BUNDLED_ALACRITTY: &str = "spike/target/bench/tools/bin/alacritty";

/// Alacritty option: a blinking cursor would change the typed region without
/// typing and fail calibration's quiet check.
const ALACRITTY_NO_BLINK: &str = "cursor.style.blinking=\"Never\"";
/// Alacritty option: start maximized.
const ALACRITTY_MAXIMIZED: &str = "window.startup_mode=\"Maximized\"";
/// Alacritty's config file: `/dev/null`, so the run uses Alacritty's defaults and
/// not the user's font or opacity, and runs are reproducible across machines.
const ALACRITTY_CONFIG_FILE: &str = "/dev/null";
/// Alacritty option: no live config reload. Its config watcher watches the
/// config file's parent directory, which for `/dev/null` is `/dev`, and wakes on
/// every event there (every open and close of `/dev/null`), so the watcher would
/// wake throughout a latency run. The `general.` key needs Alacritty 0.14 or
/// later (the bundled build is 0.17); an older one ignores it.
const ALACRITTY_NO_LIVE_RELOAD: &str = "general.live_config_reload=false";

/// True if `bin` is an existing file, or a bare name found on `PATH`.
fn program_exists(bin: &Path) -> bool {
    resolve_program(bin, std::env::var_os("PATH").as_deref()).is_some()
}

/// The file `bin` names: `bin` itself if it is a path to an existing file,
/// else the first directory in `path_var` (a `PATH` value) holding it.
fn resolve_program(bin: &Path, path_var: Option<&OsStr>) -> Option<PathBuf> {
    if bin.components().count() > 1 {
        return bin.is_file().then(|| bin.to_path_buf());
    }
    std::env::split_paths(path_var?)
        .map(|dir| dir.join(bin))
        .find(|candidate| candidate.is_file())
}

/// `bin --version`.
fn version_line(bin: &Path) -> CommandLine {
    CommandLine::new(bin, &["--version"])
}

/// The first line of a program's output, trimmed.
fn first_line(output: &[u8]) -> String {
    String::from_utf8_lossy(output)
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .to_owned()
}

/// Alacritty on its defaults ([`ALACRITTY_CONFIG_FILE`]), running [`SHELL`], cursor
/// blink off, optionally maximized.
fn alacritty_line(bin: &Path, maximized: bool) -> CommandLine {
    let mut args = vec![
        "--config-file",
        ALACRITTY_CONFIG_FILE,
        "-o",
        ALACRITTY_NO_LIVE_RELOAD,
        "-o",
        ALACRITTY_NO_BLINK,
    ];
    if maximized {
        args.extend(["-o", ALACRITTY_MAXIMIZED]);
    }
    args.push("-e");
    args.extend(SHELL);
    CommandLine::new(bin, &args)
}

/// The preset: [`BUNDLED_ALACRITTY`] under `repo_root` if that file exists, else
/// `alacritty` from `PATH`.
pub(super) fn preset(repo_root: &Path) -> Target {
    let bundled = repo_root.join(BUNDLED_ALACRITTY);
    let bin = if bundled.is_file() {
        bundled
    } else {
        PathBuf::from("alacritty")
    };
    Target::Alacritty { bin }
}

/// Checks that `bin` exists.
///
/// # Errors
/// [`TargetError::AlacrittyNotFound`] if it is neither a file nor a name on `PATH`.
pub(super) fn check(bin: &Path) -> Result<(), TargetError> {
    if program_exists(bin) {
        Ok(())
    } else {
        Err(TargetError::AlacrittyNotFound {
            bin: bin.to_path_buf(),
        })
    }
}

/// Which binary runs and its version, as `alacritty binary: <path> (<version>)`.
pub(super) fn identify(bin: &Path) -> String {
    let Some(path) = resolve_program(bin, std::env::var_os("PATH").as_deref()) else {
        return format!("alacritty binary: {} (not found)", bin.display());
    };
    let line = version_line(&path);
    let version = Command::new(&line.program)
        .args(&line.args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_or_else(
            |e| format!("version unknown: {e}"),
            |out| first_line(&out.stdout),
        );
    format!("alacritty binary: {} ({version})", path.display())
}

/// Starts Alacritty, maximized if `maximized`.
///
/// # Errors
/// A [`TargetError`] if the process will not start.
pub(super) fn spawn(bin: &Path, maximized: bool) -> Result<Running, TargetError> {
    let mut running = Running {
        children: Children::default(),
        trace: None,
    };
    running
        .children
        .start("alacritty", &alacritty_line(bin, maximized), &[], None)?;
    Ok(running)
}

#[cfg(test)]
mod tests {
    use super::super::test_support::strings;
    use super::*;

    #[test]
    fn alacritty_args_disable_blink_and_maximize() {
        let line = alacritty_line(Path::new("/bin/alacritty"), true);
        assert_eq!(
            strings(&line),
            [
                "/bin/alacritty",
                "--config-file",
                "/dev/null",
                "-o",
                "general.live_config_reload=false",
                "-o",
                "cursor.style.blinking=\"Never\"",
                "-o",
                "window.startup_mode=\"Maximized\"",
                "-e",
                "sh",
                "-c",
                "clear; exec cat > /dev/null",
            ]
        );
    }

    #[test]
    fn alacritty_no_maximize_keeps_blink_off() {
        let line = alacritty_line(Path::new("alacritty"), false);
        assert_eq!(
            strings(&line),
            [
                "alacritty",
                "--config-file",
                "/dev/null",
                "-o",
                "general.live_config_reload=false",
                "-o",
                "cursor.style.blinking=\"Never\"",
                "-e",
                "sh",
                "-c",
                "clear; exec cat > /dev/null",
            ]
        );
    }

    #[test]
    fn program_resolves_by_path_or_on_path_var() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("alacritty");
        std::fs::write(&bin, b"").unwrap();
        let path_var = std::env::join_paths([Path::new("/nonexistent"), dir.path()]).unwrap();
        // A bare name is looked up on PATH, first match wins.
        assert_eq!(
            resolve_program(Path::new("alacritty"), Some(&path_var)),
            Some(bin.clone())
        );
        assert_eq!(resolve_program(Path::new("alacritty"), None), None);
        assert_eq!(resolve_program(Path::new("nope"), Some(&path_var)), None);
        // A path is taken as is, if the file exists.
        assert_eq!(resolve_program(&bin, None), Some(bin.clone()));
        assert_eq!(resolve_program(&dir.path().join("nope"), None), None);
    }

    #[test]
    fn version_is_asked_with_dash_dash_version() {
        assert_eq!(
            strings(&version_line(Path::new("/b/alacritty"))),
            ["/b/alacritty", "--version"]
        );
    }

    #[test]
    fn version_output_is_its_first_line() {
        assert_eq!(
            first_line(b"alacritty 0.15.1 (abc)\nmore\n"),
            "alacritty 0.15.1 (abc)"
        );
        assert_eq!(first_line(b"  x 1  "), "x 1");
        assert_eq!(first_line(b""), "");
    }

    #[test]
    fn alacritty_check_reports_a_missing_binary() {
        let missing = Path::new("/nonexistent/alacritty");
        assert!(matches!(
            check(missing),
            Err(TargetError::AlacrittyNotFound { bin }) if bin == missing
        ));
        // A bare name on no PATH.
        let bare = Path::new("latency-probe-no-such-terminal");
        assert!(matches!(
            check(bare),
            Err(TargetError::AlacrittyNotFound { bin }) if bin == bare
        ));
        // An existing file passes.
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("alacritty");
        std::fs::write(&bin, b"").unwrap();
        assert!(check(&bin).is_ok());
        // A path with a folder part is never joined onto a PATH entry.
        // `check` reads the real PATH, so this goes through `resolve_program`
        // with an injected one: `sub/name` exists under `D`, which is on the
        // path, but is not a file relative to the working directory.
        let sub = dir.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(sub.join("name"), b"").unwrap();
        let path_var = std::env::join_paths([dir.path()]).unwrap();
        assert_eq!(
            resolve_program(Path::new("sub/name"), Some(&path_var)),
            None
        );
        // Positive control: the bare name is found on a PATH holding `sub`.
        let sub_var = std::env::join_paths([&sub]).unwrap();
        assert_eq!(
            resolve_program(Path::new("name"), Some(&sub_var)),
            Some(sub.join("name"))
        );
    }
}
