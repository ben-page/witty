//! Starting Witty's own programs: the client's command line (each [`LaunchTarget`] as arguments, and the activation
//! token in the environment), the binary lookup, and the spawn whose child is reaped, its end reported if asked.
//! `apps/client` (New Window, a tab moved out, starting the server) and `apps/tray` (Open Overview, a notification's
//! click) both start windows through it, so the flags and the token variables exist once (#225). One client process
//! per window (ADR-0014); the token lets the new window take focus (ADR-0021).
//!
//! Each app maps its own target type onto [`LaunchTarget`]; `apps/client`'s parser matches on the flag constants
//! below, and its test round-trips every target through that parser. It uses only std and `tracing`, so it builds on
//! every platform.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::thread;

use crate::ActivationToken;

/// The client program, `witty`: one process per window.
pub const CLIENT_PROGRAM: &str = "witty";
/// The server program, `witty-server`.
pub const SERVER_PROGRAM: &str = "witty-server";
/// The keeper program, `witty-keeper` (ADR-0037): `witty-server` starts it when none runs.
pub const KEEPER_PROGRAM: &str = "witty-keeper";

/// `witty-server --take-over`: the starter of an upgrade to that server's build (ADR-0037). It prints one line and
/// exits 0 when the new server took over, [`TAKE_OVER_BUSY`] when another upgrade is in progress, and 1 when it did
/// not happen.
pub const SERVER_TAKE_OVER: &str = "--take-over";
/// The starter's exit code when another upgrade is in progress (`EX_TEMPFAIL`): ask again after it.
pub const TAKE_OVER_BUSY: u8 = 75;

/// `--attach-workspace ID`: a window on this detached workspace.
pub const FLAG_ATTACH_WORKSPACE: &str = "--attach-workspace";
/// `--new-workspace`: a window on a new workspace.
pub const FLAG_NEW_WORKSPACE: &str = "--new-workspace";
/// `--cwd-from TERMINAL` (with `--new-workspace`): the first tab starts in this terminal's folder.
pub const FLAG_CWD_FROM: &str = "--cwd-from";
/// `--profile NAME` (with `--new-workspace`): the profile the first tab runs.
pub const FLAG_PROFILE: &str = "--profile";
/// `--name NAME` (with `--new-workspace`): the name the user gave the workspace.
pub const FLAG_NAME: &str = "--name";
/// `--overview`: a window showing only the Overview.
pub const FLAG_OVERVIEW: &str = "--overview";
/// `--confirm-quit-all` (with `--overview`): the Overview opens asking to quit Witty.
pub const FLAG_CONFIRM_QUIT_ALL: &str = "--confirm-quit-all";
/// `--relaunched`: this window replaced an older build's window in an upgrade (ADR-0037). Until it first connects it
/// waits for the newer server, and never starts one. Every later build's client accepts it: an older build's window
/// writes it.
pub const FLAG_RELAUNCHED: &str = "--relaunched";
/// `--clipboard-fd N` (with `--relaunched`): descriptor `N` is the memory file holding the clipboard and primary
/// selection text the replaced window owned. Every later build's client accepts it, as [`FLAG_RELAUNCHED`].
pub const FLAG_CLIPBOARD_FD: &str = "--clipboard-fd";

/// The variables that carry the activation token to a new window: Wayland's `XDG_ACTIVATION_TOKEN` and X11's
/// `DESKTOP_STARTUP_ID`.
pub const TOKEN_VARS: [&str; 2] = ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"];

/// What a new window shows, as the client's command line says it. Ids are the wire's raw values (never 0: the
/// client refuses 0).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaunchTarget {
    /// This detached workspace ([`FLAG_ATTACH_WORKSPACE`]).
    Workspace(u64),
    /// A new workspace ([`FLAG_NEW_WORKSPACE`]).
    NewWorkspace {
        /// The terminal whose folder the first tab starts in ([`FLAG_CWD_FROM`]); `None`: the default folder.
        cwd_from: Option<u64>,
        /// The profile the first tab runs ([`FLAG_PROFILE`]); `None`: the default profile.
        profile: Option<String>,
        /// The name the user gave the workspace ([`FLAG_NAME`]); `None`: a generated name.
        name: Option<String>,
    },
    /// A window showing only the Overview ([`FLAG_OVERVIEW`]).
    Overview {
        /// Whether it opens asking to quit Witty ([`FLAG_CONFIRM_QUIT_ALL`]).
        confirm_quit_all: bool,
    },
}

