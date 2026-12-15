//! The tray helper's launcher: `jetty-tray`, started beside this executable unless `JETTY_TRAY` turns it off.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use jetty_protocol::{LAUNCH_TOKEN_VAR, WireToken};
use jetty_server::{HelperExit, HelperLauncher};

/// The tray helper's program name: found beside the server's executable, else on `PATH`.
const TRAY_PROGRAM: &str = "jetty-tray";

/// The tray helper's program for the server executable `exe`: its sibling, or the bare
/// name (which `Command` searches `PATH` for) when `exe` has no parent.
fn tray_program(exe: &Path) -> PathBuf {
    exe.parent()
        .map_or_else(|| PathBuf::from(TRAY_PROGRAM), |d| d.join(TRAY_PROGRAM))
}

/// Whether the tray helper starts, given `JETTY_TRAY`: unset or anything but
/// `0`, `false`, `off` or `no` (any case) leaves it on.
fn helper_enabled(value: Option<&str>) -> bool {
    !value.is_some_and(|v| {
        let v = v.trim();
        ["0", "false", "off", "no"]
            .iter()
            .any(|off| v.eq_ignore_ascii_case(off))
    })
}

/// The environment variable that names the D-Bus session bus.
const SESSION_BUS_VAR: &str = "DBUS_SESSION_BUS_ADDRESS";

/// The command that starts the tray helper `program`, with no stdin or stdout and the server's stderr.
/// `session_bus` (the latest window's) becomes its `DBUS_SESSION_BUS_ADDRESS`; with `None` it keeps the
/// server's own environment. `token`, the launch's own, becomes its [`LAUNCH_TOKEN_VAR`]: the helper sends it
/// when it attaches, so the server knows the connection is this launch's.
fn tray_command(program: PathBuf, session_bus: Option<&str>, token: &WireToken) -> Command {
    let mut command = Command::new(program);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .env(LAUNCH_TOKEN_VAR, token.as_str());
    if let Some(bus) = session_bus {
        command.env(SESSION_BUS_VAR, bus);
    }
    command
}

/// Starts `jetty-tray` from this executable's directory, with no stdin or
/// stdout and the server's stderr, and reports its end. When daemonized that
/// stderr is the log current at the launch: a rotation afterwards moves the
/// server's stderr (see [`RotatingLog`](crate::log::RotatingLog)), not the running helper's.
struct TrayLauncher;

impl HelperLauncher for TrayLauncher {
    fn launch(
        &self,
        exit: HelperExit,
        session_bus: Option<&str>,
        token: &WireToken,
    ) -> std::io::Result<()> {
        let exe = std::env::current_exe()?;
        let mut child = tray_command(tray_program(&exe), session_bus, token).spawn()?;
        // Reaped so an exited helper is not left a zombie, and its end
        // reported; never waited on by the caller. Without the thread the
        // end goes unreported and the server counts the helper as running.
        let waiter = std::thread::Builder::new()
            .name("jetty-tray-wait".into())
            .spawn(move || exit.ended(child.wait()));
        if let Err(e) = waiter {
            tracing::warn!(error = %e, "could not start the tray reaper thread");
        }
        Ok(())
    }
}

/// The launcher for `JETTY_TRAY`'s value, or none when it disables the helper.
pub(crate) fn tray_launcher(value: Option<&str>) -> Option<Arc<dyn HelperLauncher>> {
    helper_enabled(value).then(|| Arc::new(TrayLauncher) as Arc<dyn HelperLauncher>)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A launch token.
    fn token() -> WireToken {
        WireToken::try_new("0123456789abcdef0123456789abcdef").expect("a valid token")
    }

    /// The variables `command` sets, by name.
    fn envs(command: &Command) -> Vec<(String, Option<String>)> {
        let mut envs: Vec<_> = command
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|v| v.to_string_lossy().into_owned()),
                )
            })
            .collect();
        envs.sort();
        envs
    }

    #[test]
    fn the_tray_command_gets_the_session_bus_when_there_is_one() {
        let command = tray_command(
            PathBuf::from("jetty-tray"),
            Some("unix:path=/run/user/1000/bus"),
            &token(),
        );
        assert_eq!(
            envs(&command),
            [
                (
                    "DBUS_SESSION_BUS_ADDRESS".to_owned(),
                    Some("unix:path=/run/user/1000/bus".to_owned())
                ),
                (LAUNCH_TOKEN_VAR.to_owned(), Some(token().into_string())),
            ]
        );
    }

    #[test]
    fn the_tray_command_sets_only_the_launch_token_without_a_session_bus() {
        let command = tray_command(PathBuf::from("jetty-tray"), None, &token());
        assert_eq!(
            envs(&command),
            [(LAUNCH_TOKEN_VAR.to_owned(), Some(token().into_string()))],
            "nothing else set or removed"
        );
    }

    #[test]
    fn the_tray_program_is_beside_the_server_or_found_on_path() {
        assert_eq!(
            tray_program(Path::new("/usr/lib/jetty/jetty-server")),
            PathBuf::from("/usr/lib/jetty/jetty-tray")
        );
        assert_eq!(tray_program(Path::new("/")), PathBuf::from("jetty-tray"));
        assert_eq!(
            tray_program(Path::new("jetty-server")),
            PathBuf::from("jetty-tray"),
            "no separator, so the command searches PATH"
        );
    }

    #[test]
    fn jetty_tray_0_disables_the_helper() {
        assert!(helper_enabled(None));
        assert!(helper_enabled(Some("1")));
        assert!(helper_enabled(Some("")));
        assert!(!helper_enabled(Some("0")));
        assert!(!helper_enabled(Some(" 0 ")));
        assert!(!helper_enabled(Some("false")));
        assert!(!helper_enabled(Some("OFF")));
    }
}
