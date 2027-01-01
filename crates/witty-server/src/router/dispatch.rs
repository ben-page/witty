//! Messages into the router and their dispatch. A window's commands can
//! wait for its attach or for an upgrade before reaching `commands`.

use witty_core::{ContextAnswer, TerminalId, WindowId};
use witty_protocol::{ClientMsg, CrashProtectionOffView};

use super::{Router, TakeoverMsg, git, hosting};
use crate::client::ClientLink;
use crate::helper::HelperEnd;

/// Messages into the router.
pub(crate) enum RouterMsg {
    /// A client completed the handshake.
    Attach(ClientLink),
    /// A validated command from a client.
    FromClient(WindowId, ClientMsg),
    /// A client's connection ended.
    ClientGone(WindowId),
    /// A terminal's reader left events in its pending slot (see
    /// [`PendingEvents`]): sent once per empty-to-pending change.
    TermEvents(TerminalId),
    /// A terminal's process ended (with its exit code; `None` for a signal)
    /// and its output is drained.
    TermExited(TerminalId, Option<i32>),
    /// An answer from the context service.
    Context(ContextAnswer),
    /// A bounded Git read completed.
    Git(Box<git::Completion>),
    /// A live Git tab can check its snapshot for changes.
    GitChanged(git::Change),
    /// Status, prompt or final result from a supervised Git operation.
    GitAction(Box<git::Notice>),
    /// A bounded Git hosting query completed.
    Hosting(Box<hosting::Completion>),
    /// Result of a scan for installed programs.
    Installed {
        shell: Option<String>,
        result: Box<witty_protocol::ServerMsg>,
    },
    /// An event from the agent host.
    Agent(witty_core::AgentEvent),
    /// A request on the control socket, or the answer to a question asked on it.
    Control(witty_agents::ControlCall),
    /// The last reply on a control connection was not written.
    ControlUndelivered(witty_agents::ConnectionId),
    /// The control socket did not open, or did after that.
    ControlSocket { open: bool },
    /// The tray helper process of a launch ended.
    HelperEnded(u64, HelperEnd),
    /// Work on a terminal off the router thread panicked (a session's
    /// snapshot, op or query; the `&'static str` says which): the terminal is
    /// stopped as after a router-side panic (see `panics`).
    TermPanicked(TerminalId, &'static str),
    /// The keeper is gone while the server runs (see `crate::keeper`).
    KeeperLost,
    /// The keeper handed over an orphan after the take at start (see `restore`).
    LateOrphan(crate::Orphan),
    /// An upgrade: the keeper asks this server to hand itself to a newer build's, or the takeover thread reports
    /// (see `takeover`).
    Takeover(TakeoverMsg),
}

impl Router {
    pub(super) fn shell_changed(&mut self) {
        self.connections.invalidate_installed();
        self.rescan_installed();
    }

    pub(super) fn rescan_installed(&mut self) {
        if let Some(scanner) = &mut self.scanner {
            scanner.rescan(self.terminals.shell_program());
        }
    }

    pub(super) fn handle(&mut self, msg: RouterMsg) {
        // Any message may change the layouts; the saver writes only real changes, at most once per delay.
        self.layouts.changed(self.now.at);
        match msg {
            RouterMsg::Attach(link) => self.attach(link),
            // A window whose attach waits for the relaunched windows: what it sends waits behind it (see `reattach`).
            RouterMsg::FromClient(w, m) if self.reattach_holds(w, &m) => {
                self.hold_reattach_command(w, m);
            }
            // While an upgrade runs, no input reaches a terminal and no terminal starts: what arrives is held until
            // it ends (see `takeover`).
            RouterMsg::FromClient(w, m) if self.takeover.holds(w, &m) => self.takeover.hold(w, m),
            RouterMsg::FromClient(w, m) => {
                // A window waiting to attach leaves too.
                if matches!(m, ClientMsg::Detach) {
                    self.takeover.forget_window(w);
                    self.forget_reattach_window(w);
                    self.connections.forget_profile_lookup(w);
                }
                self.command(w, m);
            }
            RouterMsg::ClientGone(w) => self.detach(w),
            RouterMsg::TermEvents(t) => self.term_events(t),
            RouterMsg::TermExited(t, code) if self.takeover.handing_over() => {
                self.takeover.defer_exit(t, code, self.now);
            }
            RouterMsg::TermExited(t, code) => self.terminal_exited(t, code),
            RouterMsg::Context(answer) => self.on_context(answer),
            RouterMsg::Git(done) => self.git_done(*done),
            RouterMsg::GitChanged(change) => self.git_changed(change),
            RouterMsg::GitAction(notice) => self.git_notice(*notice),
            RouterMsg::Hosting(done) => self.hosting_done(*done),
            RouterMsg::Installed { shell, result } => {
                if let Some(scanner) = &mut self.scanner {
                    scanner.finished();
                }
                if shell.as_deref() == self.terminals.shell_program() {
                    self.connections.publish_installed(result);
                } else {
                    // A shell change during this scan joined it. Start the replacement now.
                    self.rescan_installed();
                }
            }
            RouterMsg::Agent(ev) => self.agent_event(ev),
            RouterMsg::Control(call) => self.control_call(call),
            RouterMsg::ControlUndelivered(connection) => self.control_undelivered(connection),
            RouterMsg::ControlSocket { open } => self.messages.socket_open(open),
            RouterMsg::HelperEnded(launch, end) => self.helper.ended(launch, end, self.now.at),
            RouterMsg::TermPanicked(t, what) => self.term_panicked(t, what),
            RouterMsg::KeeperLost => {
                self.crash_protection_ends(CrashProtectionOffView::KeeperLost);
            }
            RouterMsg::LateOrphan(orphan) => self.late_orphan(orphan),
            RouterMsg::Takeover(m) => self.takeover_msg(m),
        }
    }
}
