//! Single window mode's launch handoff (the crate docs describe it), and the launch that has nothing to do.

use jetty_protocol::{ClientEnv, OverviewRequest};
use jetty_ui::{Handoff, PreConnected};

use crate::args::{Args, launch_token};

/// What a launch does after single window mode's handoff.
pub(crate) enum Start {
    /// The open window carried out the request: exit without a window.
    HandedOff,
    /// Open this window, on this connection if the handoff made one.
    Window(Option<PreConnected>),
}

/// Whether this launch may be handed off in single window mode: a
/// debugging or GUI-check launch (`--screenshot`, `--debug-action`,
/// `--maximized`) opens its own window, as it means to show or drive one, and
/// a window an upgrade relaunched (`--relaunched`) comes back as itself (its
/// server may not listen yet, and it must not start one).
pub(crate) fn may_hand_off(args: &Args) -> bool {
    args.screenshot.is_none()
        && args.debug_actions.is_empty()
        && !args.maximized
        && args.relaunched.is_none()
}

/// Single window mode's launch handoff (see the module docs); in other
/// modes, for `--overview`, and when [`may_hand_off`] says no, the window
/// opens as before.
pub(crate) fn hand_off(
    args: &Args,
    settings: &jetty_config::Settings,
    home: Option<&str>,
    env: &ClientEnv,
    latency_trace: bool,
) -> Start {
    if !may_hand_off(args) {
        return Start::Window(None);
    }
    let Some(request) = jetty_ui::handoff_request(settings.workspaces.window_mode, &args.attach)
    else {
        return Start::Window(None);
    };
    let token = launch_token(
        std::env::var("XDG_ACTIVATION_TOKEN").ok(),
        std::env::var("DESKTOP_STARTUP_ID").ok(),
    );
    // A launch refused at a wire cap is left out (the open window starts the shell). Said on stderr, as the window
    // that carries the handoff out is another process; a window this launch opens says it too.
    let launch =
        jetty_ui::first_launch(settings, args.profile.as_deref(), home).unwrap_or_else(|e| {
            tracing::warn!(error = %e, "the profile's launch is refused");
            eprintln!("jetty: not launched: {e}");
            None
        });
    match jetty_ui::hand_off(request, token, launch, env.clone(), latency_trace) {
        Ok(Handoff::HandedOff) => {
            tracing::info!(?request, "handed off to the open window");
            Start::HandedOff
        }
        Ok(Handoff::Attached(conn)) => Start::Window(Some(conn)),
        Ok(Handoff::NoServer) => Start::Window(None),
        Err(e) => {
            tracing::warn!(error = %e, "could not hand off; opening a window");
            Start::Window(None)
        }
    }
}

/// Whether this launch has nothing to do: the tray's Close All…
/// (`--overview --confirm-quit-all`) when no server answers (`server_running`)
/// has nothing to quit, so it starts no server and exits 0.
pub(crate) fn nothing_to_quit(
    overview: Option<OverviewRequest>,
    server_running: impl FnOnce() -> bool,
) -> bool {
    overview == Some(OverviewRequest::ConfirmQuitAll) && !server_running()
}

/// Whether a server answers on this user's socket (a connection only; it is
/// dropped before any handshake).
pub(crate) fn server_running() -> bool {
    jetty_platform::socket_path().is_ok_and(|p| jetty_platform::connect_at(&p).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::tests::parse;

    #[test]
    fn debugging_launches_open_their_own_window() {
        for plain in [&[][..], &["--new-workspace"], &["--attach-workspace", "3"]] {
            assert!(may_hand_off(&parse(plain).unwrap()), "{plain:?}");
        }
        for debug in [
            &["--screenshot", "shot.png", "500"][..],
            &["--debug-action", "new_window"],
            &["--maximized"],
            &["--new-workspace", "--maximized"],
            &["--attach-workspace", "3", "--relaunched"],
        ] {
            assert!(!may_hand_off(&parse(debug).unwrap()), "{debug:?}");
        }
    }

    #[test]
    fn confirm_quit_all_with_no_server_has_nothing_to_do() {
        let quit = Some(OverviewRequest::ConfirmQuitAll);
        assert!(nothing_to_quit(quit, || false));
        assert!(!nothing_to_quit(quit, || true), "a running server asks");
        // A plain Overview, or any other launch, never asks whether one runs.
        assert!(!nothing_to_quit(Some(OverviewRequest::Show), || panic!(
            "not asked"
        )));
        assert!(!nothing_to_quit(None, || panic!("not asked")));
    }
}
