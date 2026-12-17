//! Opening windows: a tray launch as the client's command line, started as a `witty` process.

use std::path::{Path, PathBuf};
use std::process::Command;

use witty_platform::ActivationToken;
use witty_platform::launch::{self, LaunchTarget};
use witty_protocol::{LAUNCH_TOKEN_VAR, OverviewRequest};
use witty_tray::{Launch, Launcher};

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

/// Starts windows as `witty` processes (the sibling of this executable, else from `PATH`) with the activation token,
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
            window_command(&self.exe, &target, token.as_ref()),
            "witty-tray-reap",
        )
    }
}

/// The command that starts a window: [`launch::command`] with [`LAUNCH_TOKEN_VAR`] removed from the child's
/// environment, so a window never carries the token this helper was launched with.
fn window_command(exe: &Path, target: &LaunchTarget, token: Option<&ActivationToken>) -> Command {
    let mut cmd = launch::command(exe, target, token);
    cmd.env_remove(LAUNCH_TOKEN_VAR);
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;
    use witty_protocol::WorkspaceId;
    use std::ffi::OsStr;

    #[test]
    fn a_window_does_not_inherit_the_launch_token() {
        let cmd = window_command(Path::new("witty"), &LaunchTarget::Workspace(1), None);
        let removed = cmd
            .get_envs()
            .any(|(k, v)| k == OsStr::new(LAUNCH_TOKEN_VAR) && v.is_none());
        assert!(removed, "{:?}", cmd.get_envs().collect::<Vec<_>>());
    }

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
