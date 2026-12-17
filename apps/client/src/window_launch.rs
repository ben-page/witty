//! Opening a window as a new client process, on the target the server asked for.

use std::io;

use witty_platform::launch::{self, LaunchTarget};
use witty_protocol::OverviewRequest;
use witty_ui::{WindowLaunch, WindowTarget};

/// `target` as the client's command line says it; `None` for an id 0, which no server issues and the parser
/// refuses.
fn launch_target(target: &WindowTarget) -> Option<LaunchTarget> {
    let id = |raw: u64| (raw != 0).then_some(raw);
    Some(match target {
        WindowTarget::Workspace(ws) => LaunchTarget::Workspace(id(ws.0)?),
        WindowTarget::NewWorkspace {
            cwd_from,
            profile,
            name,
        } => LaunchTarget::NewWorkspace {
            cwd_from: match cwd_from {
                Some(t) => Some(id(t.0)?),
                None => None,
            },
            profile: profile.clone(),
            name: name.as_ref().map(|n| n.as_str().to_owned()),
        },
        WindowTarget::Overview { request } => LaunchTarget::Overview {
            confirm_quit_all: *request == OverviewRequest::ConfirmQuitAll,
        },
    })
}

/// Opens a window on `launch`'s target as a new client process: this executable (or, once an upgrade replaced its
/// file, the `witty` beside it; [`launch::own_binary`]) with the target's arguments and the activation token, if
/// one arrived. A detached thread waits for the child, so it never lingers as a zombie. It blocks (a stat and a
/// fork/exec): the window calls it on its link worker, or on the exiting thread on exit (ADR-0053).
pub(crate) fn open_window(launch: &WindowLaunch) -> io::Result<()> {
    let target = launch_target(&launch.target)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no window opens on id 0"))?;
    let exe = launch::own_binary(launch::CLIENT_PROGRAM);
    launch::spawn_reaped(
        launch::command(&exe, &target, launch.activation_token.as_ref()),
        "witty-window-wait",
    )
}

#[cfg(test)]
mod tests;
