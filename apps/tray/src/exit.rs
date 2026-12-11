//! How the helper exits: its time to exit, and whether it ends successfully (so the server does not restart it).

use std::process::ExitCode;
use std::time::Duration;

use jetty_tray::{Ended, ReadEnd};

/// How long the helper's exit may take once the loop has ended: closing the notifications on screen and sending
/// the last messages to the server share it.
pub(crate) const EXIT_BUDGET: Duration = Duration::from_secs(2);

/// Whether the helper ends successfully. Unsuccessfully (so the server restarts it, ADR-0026) when the session
/// bus connection ended, or when the server connection ended because its reader refused a message. A server
/// that hangs up, `WindowClosed` and a goodbye are successful. `read` is only looked at when the loop ended
/// because the server connection did.
fn succeeded(ended: Ended, read: Option<ReadEnd>) -> bool {
    match ended {
        Ended::BusLost => false,
        Ended::ServerGone => read != Some(ReadEnd::Refused),
        Ended::ServerClosed | Ended::Goodbye => true,
    }
}

/// The exit code for [`succeeded`], with the reason logged when it is a failure.
pub(crate) fn exit_code(ended: Ended, read: Option<ReadEnd>) -> ExitCode {
    if succeeded(ended, read) {
        ExitCode::SUCCESS
    } else {
        tracing::warn!(
            ?ended,
            ?read,
            "exiting unsuccessfully so the server restarts the helper"
        );
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_code_follows_why_the_helper_ended() {
        let reads = [None, Some(ReadEnd::Closed), Some(ReadEnd::Refused)];
        for read in reads {
            assert!(!succeeded(Ended::BusLost, read), "bus lost, {read:?}");
            assert!(
                succeeded(Ended::ServerClosed, read),
                "WindowClosed, {read:?}"
            );
            assert!(succeeded(Ended::Goodbye, read), "goodbye, {read:?}");
        }
        assert!(succeeded(Ended::ServerGone, None));
        assert!(
            succeeded(Ended::ServerGone, Some(ReadEnd::Closed)),
            "a hang-up"
        );
        assert!(
            !succeeded(Ended::ServerGone, Some(ReadEnd::Refused)),
            "a refusal"
        );
    }
}
