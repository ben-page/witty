//! Opening windows: a tray launch as the client's command line, started as a `jetty` process.

use std::path::PathBuf;

use jetty_platform::ActivationToken;
use jetty_platform::launch::{self, LaunchTarget};
use jetty_protocol::OverviewRequest;
use jetty_tray::{Launch, Launcher};

/// `what` as the client's command line says it; `None` for a workspace id 0, which no server issues and the client
/// refuses.
fn launch_target(what: &Launch) -> Option<LaunchTarget> {
    Some(match what {
        Launch::AttachWorkspace(ws) => LaunchTarget::Workspace((ws.0 != 0).then_some(ws.0)?),
        Launch::NewWorkspace => LaunchTarget::NewWorkspace {
            cwd_from: None,
            profile: None,
            name: None,
        },
        Launch::Overview(request) => LaunchTarget::Overview {
            confirm_quit_all: *request == OverviewRequest::ConfirmQuitAll,
        },
    })
}

/// Starts windows as `jetty` processes (the sibling of this executable, else from `PATH`) with the activation token,
/// if it is a valid one; a detached thread reaps each, so none lingers as a zombie.
pub(crate) struct ProcessLauncher {
    pub(crate) exe: PathBuf,
}

impl Launcher for ProcessLauncher {
    fn launch(&self, what: Launch, token: Option<String>) -> std::io::Result<()> {
        let target = launch_target(&what).ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "no window opens on workspace 0",
            )
        })?;
        // Checked here, whatever the caller did: an invalid token never reaches a child's environment.
        let token = token.as_deref().and_then(ActivationToken::new);
        launch::spawn_reaped(
            launch::command(&self.exe, &target, token.as_ref()),
            "jetty-tray-reap",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jetty_protocol::WorkspaceId;

    #[test]
    fn launches_map_to_launch_targets() {
        assert_eq!(
            launch_target(&Launch::AttachWorkspace(WorkspaceId::from(7))),
            Some(LaunchTarget::Workspace(7))
        );
        assert_eq!(
            launch_target(&Launch::NewWorkspace),
            Some(LaunchTarget::NewWorkspace {
                cwd_from: None,
                profile: None,
                name: None,
            })
        );
        for (request, confirm_quit_all) in [
            (OverviewRequest::Show, false),
            (OverviewRequest::ConfirmQuitAll, true),
        ] {
            assert_eq!(
                launch_target(&Launch::Overview(request)),
                Some(LaunchTarget::Overview { confirm_quit_all })
            );
        }
        // Id 0 is no workspace: the client refuses it, so it is never produced.
        assert_eq!(
            launch_target(&Launch::AttachWorkspace(WorkspaceId::from(0))),
            None
        );
    }
}
