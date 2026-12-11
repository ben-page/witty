//! The termination signals: the first quits gracefully, a later one exits at once or is ignored.

use anyhow::Context;

/// A termination signal the server handles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sig {
    Int,
    Term,
    Hup,
}

/// What the signals thread does with one signal.
#[derive(Debug, PartialEq, Eq)]
enum SigAction {
    /// Start the graceful quit.
    Quit,
    /// Exit the process at once with this code.
    Exit(u8),
    /// Do nothing.
    Ignore,
}

/// The first signal of any kind quits gracefully; afterwards SIGINT exits
/// with 130 and SIGTERM with 143; SIGHUP is ignored.
fn on_signal(seen_before: bool, sig: Sig) -> SigAction {
    match (seen_before, sig) {
        (false, _) => SigAction::Quit,
        (true, Sig::Int) => SigAction::Exit(130),
        (true, Sig::Term) => SigAction::Exit(143),
        (true, Sig::Hup) => SigAction::Ignore,
    }
}

/// Starts the `jetty-signals` thread: the first SIGINT, SIGTERM or SIGHUP
/// does a non-blocking send on `shutdown`; later ones follow [`on_signal`].
pub(crate) fn spawn_signal_thread(shutdown: crossbeam_channel::Sender<()>) -> anyhow::Result<()> {
    use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
    let mut signals = signal_hook::iterator::Signals::new([SIGINT, SIGTERM, SIGHUP])
        .context("register signal handlers")?;
    std::thread::Builder::new()
        .name("jetty-signals".into())
        .spawn(move || {
            let mut seen = false;
            for raw in signals.forever() {
                let sig = match raw {
                    SIGINT => Sig::Int,
                    SIGTERM => Sig::Term,
                    SIGHUP => Sig::Hup,
                    _ => continue,
                };
                match on_signal(seen, sig) {
                    SigAction::Quit => {
                        let _ = shutdown.try_send(());
                    }
                    SigAction::Exit(code) => std::process::exit(code.into()),
                    SigAction::Ignore => {}
                }
                seen = true;
            }
        })
        .context("spawn the signals thread")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_signal_rules() {
        assert_eq!(on_signal(false, Sig::Hup), SigAction::Quit);
        assert_eq!(on_signal(true, Sig::Hup), SigAction::Ignore);
        assert_eq!(on_signal(true, Sig::Int), SigAction::Exit(130));
        assert_eq!(on_signal(true, Sig::Term), SigAction::Exit(143));
        assert_eq!(on_signal(false, Sig::Term), SigAction::Quit);
    }
}
