//! Convert the server's capped scan into the settings writer's inputs,
//! preserving menu order and all launch arguments.

use std::sync::Arc;
use std::time::{Duration, Instant};

use witty_config::{Installed, InstalledAgent, InstalledShell};
use witty_protocol::{AttachTo, MAX_INSTALLED, ServerMsg, WireVec};

use crate::conn::{Connect, ConnectRequest, Incoming, ServerStart};
use crate::latency::FrameStamps;

pub(crate) fn installed(
    agents: WireVec<witty_protocol::InstalledAgent, MAX_INSTALLED>,
    shells: WireVec<witty_protocol::InstalledShell, MAX_INSTALLED>,
) -> Installed {
    let mut programs = Installed::default();
    for agent in agents {
        let command = agent.command.into_iter().map(String::from).collect();
        programs
            .agents
            .push(InstalledAgent::new(&agent.id, &agent.name, command));
    }
    for shell in shells {
        programs.shells.push(InstalledShell::new(
            &shell.name,
            &shell.display,
            &shell.path,
        ));
    }
    programs
}

/// Ask on a separate connection before the first launch. The server may be
/// waiting for the login shell (up to five seconds). The connect itself may
/// take even longer on a relaunch, so both waits share one deadline.
pub(crate) fn lookup(connect: &Connect, start: ServerStart) -> Option<Installed> {
    let deadline = Instant::now() + Duration::from_secs(6);
    let (wake, woken) = crossbeam_channel::bounded(1);
    let request = ConnectRequest {
        attach: AttachTo::Profiles,
        launch: None,
        env: witty_protocol::ClientEnv::default(),
        start,
        repaint: Box::new(move || {
            let _ = wake.try_send(());
        }),
        trace: Arc::new(FrameStamps::new(false)),
    };
    let (send, connected) = crossbeam_channel::bounded(1);
    let connect = Arc::clone(connect);
    std::thread::Builder::new()
        .name("witty-profiles".into())
        .spawn(move || {
            let _ = send.send(connect(request));
        })
        .inspect_err(|e| tracing::warn!(error = %e, "could not start profile lookup"))
        .ok()?;
    let conn = connected
        .recv_deadline(deadline)
        .inspect_err(|e| tracing::warn!(error = %e, "profile lookup could not connect in time"))
        .ok()?
        .inspect_err(|e| tracing::warn!(error = %e, "profile lookup could not connect"))
        .ok()?;
    loop {
        // The reply can already be followed by an end. Read it before checking for another wake.
        if let Some(reply) = conn.try_iter().next() {
            if let Incoming::Msg(ServerMsg::Installed { agents, shells }) = reply {
                return Some(installed(agents, shells));
            }
            tracing::warn!("profile lookup ended without a scan");
            return None;
        }
        if woken.recv_deadline(deadline).is_err() {
            tracing::warn!("timed out waiting for installed profiles");
            return None;
        }
    }
}
