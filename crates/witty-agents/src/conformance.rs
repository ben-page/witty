//! Checks for the agent service seen by the router.
#![allow(clippy::expect_used, reason = "test assertions")]

use std::os::unix::net::UnixListener;
use std::path::Path;

use witty_core::{
    AdapterId, AgentSessionId, ConsentChoiceCore, LaunchPlan, LaunchRequest, TerminalId,
};
use witty_platform::listen_at;

use crate::{AgentCmd, AgentService, CLAUDE_CODE_ID};

/// What the fixture offers for a launch. The default offers no agent services.
pub struct ExpectedService {
    /// Adapter selected by the profile.
    pub adapter: AdapterId,
    /// Command and arguments before the adapter adds its launch plan.
    pub argv: Vec<String>,
    /// Extra arguments and environment for [`request_for`].
    pub plan: Option<LaunchPlan>,
    /// The command to resume `s-42`.
    pub resume: Option<Vec<String>>,
    /// Whether this service can take over a hook socket.
    pub hooks: bool,
}

impl Default for ExpectedService {
    fn default() -> Self {
        Self {
            adapter: AdapterId::new(CLAUDE_CODE_ID).expect("adapter id"),
            argv: vec!["claude".into(), "--verbose".into()],
            plan: None,
            resume: None,
            hooks: false,
        }
    }
}

/// The default launch for the service to plan.
#[must_use]
pub fn request() -> LaunchRequest {
    request_for(&ExpectedService::default())
}

/// The launch for this fixture.
#[must_use]
pub fn request_for(expected: &ExpectedService) -> LaunchRequest {
    LaunchRequest {
        terminal: TerminalId::from(41),
        argv: expected.argv.clone(),
    }
}

/// Exercise a service started without a hook socket. Supply a fresh private
/// directory for both listeners. Returns the commands sent in order, for
/// fixtures that record them. Resume is last for the restore panic fixture.
///
/// # Panics
/// On an incorrect plan, hook socket transition or resume command.
pub fn agent_service_conformance(
    service: &impl AgentService,
    dir: &Path,
    expected: &ExpectedService,
) -> Vec<AgentCmd> {
    let adapter = &expected.adapter;
    let req = request_for(expected);
    let terminal = req.terminal;
    let commands = vec![
        AgentCmd::TerminalStarted {
            terminal,
            cwd: Some("/work/project".into()),
            profile_adapter: None,
        },
        AgentCmd::Foreground {
            terminal,
            pid: None,
            shell: true,
        },
        AgentCmd::StatusApp {
            terminal,
            app: adapter.to_string(),
        },
        AgentCmd::Consent {
            adapter: adapter.clone(),
            choice: ConsentChoiceCore::NotNow,
        },
        AgentCmd::ConsentDropped {
            adapter: adapter.clone(),
        },
        AgentCmd::Wake {
            terminal,
            session: AgentSessionId::new("s-1").expect("session id"),
        },
        AgentCmd::TerminalEnded { terminal },
    ];
    for cmd in &commands {
        service.send(cmd.clone());
    }
    assert_eq!(service.launch_plan(adapter, &req), expected.plan);

    assert!(service.copy_hook_listener().is_none());
    assert!(service.release_hooks().is_none());
    let path = dir.join("hooks.sock");
    assert_eq!(
        service.listen_hooks(listen_at(&path).expect("hook socket")),
        expected.hooks
    );
    let other = dir.join("second.sock");
    assert!(!service.listen_hooks(listen_at(&other).expect("second socket")));
    for descriptor in [service.copy_hook_listener(), service.release_hooks()] {
        assert_eq!(descriptor.is_some(), expected.hooks);
        if let Some(fd) = descriptor {
            let addr = UnixListener::from(fd)
                .local_addr()
                .expect("listener address");
            assert_eq!(addr.as_pathname(), Some(path.as_path()));
        }
    }
    assert!(service.copy_hook_listener().is_none());
    assert!(service.release_hooks().is_none());

    let session = AgentSessionId::new("s-42").expect("session id");
    assert_eq!(service.resume_command(adapter, &session), expected.resume);
    commands
}
