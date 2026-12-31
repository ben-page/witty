//! Opening windows: a tray launch as the client's command line, started as a `witty` process outside the server's
//! systemd scope.

use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(target_os = "linux")]
use std::sync::Arc;

use witty_platform::ActivationToken;
use witty_platform::launch::{self, LaunchTarget};
#[cfg(target_os = "linux")]
use witty_platform::{ProcessScopes, ScopeLabel, spawn_placed};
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
///
/// The server starts this helper, so a window started here would run in the server's systemd scope, and
/// `systemd-oomd`, which kills all of a scope, could end every terminal for what one window opened. Each window gets a
/// scope of its own instead (ADR-0071). One that cannot be placed starts here after at most 500 ms.
pub(crate) struct ProcessLauncher {
    exe: PathBuf,
    /// `None` where scopes are not used.
    #[cfg(target_os = "linux")]
    scopes: Option<Arc<dyn ProcessScopes>>,
}

impl ProcessLauncher {
    /// Starts windows as `exe`, each in a scope from the user's systemd where this process can ask for one.
    pub(crate) fn new(exe: PathBuf) -> Self {
        Self {
            exe,
            #[cfg(target_os = "linux")]
            scopes: witty_platform::SystemdScopes::for_this_process()
                .map(|scopes| Arc::new(scopes) as Arc<dyn ProcessScopes>),
        }
    }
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
        let cmd = window_command(&self.exe, &target, token.as_ref());
        #[cfg(target_os = "linux")]
        if let Some(scopes) = self.scopes.clone() {
            let mut cmd = cmd;
            return launch::spawn_reaped_with(
                move || spawn_placed(&mut cmd, &*scopes, ScopeLabel::Window, None),
                REAPER,
            );
        }
        launch::spawn_reaped(cmd, REAPER)
    }
}

/// The name of the thread that starts a window and waits for its end.
const REAPER: &str = "witty-tray-reap";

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
    use std::ffi::OsStr;
    use witty_protocol::WorkspaceId;

    /// Scopes that answer every placement with `answer`, and note what was asked.
    #[cfg(target_os = "linux")]
    struct Asked {
        answer: Result<(), witty_platform::ScopeError>,
        calls: std::sync::Mutex<Vec<(u32, ScopeLabel)>>,
    }

    #[cfg(target_os = "linux")]
    impl ProcessScopes for Asked {
        fn place(
            &self,
            pid: u32,
            label: ScopeLabel,
            _deadline: std::time::Instant,
        ) -> Result<(), witty_platform::ScopeError> {
            self.calls.lock().unwrap().push((pid, label));
            self.answer
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_window_is_placed_in_a_scope_and_starts_without_one() {
        for answer in [Ok(()), Err(witty_platform::ScopeError::TimedOut)] {
            let asked = Arc::new(Asked {
                answer,
                calls: std::sync::Mutex::default(),
            });
            let launch = |exe: &str| {
                let launcher = ProcessLauncher {
                    exe: exe.into(),
                    scopes: Some(Arc::clone(&asked) as Arc<dyn ProcessScopes>),
                };
                launcher.launch(Launch::NewWorkspace, None)
            };
            // Ends at once, whatever its arguments.
            launch("/bin/true").unwrap();
            let calls = asked.calls.lock().unwrap().clone();
            assert!(
                matches!(calls[..], [(pid, ScopeLabel::Window)] if pid != std::process::id()),
                "{calls:?}"
            );
            let missing = launch("/no/such/witty").unwrap_err();
            assert_eq!(missing.kind(), std::io::ErrorKind::NotFound);
        }
    }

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
