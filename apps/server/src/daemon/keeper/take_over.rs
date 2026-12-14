//! The upgrade's starter (`jetty-server --take-over`): asks the keeper to start this build as an upgrade's newer
//! server and waits, bounded, for the keeper to say how the upgrade ended ([`TookOver`]).

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::Context;
use jetty_platform::launch;
use jetty_protocol::keeper::{FromKeeper, KEEPER_MAX_PACKET, ToKeeper};

use super::{Waited, ensure_keeper, recv_by, send};
use crate::daemon::{ServerExit, take_over_args};

/// The starter's exit code when another upgrade is in progress (`EX_TEMPFAIL`): the window asks again after it.
pub(crate) const EXIT_BUSY: u8 = launch::TAKE_OVER_BUSY;
/// How long the starter waits for the upgrade it asked for to end, once the keeper started the newer server. The
/// servers bound every step themselves (the state part and `Released` 10 s each, the terminals from the keeper 2 s,
/// the older server's exit 5 s and its locks 10 s): this only keeps the starter from waiting forever on a keeper
/// that never answers.
const TAKE_OVER_WAIT: Duration = Duration::from_secs(60);

/// How an upgrade a starter asked for ended (`jetty-server --take-over`).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum TookOver {
    /// The newer build's server took over; the keeper's line saying so.
    Done(String),
    /// Another upgrade is in progress: ask again after it.
    Busy,
    /// It did not happen, and why. A server may run all the same: the older one, which serves on, or the newer
    /// one, when there was none to take over from.
    Failed(String),
}

impl TookOver {
    /// The starter's exit code: 0, [`EXIT_BUSY`], or 1.
    pub(crate) fn exit_code(&self) -> u8 {
        match self {
            Self::Done(_) => 0,
            Self::Busy => EXIT_BUSY,
            Self::Failed(_) => 1,
        }
    }

    /// The one line the starter prints on stdout.
    pub(crate) fn line(&self) -> String {
        match self {
            Self::Done(text) | Self::Failed(text) => text.clone(),
            Self::Busy => "an upgrade is already in progress".to_owned(),
        }
    }
}

/// Asks the keeper (started first if none runs) to start this executable as an upgrade's newer server
/// ([`take_over_args`], with this process's whole environment and `log`), then waits, up to [`TAKE_OVER_WAIT`], for
/// the upgrade to end ([`wait_took_over`]).
pub(crate) fn take_over(runtime: &Path, state: &Path, log: &Path) -> TookOver {
    // The windows relaunch as the client beside the new server (`upgrade::new_client`): without it nothing is asked.
    if let Err(line) = crate::upgrade::new_client() {
        return TookOver::Failed(line);
    }
    let deadline = Instant::now() + crate::daemon::DAEMON_WAIT;
    let started = std::env::current_exe()
        .context("locate own executable")
        .and_then(|exe| {
            let keeper = ensure_keeper(runtime, state, deadline)?;
            let start = ToKeeper::StartServer {
                exe: exe.into_os_string().into_vec(),
                args: take_over_args(log)
                    .into_iter()
                    .map(OsString::into_vec)
                    .collect(),
                env: std::env::vars_os()
                    .map(|(name, value)| (name.into_vec(), value.into_vec()))
                    .collect(),
                log: log.as_os_str().to_owned().into_vec(),
            };
            send(&keeper, &start).context("ask the keeper to start the new server")?;
            Ok(keeper)
        });
    let keeper = match started {
        Ok(keeper) => keeper,
        Err(e) => return TookOver::Failed(format!("{e:#}")),
    };
    let mut buf = vec![0u8; KEEPER_MAX_PACKET];
    match recv_by(&keeper, &mut buf, deadline) {
        Ok(Waited::Msg(FromKeeper::Started { .. })) => {}
        Ok(Waited::Msg(FromKeeper::StartFailed { text })) => {
            return TookOver::Failed(format!("the keeper did not start the new server: {text}"));
        }
        Ok(Waited::Msg(other)) => {
            return TookOver::Failed(format!(
                "the keeper answered the start with {}",
                other.name()
            ));
        }
        Ok(Waited::Closed) => {
            return TookOver::Failed("the keeper closed the connection".to_owned());
        }
        Ok(Waited::Out) => {
            return TookOver::Failed("the keeper did not answer the start".to_owned());
        }
        Err(e) => return TookOver::Failed(format!("{e:#}")),
    }
    let deadline = Instant::now() + TAKE_OVER_WAIT;
    wait_took_over(|| recv_by(&keeper, &mut buf, deadline))
}