/// The client's arguments for `target`.
#[must_use]
pub fn args(target: &LaunchTarget) -> Vec<String> {
    let mut args = Vec::new();
    match target {
        LaunchTarget::Workspace(id) => {
            args.extend([FLAG_ATTACH_WORKSPACE.to_owned(), id.to_string()]);
        }
        LaunchTarget::NewWorkspace {
            cwd_from,
            profile,
            name,
        } => {
            args.push(FLAG_NEW_WORKSPACE.to_owned());
            if let Some(id) = cwd_from {
                args.extend([FLAG_CWD_FROM.to_owned(), id.to_string()]);
            }
            if let Some(profile) = profile {
                args.extend([FLAG_PROFILE.to_owned(), profile.clone()]);
            }
            if let Some(name) = name {
                args.extend([FLAG_NAME.to_owned(), name.clone()]);
            }
        }
        LaunchTarget::Overview { confirm_quit_all } => {
            args.push(FLAG_OVERVIEW.to_owned());
            if *confirm_quit_all {
                args.push(FLAG_CONFIRM_QUIT_ALL.to_owned());
            }
        }
    }
    args
}

/// The command that opens a window on `target`: `exe` with [`args`], stdin closed, and `token` in both
/// [`TOKEN_VARS`] so the new window gets focus. With no token both are removed, so the child never reuses one this
/// process was started with.
#[must_use]
pub fn command(exe: &Path, target: &LaunchTarget, token: Option<&ActivationToken>) -> Command {
    let mut cmd = Command::new(exe);
    cmd.args(args(target)).stdin(Stdio::null());
    set_token(&mut cmd, token);
    cmd
}

/// The command a window replaces itself with in an upgrade (ADR-0037): the newer client `exe` with the arguments
/// the older server chose (`server_args`: the window's target, which this build does not read), then
/// [`FLAG_RELAUNCHED`] and, when the window carries text, [`FLAG_CLIPBOARD_FD`] `clipboard_fd`; stdin closed and the
/// token as [`command`] sets it.
#[must_use]
pub fn relaunch_command(
    exe: &Path,
    server_args: &[String],
    token: Option<&ActivationToken>,
    clipboard_fd: Option<i32>,
) -> Command {
    let mut cmd = Command::new(exe);
    cmd.args(server_args)
        .arg(FLAG_RELAUNCHED)
        .stdin(Stdio::null());
    if let Some(fd) = clipboard_fd {
        cmd.args([FLAG_CLIPBOARD_FD.to_owned(), fd.to_string()]);
    }
    set_token(&mut cmd, token);
    cmd
}

/// `token` in both [`TOKEN_VARS`] of `cmd`, or both removed with none.
fn set_token(cmd: &mut Command, token: Option<&ActivationToken>) {
    for var in TOKEN_VARS {
        match token {
            Some(token) => cmd.env(var, token.as_str()),
            None => cmd.env_remove(var),
        };
    }
}

/// The program `name` beside the running executable if it is there, else `name` itself, which [`Command`] looks
/// up in `PATH`. For another of Witty's programs (the client starting the server, the tray starting a window).
#[must_use]
pub fn sibling_binary(name: &str) -> PathBuf {
    sibling_in(std::env::current_exe(), name, Path::exists)
}

/// The program `name` beside the running executable, if it is there; never one from `PATH`. For a program that must
/// be this build's: the client an upgrade relaunches the windows as.
#[must_use]
pub fn sibling_present(name: &str) -> Option<PathBuf> {
    beside_in(std::env::current_exe(), name, Path::exists)
}

