//! An upgrade, and changes of the agents' configurations for messages: none runs while the servers change places, and the
//! user's answers go from the older server to the new one.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use crossbeam_channel::bounded;
use witty_agents::{AgentCmd, AgentService, ControlSink, LastSave};
use witty_core::{AgentSessionId, LaunchPlan, LaunchRequest};
use witty_platform::Listener;

use super::*;

/// How long the older server's answers take to be saved.
const A_SAVE: Duration = Duration::from_millis(100);

/// What both servers asked of their agent hosts, in order.
#[derive(Default)]
pub(super) struct Steps {
    said: Mutex<Vec<String>>,
    /// The older server's host changes an agent's configuration.
    busy: AtomicBool,
}

impl Steps {
    fn note(&self, step: String) {
        self.said.lock().expect("steps").push(step);
    }

    fn said(&self) -> Vec<String> {
        self.said.lock().expect("steps").clone()
    }
}

/// The agent host of the server `who`.
pub(super) struct Noted {
    pub(super) who: &'static str,
    pub(super) host: Arc<AgentHost>,
    pub(super) steps: Arc<Steps>,
}

impl AgentService for Noted {
    fn send(&self, cmd: AgentCmd) {
        if matches!(cmd, AgentCmd::AskMessages { .. }) {
            self.steps.note(format!("{} asks", self.who));
        }
        self.host.send(cmd);
    }

    fn launch_plan(&self, adapter: &AdapterId, req: &LaunchRequest) -> Option<LaunchPlan> {
        self.host.launch_plan(adapter, req)
    }

    fn resume_command(&self, adapter: &AdapterId, session: &AgentSessionId) -> Option<Vec<String>> {
        self.host.resume_command(adapter, session)
    }

    fn copy_hook_listener(&self) -> Option<OwnedFd> {
        self.host.copy_hook_listener()
    }

    fn release_hooks(&self) -> Option<OwnedFd> {
        self.host.release_hooks()
    }

    fn listen_hooks(&self, listener: Listener) -> bool {
        self.host.listen_hooks(listener)
    }

    fn listen_control(&self, path: &Path, sink: Arc<dyn ControlSink>) -> bool {
        self.steps.note(format!("{} takes calls", self.who));
        self.host.listen_control(path, sink)
    }

    fn release_control(&self) {
        self.host.release_control();
    }

    fn hold_setups(&self) -> bool {
        let held = !self.steps.busy.load(Ordering::SeqCst);
        self.steps.note(format!("{} holds: {held}", self.who));
        held
    }

    fn go_on_with_setups(&self) {
        self.steps.note(format!("{} goes on", self.who));
    }

    fn leave_answers(&self, own: Option<AgentProcess>) -> Option<Receiver<bool>> {
        let (saved, whether) = bounded(1);
        let (steps, who) = (self.steps.clone(), self.who);
        std::thread::spawn(move || {
            std::thread::sleep(A_SAVE);
            steps.note(format!("{who} leaves them as {}", process(own)));
            let _ = saved.send(true);
        });
        Some(whether)
    }

    fn take_answers(&self, last: LastSave, _: Duration) {
        let of = match last {
            LastSave::Any => "anyone".to_owned(),
            LastSave::By(old) => process(old),
        };
        self.steps.note(format!("{} takes those of {of}", self.who));
    }
}

fn process(p: Option<AgentProcess>) -> String {
    p.map_or_else(
        || "nobody".to_owned(),
        |p| {
            assert_eq!(p.pid, std::process::id());
            format!("process {}", p.start_ticks)
        },
    )
}

/// Both servers run in this process.
fn this_one() -> String {
    let own = witty_platform::proc_identity(std::process::id()).expect("this process");
    format!("process {}", own.start_ticks)
}

/// The new server has the answers before an agent can call it, for they say which may.
#[test]
fn the_answers_go_to_the_new_server_before_it_takes_calls() {
    let mut pair = pair();
    let steps = pair.control.steps.clone();
    assert_eq!(steps.said(), ["old takes calls"]);
    let newer = pair.start_newer();
    assert_eq!(
        steps.said(),
        ["old takes calls"],
        "they are the older one's"
    );
    let _newer = pair.hand_over(newer);
    poll_until("the new server takes calls", || {
        steps.said().iter().any(|s| s == "new takes calls")
    });
    let this = this_one();
    assert_eq!(
        steps.said()[1..],
        [
            "old holds: true".to_owned(),
            format!("old leaves them as {this}"),
            format!("new takes those of {this}"),
            "new takes calls".to_owned(),
        ]
    );
}

#[test]
fn an_upgrade_is_refused_while_an_agent_is_set_up() {
    let mut pair = pair();
    let steps = pair.control.steps.clone();
    steps.busy.store(true, Ordering::SeqCst);
    let mut peer = pair.older.request();
    let ServerMsg::UpgradeAborted { text } = first_word(&mut pair.windows[0]) else {
        panic!("another word before UpgradeAborted");
    };
    assert!(
        text.as_str()
            .contains("changing the configuration of an agent"),
        "{text}"
    );
    assert!(peer.closed(), "the channel stays open");
    assert_eq!(steps.said()[1..], ["old holds: false", "old goes on"]);

    steps.busy.store(false, Ordering::SeqCst);
    let newer = pair.start_newer();
    let _newer = pair.hand_over(newer);
}

#[test]
fn setups_go_on_after_an_upgrade_that_did_not_happen() {
    let mut pair = pair();
    let steps = pair.control.steps.clone();
    let mut peer = pair.older.request();
    let _state = peer.take_state();
    assert_eq!(steps.said()[1..], ["old holds: true"]);
    abort(&peer);
    aborted(&mut pair.windows[0]);
    let said = steps.said();
    assert_eq!(said[1..3], ["old holds: true", "old goes on"], "{said:?}");
}

/// What the windows sent meanwhile finds that changes may begin again.
#[test]
fn setups_go_on_before_what_was_held_is_done() {
    let mut pair = pair();
    let steps = pair.control.steps.clone();
    let mut peer = pair.older.request();
    let window = &mut pair.windows[0];
    upgrading(window);
    window.send(&ClientMsg::SetAgentMessages {
        adapter: WireText::cut("claude-code"),
        on: true,
    });
    window.send(&ClientMsg::Sync { id: 3 });
    let _state = peer.take_state();
    unanswered(window, "Synced", |m| matches!(m, ServerMsg::Synced { .. }));
    abort(&peer);
    aborted(window);
    let said = steps.said();
    let expected = ["old holds: true", "old goes on", "old asks", "old goes on"];
    assert_eq!(said[1..], expected);
}
