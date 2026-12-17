//! An upgrade's relaunch (ADR-0037), both ends: a window replacing itself with the newer build's client (`exec`),
//! the clipboard and primary-selection text it owns in a memory file left open across the `exec`
//! (`--clipboard-fd N`); and the relaunched window reading that text back at start.

use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::Command;

use witty_platform::launch;
use witty_ui::{CarriedText, Relaunch};

/// The text the window this one replaced handed over in descriptor `fd` (`--clipboard-fd`); `None` without one, or
/// when it cannot be read (said in the log: the window opens all the same).
pub(crate) fn handed_text(fd: Option<i32>) -> Option<CarriedText> {
    let fd = fd?;
    match witty_platform::take_text_memfd(fd, CarriedText::MAX_BYTES) {
        Ok(bytes) => {
            let text = CarriedText::from_bytes(&bytes);
            if text.is_none() {
                tracing::warn!(
                    fd,
                    "the carried clipboard is in a format this build cannot read"
                );
            }
            text
        }
        Err(e) => {
            tracing::warn!(fd, error = %e, "could not read the carried clipboard");
            None
        }
    }
}

/// The command `relaunch` runs: its client with the older server's arguments, `--relaunched`, the text's
/// descriptor `clipboard_fd` when it carries any, and its activation token.
fn relaunch_command(relaunch: &Relaunch, clipboard_fd: Option<i32>) -> Command {
    launch::relaunch_command(
        &relaunch.exe,
        &relaunch.args,
        relaunch.activation_token.as_ref(),
        clipboard_fd,
    )
}

/// The memory file holding `carried` for the new client, or `None` when there is nothing to carry or it could not
/// be made (said in the log: the relaunch goes on without it).
fn carried_file(carried: &CarriedText) -> Option<OwnedFd> {
    if carried.is_empty() {
        return None;
    }
    witty_platform::text_memfd(&carried.to_bytes())
        .inspect_err(|e| tracing::warn!(error = %e, "the clipboard is not carried"))
        .ok()
}

/// Replaces this process with `relaunch`'s client. Returns only when the `exec` failed, with why. Runs on the window's
/// link worker, never its UI thread (ADR-0053): `exec` replaces the whole process from any thread.
pub(crate) fn relaunch(relaunch: &Relaunch) -> io::Error {
    let file = carried_file(&relaunch.carried);
    let mut cmd = relaunch_command(relaunch, file.as_ref().map(AsRawFd::as_raw_fd));
    tracing::info!(exe = %relaunch.exe.display(), args = ?relaunch.args, "relaunching as the new build");
    let e = cmd.exec();
    // Still here: the memory file closes with `file`.
    drop(file);
    e
}

#[cfg(test)]
mod tests {
    use witty_platform::ActivationToken;

    use super::*;

    fn args_of(cmd: &Command) -> Vec<String> {
        cmd.get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    fn env_of(cmd: &Command, name: &str) -> Option<String> {
        cmd.get_envs()
            .find(|(k, _)| *k == name)
            .and_then(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
    }

    #[test]
    fn relaunch_builds_the_window_command_with_token_and_clipboard_fd() {
        let relaunch = Relaunch {
            exe: "/opt/witty-new/witty".into(),
            args: vec!["--attach-workspace".into(), "5".into()],
            activation_token: Some(ActivationToken::new("tok-r").expect("a token")),
            carried: CarriedText {
                clipboard: Some("copied".into()),
                primary: None,
            },
        };
        let file = carried_file(&relaunch.carried).expect("a memory file");
        let fd = file.as_raw_fd();
        let cmd = relaunch_command(&relaunch, Some(fd));
        assert_eq!(cmd.get_program(), "/opt/witty-new/witty");
        assert_eq!(
            args_of(&cmd),
            [
                "--attach-workspace".to_owned(),
                "5".to_owned(),
                launch::FLAG_RELAUNCHED.to_owned(),
                launch::FLAG_CLIPBOARD_FD.to_owned(),
                fd.to_string(),
            ]
        );
        for var in launch::TOKEN_VARS {
            assert_eq!(env_of(&cmd, var).as_deref(), Some("tok-r"), "{var}");
        }
        // The new client parses what the old window wrote, and reads the text back from the descriptor.
        let parsed = crate::args::parse_args(args_of(&cmd).into_iter()).expect("it parses");
        let parsed_fd = parsed.relaunched.and_then(|r| r.clipboard_fd);
        assert_eq!(parsed_fd, Some(fd));
        assert_eq!(
            handed_text(parsed_fd.map(|_| file.as_raw_fd())),
            Some(relaunch.carried.clone())
        );
        // Nothing to carry: no memory file, no `--clipboard-fd`.
        let bare = Relaunch {
            carried: CarriedText::default(),
            activation_token: None,
            ..relaunch
        };
        assert!(carried_file(&bare.carried).is_none());
        assert_eq!(
            args_of(&relaunch_command(&bare, None)),
            ["--attach-workspace", "5", launch::FLAG_RELAUNCHED]
        );
    }

    #[test]
    fn unreadable_handed_text_opens_the_window_without_it() {
        assert_eq!(handed_text(None), None);
        // Not a carried text: refused, and the descriptor is left alone.
        let file = tempfile::tempfile().expect("a file");
        assert_eq!(handed_text(Some(file.as_raw_fd())), None);
        assert!(file.metadata().is_ok());
        // Another format version.
        let other =
            witty_platform::text_memfd(&[9, 0, 0, 0, 0, 0, 0, 0, 0]).expect("a memory file");
        assert_eq!(handed_text(Some(other.as_raw_fd())), None);
    }

    #[test]
    fn a_failed_exec_says_why() {
        let relaunch = Relaunch {
            exe: "/nonexistent/witty-relaunch-test".into(),
            args: vec!["--overview".into()],
            activation_token: None,
            carried: CarriedText {
                clipboard: None,
                primary: Some("selected".into()),
            },
        };
        assert_eq!(super::relaunch(&relaunch).kind(), io::ErrorKind::NotFound);
    }
}