/// The running executable if its file still exists, else as [`sibling_binary`] finds `name`. For a program starting
/// itself again (a client opening a window): after an upgrade or a rebuild replaced the running file (Linux then
/// names it `<path> (deleted)`), the new `name` beside it is started; a newer client meets the old server through the
/// version check (ADR-0015).
#[must_use]
pub fn own_binary(name: &str) -> PathBuf {
    own_in(std::env::current_exe(), name, Path::exists)
}

/// [`sibling_present`] given the running executable (`exe`) and what `exists`.
fn beside_in(
    exe: io::Result<PathBuf>,
    name: &str,
    exists: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    exe.ok()
        .map(|p| p.with_file_name(name))
        .filter(|p| exists(p))
}

/// [`sibling_binary`] given the running executable (`exe`) and what `exists`.
fn sibling_in(exe: io::Result<PathBuf>, name: &str, exists: impl Fn(&Path) -> bool) -> PathBuf {
    beside_in(exe, name, exists).unwrap_or_else(|| PathBuf::from(name))
}

/// [`own_binary`] given the running executable (`exe`) and what `exists`.
fn own_in(exe: io::Result<PathBuf>, name: &str, exists: impl Fn(&Path) -> bool) -> PathBuf {
    match exe {
        Ok(p) if exists(&p) => p,
        other => sibling_in(other, name, exists),
    }
}

/// Spawns `cmd` on a new detached thread named `thread_name`, which then waits for the child, so it never lingers as a
/// zombie. Returns once the thread has answered the spawn; the child's exit status is not reported.
///
/// The thread starts first and spawns the child itself: a thread that cannot start leaves no child behind. A small
/// copy of the opener's handshake (`open::reaper`), which is Unix-only and reports a failed exit; this module builds
/// on every platform.
///
/// # Errors
/// The process could not be started; the thread could not be started (then no process was); or the thread ended
/// without answering ("the reaper thread stopped").
pub fn spawn_reaped(mut cmd: Command, thread_name: &str) -> io::Result<()> {
    spawn_reaped_with(move || cmd.spawn(), thread_name)
}

/// [`spawn_reaped`] for a child that `spawn` starts, on the thread, in a way of its own.
///
/// # Errors
/// As [`spawn_reaped`]; a process that could not be started is `spawn`'s error.
pub fn spawn_reaped_with(
    spawn: impl FnOnce() -> io::Result<Child> + Send + 'static,
    thread_name: &str,
) -> io::Result<()> {
    spawn_reaped_on(spawn, on_thread(thread_name), |waited| {
        if let Err(e) = waited {
            tracing::warn!(error = %e, "could not wait for a window process");
        }
    })
}

/// [`spawn_reaped`], and `ended` is called once, on the thread, with what waiting for the child gave. When the
/// function returns an error `ended` is dropped, never called.
///
/// # Errors
/// As [`spawn_reaped`].
pub fn spawn_watched(
    mut cmd: Command,
    thread_name: &str,
    ended: impl FnOnce(io::Result<ExitStatus>) + Send + 'static,
) -> io::Result<()> {
    spawn_reaped_on(move || cmd.spawn(), on_thread(thread_name), ended)
}

/// Runs a job on a new thread named `name`.
fn on_thread(name: &str) -> impl FnOnce(Box<dyn FnOnce() + Send>) -> io::Result<()> {
    let thread = thread::Builder::new().name(name.to_owned());
    |job| thread.spawn(job).map(drop)
}

