//! An upgrade's relaunch (ADR-0037), both ends: a window replacing itself with the newer build's client (`exec`),
//! the clipboard text it set in a memory file left open across the `exec` (`--clipboard-fd N`) while the clipboard
//! still holds it; and the relaunched window reading that text back at start and putting it on the clipboard.
//!
//! Where the compositor lets a client without the focus use the clipboard ([`witty_platform::clipboard_holds`]), both
//! ends ask it: the old window may not be drawn, and the new one has no focus yet, so the toolkit answers neither.

use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::Command;

use witty_platform::{ClipboardOffer, launch};
use witty_ui::{CarriedText, Copied, Handed, Relaunch};

/// What the window this one replaced handed over in descriptor `fd` (`--clipboard-fd`), its clipboard text put on the
/// clipboard if that is empty; `None` without one, or when it cannot be read (said in the log: the window opens all
/// the same). Called at start: the clipboard is empty from the `exec` on, so the sooner the better.
pub(crate) fn handed(fd: Option<i32>) -> Option<Handed> {
    handed_text(fd).map(|text| settle(text, witty_platform::offer_if_empty))
}

/// `text` with its clipboard part offered by `offer`: dropped when something else was copied since, and left to the
/// window where nothing can be told.
fn settle(mut text: CarriedText, offer: impl FnOnce(&str) -> ClipboardOffer) -> Handed {
    let offered = text.clipboard.as_deref().map(offer);
    tracing::debug!(?offered, "the carried clipboard");
    if offered == Some(ClipboardOffer::Taken) {
        text.clipboard = None;
    }
    Handed {
        text,
        clipboard_set: offered == Some(ClipboardOffer::Made),
    }
}

/// The text the window this one replaced handed over in descriptor `fd`.
fn handed_text(fd: Option<i32>) -> Option<CarriedText> {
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

/// What is carried of the text the window `copied`: all of it while the clipboard still holds it, by `holds` where
/// that can tell, else by what the window read back.
fn carried(copied: Option<&Copied>, holds: impl FnOnce(&str) -> Option<bool>) -> CarriedText {
    CarriedText {
        clipboard: copied
            .filter(|c| holds(&c.text).unwrap_or(c.held))
            .map(|c| c.text.clone()),
        primary: None,
    }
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
    // As late as possible: another program may copy at any moment.
    let carried = carried(relaunch.copied.as_ref(), witty_platform::clipboard_holds);
    let file = carried_file(&carried);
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
            copied: None,
        };
        let text = CarriedText {
            clipboard: Some("copied".into()),
            primary: None,
        };
        let file = carried_file(&text).expect("a memory file");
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
        assert_eq!(handed_text(parsed_fd.map(|_| file.as_raw_fd())), Some(text));
        // Nothing to carry: no memory file, no `--clipboard-fd`.
        let bare = Relaunch {
            activation_token: None,
            ..relaunch
        };
        assert!(carried_file(&CarriedText::default()).is_none());
        assert_eq!(
            args_of(&relaunch_command(&bare, None)),
            ["--attach-workspace", "5", launch::FLAG_RELAUNCHED]
        );
    }

    #[test]
    fn the_clipboard_says_what_is_carried_before_the_window_does() {
        let copied = |held| Copied {
            text: "ours".into(),
            held,
        };
        let text = |t: &CarriedText| t.clipboard.clone();
        for (held, holds, want) in [
            // A window that is not drawn read nothing back.
            (false, Some(true), Some("ours")),
            // Copied elsewhere, or cleared, after the window read it back.
            (true, Some(false), None),
            // Nothing else to go by.
            (true, None, Some("ours")),
            (false, None, None),
        ] {
            let got = carried(Some(&copied(held)), |t| {
                assert_eq!(t, "ours");
                holds
            });
            assert_eq!(text(&got).as_deref(), want, "{held} {holds:?}");
        }
        assert!(carried(None, |_| Some(true)).is_empty());
    }

    #[test]
    fn handed_text_never_replaces_what_was_copied_since() {
        let text = CarriedText {
            clipboard: Some("ours".into()),
            primary: None,
        };
        let settled = |offer| settle(text.clone(), |_| offer);
        let handed = |text, clipboard_set| Handed {
            text,
            clipboard_set,
        };
        assert_eq!(settled(ClipboardOffer::Made), handed(text.clone(), true));
        assert_eq!(
            settled(ClipboardOffer::Taken),
            handed(CarriedText::default(), false)
        );
        // The window sets it itself, as on X11.
        assert_eq!(
            settled(ClipboardOffer::Unsupported),
            handed(text.clone(), false)
        );
        // Nothing carried: nothing offered.
        let none = settle(CarriedText::default(), |_| panic!("nothing to offer"));
        assert_eq!(none, Handed::default());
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
            copied: None,
        };
        assert_eq!(super::relaunch(&relaunch).kind(), io::ErrorKind::NotFound);
    }
}