/// What the keeper's messages to the starter of an upgrade, read by `next`, come to: its `TakeOverDone` either way,
/// or `Busy`; the new server exiting before either (`ServerExited`, which the keeper sends before its
/// `TakeOverDone`) is a failure, and so are the keeper closing and the wait running out. Anything else is looked
/// past.
fn wait_took_over(mut next: impl FnMut() -> anyhow::Result<Waited>) -> TookOver {
    loop {
        return match next() {
            Ok(Waited::Msg(FromKeeper::TakeOverDone { ok: true, text })) => TookOver::Done(text),
            Ok(Waited::Msg(FromKeeper::TakeOverDone { ok: false, text })) => TookOver::Failed(text),
            Ok(Waited::Msg(FromKeeper::Busy)) => TookOver::Busy,
            Ok(Waited::Msg(FromKeeper::ServerExited { code })) => TookOver::Failed(format!(
                "the new server exited before it took over ({})",
                ServerExit { code }
            )),
            Ok(Waited::Msg(_)) => continue,
            Ok(Waited::Closed) => TookOver::Failed("the keeper closed the connection".to_owned()),
            Ok(Waited::Out) => {
                TookOver::Failed(format!("the upgrade did not end within {TAKE_OVER_WAIT:?}"))
            }
            Err(e) => TookOver::Failed(format!("{e:#}")),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the starter makes of the keeper's messages after `Started`, given in order.
    fn outcome(said: Vec<Waited>) -> TookOver {
        let mut said = said.into_iter();
        wait_took_over(|| Ok(said.next().unwrap_or(Waited::Out)))
    }

    /// The starter's outcome: the keeper's `TakeOverDone` either way, `Busy`, and the new server exiting before a
    /// success (the keeper says so before its `TakeOverDone`) are each told apart; anything else is looked past.
    #[test]
    fn the_starter_tells_each_end_of_an_upgrade_apart() {
        let done = |ok, text: &str| {
            Waited::Msg(FromKeeper::TakeOverDone {
                ok,
                text: text.into(),
            })
        };
        assert_eq!(
            outcome(vec![
                Waited::Msg(FromKeeper::ServersDone),
                done(true, "took over 3 terminals")
            ]),
            TookOver::Done("took over 3 terminals".into())
        );
        assert_eq!(outcome(vec![Waited::Msg(FromKeeper::Busy)]), TookOver::Busy);
        assert_eq!(
            outcome(vec![done(false, "no running server")]),
            TookOver::Failed("no running server".into())
        );
        let exited = outcome(vec![
            Waited::Msg(FromKeeper::ServerExited { code: Some(1) }),
            done(true, "too late"),
        ]);
        assert!(
            matches!(&exited, TookOver::Failed(why) if why.contains("exit status: 1")),
            "{exited:?}"
        );
        assert!(matches!(outcome(vec![Waited::Closed]), TookOver::Failed(_)));
        assert!(matches!(outcome(vec![]), TookOver::Failed(_)));
        // Each its own exit code, for the window that runs the starter.
        let codes = [
            TookOver::Done(String::new()).exit_code(),
            TookOver::Busy.exit_code(),
            TookOver::Failed(String::new()).exit_code(),
        ];
        assert_eq!(codes, [0, EXIT_BUSY, 1]);
    }
}