/// [`spawn_watched`] for a child that `spawn` starts, its thread started by `start`, which runs the job it is given on
/// a new thread or fails.
fn spawn_reaped_on(
    spawn: impl FnOnce() -> io::Result<Child> + Send + 'static,
    start: impl FnOnce(Box<dyn FnOnce() + Send>) -> io::Result<()>,
    ended: impl FnOnce(io::Result<ExitStatus>) + Send + 'static,
) -> io::Result<()> {
    let (spawned_tx, spawned) = mpsc::sync_channel(1);
    start(Box::new(move || {
        let mut child = match spawn() {
            Ok(child) => {
                let _ = spawned_tx.send(Ok(()));
                child
            }
            Err(e) => {
                let _ = spawned_tx.send(Err(e));
                return;
            }
        };
        ended(child.wait());
    }))?;
    spawned
        .recv()
        .unwrap_or_else(|_| Err(io::Error::other("the reaper thread stopped")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args_of(cmd: &Command) -> Vec<String> {
        cmd.get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    /// The command's environment changes, sorted, as `(name, value)`; `None` removes the variable.
    fn env_changes(cmd: &Command) -> Vec<(String, Option<String>)> {
        let mut v: Vec<_> = cmd
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|v| v.to_string_lossy().into_owned()),
                )
            })
            .collect();
        v.sort();
        v
    }

    #[test]
    fn each_target_has_its_arguments() {
        assert_eq!(
            args(&LaunchTarget::Workspace(7)),
            ["--attach-workspace", "7"]
        );
        let new = |cwd_from, profile: Option<&str>, name: Option<&str>| {
            args(&LaunchTarget::NewWorkspace {
                cwd_from,
                profile: profile.map(Into::into),
                name: name.map(Into::into),
            })
        };
        assert_eq!(new(None, None, None), ["--new-workspace"]);
        assert_eq!(
            new(Some(9), Some("Claude Code here"), Some("release prep")),
            [
                "--new-workspace",
                "--cwd-from",
                "9",
                "--profile",
                "Claude Code here",
                "--name",
                "release prep"
            ]
        );
        assert_eq!(
            args(&LaunchTarget::Overview {
                confirm_quit_all: false
            }),
            ["--overview"]
        );
        assert_eq!(
            args(&LaunchTarget::Overview {
                confirm_quit_all: true
            }),
            ["--overview", "--confirm-quit-all"]
        );
    }

    #[test]
    fn command_sets_or_removes_both_token_variables() {
        let exe = Path::new("/opt/witty/witty");
        let target = LaunchTarget::Workspace(7);
        let token = ActivationToken::new("tok-1").expect("a valid token");
        let with = command(exe, &target, Some(&token));
        assert_eq!(with.get_program(), exe);
        assert_eq!(args_of(&with), args(&target));
        let set = |v: &str| Some(v.to_owned());
        assert_eq!(
            env_changes(&with),
            [
                ("DESKTOP_STARTUP_ID".to_owned(), set("tok-1")),
                ("XDG_ACTIVATION_TOKEN".to_owned(), set("tok-1")),
            ]
        );
        // No token: both are removed, so the child never reuses one this process inherited.
        let without = command(
            exe,
            &LaunchTarget::NewWorkspace {
                cwd_from: None,
                profile: None,
                name: None,
            },
            None,
        );
        assert_eq!(
            env_changes(&without),
            [
                ("DESKTOP_STARTUP_ID".to_owned(), None),
                ("XDG_ACTIVATION_TOKEN".to_owned(), None),
            ],
            "an inherited token is never passed on"
        );
        let mut names: Vec<_> = TOKEN_VARS.to_vec();
        names.sort_unstable();
        assert_eq!(names, ["DESKTOP_STARTUP_ID", "XDG_ACTIVATION_TOKEN"]);
    }

    #[test]
    fn a_relaunch_keeps_the_servers_arguments_and_adds_its_own() {
        let exe = Path::new("/opt/witty-new/witty");
        let server = ["--attach-workspace".to_owned(), "7".to_owned()];
        let token = ActivationToken::new("tok-2").expect("a valid token");
        let cmd = relaunch_command(exe, &server, Some(&token), Some(9));
        assert_eq!(cmd.get_program(), exe);
        assert_eq!(
            args_of(&cmd),
            [
                "--attach-workspace",
                "7",
                "--relaunched",
                "--clipboard-fd",
                "9"
            ]
        );
        let set = |v: &str| Some(v.to_owned());
        assert_eq!(
            env_changes(&cmd),
            [
                ("DESKTOP_STARTUP_ID".to_owned(), set("tok-2")),
                ("XDG_ACTIVATION_TOKEN".to_owned(), set("tok-2")),
            ]
        );
        let bare = relaunch_command(exe, &["--overview".to_owned()], None, None);
        assert_eq!(args_of(&bare), ["--overview", "--relaunched"]);
        assert_eq!(
            env_changes(&bare),
            [
                ("DESKTOP_STARTUP_ID".to_owned(), None),
                ("XDG_ACTIVATION_TOKEN".to_owned(), None),
            ]
        );
    }

    #[test]
    fn the_binary_lookup_survives_a_replaced_file() {
        let present = |paths: &'static [&'static str]| {
            move |p: &Path| paths.iter().any(|q| p == Path::new(q))
        };
        let exe = |p: &str| Ok(PathBuf::from(p));

        // A running binary whose file still exists is used as it is; its sibling is beside it.
        let installed = present(&["/opt/j/witty", "/opt/j/witty-server"]);
        assert_eq!(
            own_in(exe("/opt/j/witty"), "witty", installed),
            Path::new("/opt/j/witty")
        );
        assert_eq!(
            sibling_in(exe("/opt/j/witty"), "witty-server", installed),
            Path::new("/opt/j/witty-server")
        );

        // Replaced by an upgrade or a rebuild: Linux names the running file `<path> (deleted)`. The new file
        // beside it is used.
        let replaced = present(&["/opt/j/witty", "/opt/j/witty-server"]);
        assert_eq!(
            own_in(exe("/opt/j/witty (deleted)"), "witty", replaced),
            Path::new("/opt/j/witty")
        );
        assert_eq!(
            sibling_in(exe("/opt/j/witty (deleted)"), "witty-server", replaced),
            Path::new("/opt/j/witty-server")
        );

        // Only beside it, never from `PATH`.
        assert_eq!(
            beside_in(exe("/opt/j/witty-server (deleted)"), "witty", installed),
            Some(PathBuf::from("/opt/j/witty"))
        );
        assert_eq!(
            beside_in(exe("/opt/j/witty-server"), "witty", present(&[])),
            None
        );
        assert_eq!(
            beside_in(Err(io::Error::other("no /proc")), "witty", installed),
            None
        );

        // Replaced and no file beside it (removed, or a sibling never installed): the name, from `PATH`.
        let gone = present(&[]);
        assert_eq!(
            own_in(exe("/opt/j/witty (deleted)"), "witty", gone),
            Path::new("witty")
        );
        assert_eq!(
            sibling_in(exe("/opt/j/witty"), "witty-server", gone),
            Path::new("witty-server")
        );

        // The running executable cannot be read: the name, from `PATH`.
        let unreadable = || Err(io::Error::other("no /proc"));
        assert_eq!(own_in(unreadable(), "witty", installed), Path::new("witty"));
        assert_eq!(
            sibling_in(unreadable(), "witty-server", installed),
            Path::new("witty-server")
        );

        // A folder that only looks replaced: the binary in it exists, so it is used.
        let odd = present(&[
            "/home/u/x (deleted)/witty",
            "/home/u/x (deleted)/witty-server",
        ]);
        assert_eq!(
            own_in(exe("/home/u/x (deleted)/witty"), "witty", odd),
            Path::new("/home/u/x (deleted)/witty")
        );
        assert_eq!(
            sibling_in(exe("/home/u/x (deleted)/witty"), "witty-server", odd),
            Path::new("/home/u/x (deleted)/witty-server")
        );
    }

    /// This test binary, listing its tests: a program that starts and exits, on every platform.
    fn lists_its_tests() -> Command {
        let mut cmd = Command::new(std::env::current_exe().expect("the test binary"));
        cmd.args(["--list", "--format=terse"])
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        cmd
    }

    #[test]
    fn a_reaped_spawn_reports_a_program_that_cannot_start() {
        let missing = Command::new("/nonexistent/witty-launch-test");
        assert!(spawn_reaped(missing, "witty-test-reap").is_err());
        assert!(spawn_reaped(lists_its_tests(), "witty-test-reap").is_ok());
    }

    #[test]
    fn a_reaper_thread_that_cannot_start_is_an_error() {
        // The thread spawns the child, so a thread that never starts leaves no child to become a zombie.
        let no_thread = spawn_reaped_on(
            || lists_its_tests().spawn(),
            |_reap| Err(io::Error::other("no threads left")),
            |_| {},
        );
        assert_eq!(
            no_thread.map_err(|e| e.to_string()),
            Err("no threads left".to_owned())
        );
    }

    /// This test binary given an option it does not know: it starts and exits with a failure.
    fn fails_at_once() -> Command {
        let mut cmd = Command::new(std::env::current_exe().expect("the test binary"));
        cmd.arg("--no-such-option")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        cmd
    }

    const WAIT: std::time::Duration = std::time::Duration::from_secs(30);

    #[test]
    fn a_watched_spawn_reports_how_the_child_ended() {
        let (tx, rx) = mpsc::channel();
        let sender = tx.clone();
        spawn_watched(lists_its_tests(), "witty-test-watch", move |waited| {
            let _ = sender.send(waited);
        })
        .expect("the spawn");
        let waited = rx.recv_timeout(WAIT).expect("the callback ran");
        assert!(waited.expect("a wait").success());

        spawn_watched(fails_at_once(), "witty-test-watch", move |waited| {
            let _ = tx.send(waited);
        })
        .expect("the spawn");
        let waited = rx.recv_timeout(WAIT).expect("the callback ran");
        assert!(
            !waited.expect("a wait").success(),
            "a failed exit is Ok, not a success"
        );
    }

    #[test]
    fn a_watch_that_cannot_start_reports_no_end() {
        let (tx, rx) = mpsc::channel::<io::Result<ExitStatus>>();
        let no_thread = spawn_reaped_on(
            || lists_its_tests().spawn(),
            |_reap| Err(io::Error::other("no threads left")),
            move |waited| {
                let _ = tx.send(waited);
            },
        );
        assert!(no_thread.is_err());
        assert!(
            matches!(
                rx.recv_timeout(WAIT),
                Err(mpsc::RecvTimeoutError::Disconnected)
            ),
            "the callback was dropped without a call"
        );

        // A program that cannot start: its thread ran, and still no end is reported.
        let (tx, rx) = mpsc::channel::<io::Result<ExitStatus>>();
        let missing = spawn_watched(
            Command::new("/nonexistent/witty-launch-test"),
            "witty-test-watch",
            move |waited| {
                let _ = tx.send(waited);
            },
        );
        assert!(missing.is_err());
        assert!(
            matches!(
                rx.recv_timeout(WAIT),
                Err(mpsc::RecvTimeoutError::Disconnected)
            ),
            "the callback was dropped without a call"
        );
    }

    #[test]
    fn a_reaper_thread_that_ends_before_answering_is_an_error() {
        let dropped = spawn_reaped_on(
            || lists_its_tests().spawn(),
            |reap| {
                drop(reap);
                Ok(())
            },
            |_| {},
        );
        assert_eq!(
            dropped.map_err(|e| e.to_string()),
            Err("the reaper thread stopped".to_owned())
        );
    }

    #[test]
    fn the_reaper_thread_spawns_the_child() {
        // The spawn's answer comes from the thread: a program that cannot start fails only once the thread runs.
        let (ran_tx, ran) = std::sync::mpsc::channel();
        let missing = spawn_reaped_on(
            || Command::new("/nonexistent/witty-launch-test").spawn(),
            |reap| {
                thread::Builder::new()
                    .name("witty-test-reap".to_owned())
                    .spawn(move || {
                        reap();
                        let _ = ran_tx.send(thread::current().name().map(str::to_owned));
                    })
                    .map(drop)
            },
            |_| {},
        );
        assert!(missing.is_err());
        assert_eq!(
            ran.recv_timeout(std::time::Duration::from_secs(10)),
            Ok(Some("witty-test-reap".to_owned())),
            "the job ran on the started thread"
        );
    }
}
