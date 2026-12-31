//! What an older server saves for the new one, and what one that exits saves for the next.

use std::os::fd::OwnedFd;
use std::sync::Arc;

use super::rig::*;
use crate::router::RouterMsg;
use crate::{NoAgents, ServerLocks};
use witty_agents::{AgentCmd, AgentService, ControlReply, ControlRequest};
use witty_core::messaging::{Delivery, Undelivered};
use witty_core::{AdapterId, LaunchPlan, LaunchRequest};
use witty_persist::JsonLayoutCodec;
use witty_platform::seq_pair;

/// The state of each message as last saved, without waiting for a save.
fn states(kept: &Kept) -> Vec<Delivery> {
    let kept = kept.0.lock();
    let last = kept.last().expect("a save");
    last.messages.iter().map(|m| m.state.clone()).collect()
}

/// `from`'s message to "Level map" arrives, and the turn that takes it does not get to its end.
fn sent_without_a_save(rig: &mut Rig, from: Who) {
    let request = ControlRequest::Send {
        caller: from.caller(),
        to: "Level map".to_owned(),
        text: "hello".to_owned(),
    };
    rig.saved();
    let _c = rig.request(from.process(), &request);
    let call = rig.next_call();
    rig.h.r.control_call(call);
}

/// The reply with the message never arrived, which comes to light as the control socket closes: the message is unread
/// for the new server too.
#[test]
fn a_reply_lost_during_an_upgrade_is_saved_for_the_new_server() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    rig.sent(a, "Level map", at(0));
    let caller = b.caller();
    let _c = rig.request(b.process(), &ControlRequest::Read { caller });
    let call = rig.next_call();
    let connection = call.connection;
    rig.h.msg(RouterMsg::Control(call), at(0));
    rig.saved();
    assert_eq!(states(&rig.kept), [Delivery::Read]);
    let _peer = rig.h.handoff();
    rig.h.msg(RouterMsg::ControlUndelivered(connection), at(0));
    rig.h.finish_handoff();
    assert_eq!(states(&rig.kept), [Delivery::Waiting]);
}

/// A question that is still open cannot be answered in the new server, so its message is not sent there either, and the
/// agent hears why.
#[test]
fn an_upgrade_ends_the_open_question() {
    let mut rig = Rig::new();
    let (a, _b) = rig.pair();
    for _ in 0..6 {
        rig.sent(a, "Level map", at(0));
    }
    let mut asks = rig.message(a, "Level map", at(0));
    assert!(matches!(recv(&mut asks), ControlReply::Ask { .. }));
    let _peer = rig.h.handoff();
    rig.h.finish_handoff();
    assert_eq!(code(recv(&mut asks)), "restarting");
    let stopped = Delivery::Failed(Undelivered::UserStopped);
    assert_eq!(states(&rig.kept).last(), Some(&stopped));
}

/// An agent host whose hook socket can be handed over.
struct Hooked;

fn null() -> OwnedFd {
    std::fs::File::open("/dev/null").expect("/dev/null").into()
}

impl AgentService for Hooked {
    fn send(&self, cmd: AgentCmd) {
        NoAgents.send(cmd);
    }

    fn launch_plan(&self, adapter: &AdapterId, req: &LaunchRequest) -> Option<LaunchPlan> {
        NoAgents.launch_plan(adapter, req)
    }

    fn copy_hook_listener(&self) -> Option<OwnedFd> {
        Some(null())
    }
}

/// The new server can be left with what is saved here, if this one crashes once the other is ready.
#[test]
fn an_upgrade_saves_the_messages_as_it_begins() {
    let mut rig = Rig::with(Kept::default(), |cfg| {
        cfg.agents = Arc::new(Hooked);
        cfg.layout_codec = Some(Arc::new(JsonLayoutCodec));
        cfg.locks = Some(ServerLocks {
            server: null(),
            state: null(),
        });
    });
    let (a, _b) = rig.pair();
    let folder = rig.h.listen();
    sent_without_a_save(&mut rig, a);
    let (ours, _theirs) = seq_pair().expect("a channel");
    rig.h.r.begin_takeover(b"/opt/witty/witty".to_vec(), ours);
    assert!(rig.h.r.takeover.handing_over(), "the upgrade runs");
    rig.saved();
    assert_eq!(states(&rig.kept), [Delivery::Waiting]);
    drop(folder);
}

#[test]
fn a_server_that_exits_saves_the_messages() {
    let mut rig = Rig::new();
    let (a, _b) = rig.pair();
    sent_without_a_save(&mut rig, a);
    assert!(rig.h.r.finish_exit());
    assert_eq!(states(&rig.kept), [Delivery::Waiting]);
}
