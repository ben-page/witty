//! Checks for the agent service seen by the router.
#![allow(clippy::expect_used, reason = "test assertions")]

use std::os::unix::net::UnixListener;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use witty_core::{
    AdapterId, AgentSessionId, ConsentChoiceCore, LaunchPlan, LaunchRequest, TerminalId, WakeId,
    WindowId,
};
use witty_platform::listen_at;

use crate::{
    AgentCmd, AgentService, CLAUDE_CODE_ID, Caller, ConnectionId, ControlCall, ControlClient,
    ControlReply, ControlRequest, ControlSink,
};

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
    /// The command to start an agent with session `s-42` again.
    pub restart: Option<Vec<String>>,
    /// Whether this service can take over a hook socket.
    pub hooks: bool,
    /// Whether this service serves the agents' calls.
    pub control: bool,
}

impl Default for ExpectedService {
    fn default() -> Self {
        Self {
            adapter: AdapterId::new(CLAUDE_CODE_ID).expect("adapter id"),
            argv: vec!["claude".into(), "--verbose".into()],
            plan: None,
            resume: None,
            restart: None,
            hooks: false,
            control: false,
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
/// directory for its sockets. Returns the commands sent in order, for
/// fixtures that record them. Resume is last for the restore panic fixture.
///
/// # Panics
/// On an incorrect plan, hook or control socket transition or resume command.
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
        AgentCmd::AskMessages {
            adapter: adapter.clone(),
            window: WindowId::from(1),
        },
        AgentCmd::MessagesConsent {
            adapter: adapter.clone(),
            question: 1,
            choice: ConsentChoiceCore::Never,
        },
        AgentCmd::MessagesConsentDropped {
            adapter: adapter.clone(),
            question: 1,
        },
        AgentCmd::OfferMessages {
            shown: vec![terminal],
        },
        AgentCmd::TurnMessagesOff {
            adapter: adapter.clone(),
        },
        AgentCmd::Wake {
            terminal,
            session: AgentSessionId::new("s-1").expect("session id"),
            wake: WakeId::from(1),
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

    control_conformance(service, dir, expected.control);

    let session = AgentSessionId::new("s-42").expect("session id");
    assert_eq!(service.resume_command(adapter, &session), expected.resume);
    assert_eq!(
        service.restart_command(adapter, Some(&session)),
        expected.restart
    );
    commands
}

/// Answers every call with an empty list.
struct Lists;

impl ControlSink for Lists {
    fn call(&self, call: ControlCall) {
        let _ = call.reply.send(ControlReply::Agents { agents: Vec::new() });
    }

    fn undelivered(&self, _connection: ConnectionId) {}
}

/// Asserts that the service serves the agents' calls while it listens and no longer, and can start again: an upgrade that
/// fails goes back to the server that had let go of the socket. One that serves none refuses.
fn control_conformance(service: &impl AgentService, dir: &Path, serves: bool) {
    // Nothing to stop.
    service.release_control();
    let path = dir.join("control.sock");
    let other = dir.join("second-control.sock");
    for round in 0..2 {
        assert_eq!(
            service.listen_control(&path, Arc::new(Lists)),
            serves,
            "round {round}"
        );
        assert!(
            !service.listen_control(&other, Arc::new(Lists)),
            "one control socket at a time"
        );
        assert!(!other.exists());
        assert_eq!(path.exists(), serves);
        if serves {
            let mut client =
                ControlClient::connect(&path, Duration::ZERO).expect("the control socket");
            let caller = Caller {
                adapter: CLAUDE_CODE_ID.into(),
                terminal: Some(41),
                thread: None,
            };
            client
                .send(&ControlRequest::List { caller })
                .expect("a call");
            let reply = client.recv().expect("a reply");
            assert_eq!(reply, ControlReply::Agents { agents: Vec::new() });
        }
        service.release_control();
        assert!(!path.exists(), "the socket file goes with the listener");
        assert!(ControlClient::connect(&path, Duration::ZERO).is_err());
    }
}
