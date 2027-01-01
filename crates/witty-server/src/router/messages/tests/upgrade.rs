//! What an older server saves for the new one, and what one that exits saves for the next.

use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::time::Duration;

use super::rig::*;
use crate::router::RouterMsg;
use crate::router::messages::Messages;
use crate::router::test_support::capture_logs;
use crate::{NoAgents, ServerLocks};
use crossbeam_channel::{Receiver, RecvTimeoutError};
use parking_lot::Mutex;
use witty_agents::{AgentCmd, AgentService, ControlClient, ControlReply, ControlRequest};
use witty_core::messaging::{AgentProcess, Delivery, PairStop, SavedMailbox, Undelivered};
use witty_core::{
    AdapterId, AgentEvent, ConsentChoiceCore, LaunchPlan, LaunchRequest, MailboxStore, StoreError,
    WakeId,
};
use witty_persist::JsonLayoutCodec;
use witty_platform::{proc_identity, seq_pair};
use witty_protocol::{ClientMsg, ConsentAbout, ConsentChoice, ServerMsg, WireText};

/// The state of each message as last saved, without waiting for a save.
fn states(kept: &Kept) -> Vec<Delivery> {
    let kept = kept.0.lock();
    let last = kept.last().expect("a save");
    last.messages.iter().map(|m| m.state.clone()).collect()
}

/// `from`'s message to "Price API" arrives, and the turn that takes it does not get to its end.
fn sent_without_a_save(rig: &mut Rig, from: Who) {
    let request = ControlRequest::Send {
        caller: from.caller(),
        to: "Price API".to_owned(),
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
    rig.sent(a, "Price API", at(0));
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

/// An agent whose user is asked whether it may go on writing to another, and the question's connection.
fn asking(rig: &mut Rig) -> (Who, ControlClient) {
    let (a, _b) = rig.pair();
    for _ in 0..6 {
        rig.sent(a, "Price API", at(0));
    }
    let mut asks = rig.message(a, "Price API", at(0));
    assert!(matches!(recv(&mut asks), ControlReply::Ask { .. }));
    (a, asks)
}

/// Longer than an answer can take that no person gave.
const A_PERSON: Duration = Duration::from_millis(500);

/// How the user stopped the only pair, as last saved, without waiting for a save.
fn stop(kept: &Kept) -> Option<PairStop> {
    let kept = kept.0.lock();
    let pairs = &kept.last().expect("a save").pairs;
    assert_eq!(pairs.len(), 1);
    pairs[0].stopped
}

/// The user's No is for good, so the new server knows of it, though it comes while the upgrade runs.
#[test]
fn a_no_during_an_upgrade_is_saved_for_the_new_server() {
    for action in ["decline", "cancel"] {
        let mut rig = Rig::new();
        let (_a, mut asks) = asking(&mut rig);
        let _peer = rig.h.handoff();
        let reply = rig.answer(&mut asks, action, A_PERSON, at(500));
        assert_eq!(code(reply), "declined");
        rig.h.finish_handoff();
        assert!(matches!(stop(&rig.kept), Some(PairStop::Asked(_))));
    }
}

/// The new server never comes: the No counts all the same, and is saved once the upgrade has ended.
#[test]
fn a_no_during_an_upgrade_that_fails_is_kept() {
    let mut rig = Rig::new();
    let (a, mut asks) = asking(&mut rig);
    let _peer = rig.h.handoff();
    rig.answer(&mut asks, "decline", A_PERSON, at(500));
    rig.h.fail_handoff();
    let refused = recv(&mut rig.message(a, "Price API", at(500)));
    assert_eq!(code(refused), "stopped");
    rig.saved();
    assert!(matches!(stop(&rig.kept), Some(PairStop::Asked(_))));
}

/// A Yes would send the message in a server that lets go of its messages. The user can be asked for it again.
#[test]
fn a_yes_during_an_upgrade_is_refused_and_can_be_asked_for_again() {
    let mut rig = Rig::new();
    let (_a, mut asks) = asking(&mut rig);
    let _peer = rig.h.handoff();
    let reply = rig.answer(&mut asks, "accept", A_PERSON, at(500));
    assert_eq!(code(reply), "restarting");
    rig.h.finish_handoff();
    assert_eq!(stop(&rig.kept), None);
    let unanswered = Delivery::Failed(Undelivered::Unanswered);
    assert_eq!(states(&rig.kept).last(), Some(&unanswered));
}

/// The windows are told that the upgrade runs a moment after it began. What the user clicked until then counts if it
/// allows less, as their No does; the rest is dropped, as every other command.
#[test]
fn a_stop_or_an_off_clicked_during_an_upgrade_reaches_the_new_server() {
    let mut rig = Rig::new();
    let (a, b) = rig.pair();
    rig.sent(a, "Price API", at(0));
    rig.saved();
    let party = |rig: &Rig, who: Who| {
        let p = rig.h.r.messages.mailbox.party_at(who.terminal);
        p.expect("an agent").id.get()
    };
    let (of_a, of_b) = (party(&rig, a), party(&rig, b));
    let claude = || WireText::cut(CLAUDE);
    let answer = |choice| ClientMsg::Consent {
        adapter: claude(),
        about: ConsentAbout::Messages { question: 3 },
        choice,
    };
    let stopped = |stopped| ClientMsg::SetPairStopped {
        a: of_a,
        b: of_b,
        stopped,
    };
    let terminal = |who: Who, on| ClientMsg::SetTerminalMessages {
        term: who.terminal.into(),
        on,
    };
    let kind = |on| ClientMsg::SetAgentMessages {
        adapter: claude(),
        on,
    };
    rig.h.r.poll_status();
    rig.cmds.take();
    let _peer = rig.h.handoff();
    for msg in [
        stopped(true),
        stopped(false),
        terminal(b, false),
        terminal(b, true),
        kind(true),
        kind(false),
        answer(ConsentChoice::Add),
        answer(ConsentChoice::Never),
    ] {
        rig.h.from(1, msg, at(0));
    }
    assert_eq!(rig.cmds.take(), []);
    rig.h.finish_handoff();
    assert_eq!(stop(&rig.kept), Some(PairStop::View));
    let kept = rig.kept.0.lock();
    let off = |who: Who| {
        let parties = &kept.last().expect("a save").parties;
        let p = parties.iter().find(|p| p.terminal == Some(who.terminal));
        !p.expect("an agent").enabled
    };
    assert_eq!((off(a), off(b)), (false, true));
    let adapter = || AdapterId::new(CLAUDE).expect("adapter id");
    let never = AgentCmd::MessagesConsent {
        adapter: adapter(),
        question: 3,
        choice: ConsentChoiceCore::Never,
    };
    let off = AgentCmd::TurnMessagesOff { adapter: adapter() };
    assert_eq!(rig.cmds.take(), [off, never], "before the answers are left");
}

/// A program answers at once where it cannot show the question. That stops nobody.
#[test]
fn a_no_that_no_person_gave_stops_nothing_during_an_upgrade() {
    let mut rig = Rig::new();
    let (_a, mut asks) = asking(&mut rig);
    let _peer = rig.h.handoff();
    rig.answer(&mut asks, "cancel", Duration::from_millis(1), at(500));
    rig.h.finish_handoff();
    assert_eq!(stop(&rig.kept), None);
}

/// What the last message to a Codex counts as in the new server, when `ev` is what the agent host said of its wake
/// before the older one let go.
fn woken_at_the_handoff(ev: impl FnOnce(Who) -> Option<AgentEvent>) -> Delivery {
    let mut rig = Rig::new();
    let a = rig.agent(CLAUDE, 1, "Dashboards");
    let b = rig.agent(CODEX, 2, "Price API");
    assert_eq!(rig.sent(a, "Price API", at(0)), "notified");
    let _peer = rig.h.handoff();
    if let Some(ev) = ev(b) {
        rig.event(ev);
    }
    rig.h.finish_handoff();
    states(&rig.kept).swap_remove(0)
}

/// The command that tells the agent goes with the older server, so the new one gives the notice again.
#[test]
fn a_notice_on_its_way_at_the_handoff_is_given_again() {
    assert_eq!(woken_at_the_handoff(|_| None), Delivery::Waiting);
}

#[test]
fn a_notice_taken_before_the_handoff_is_not_given_again() {
    let taken = woken_at_the_handoff(|b| {
        Some(AgentEvent::NoticeTaken {
            terminal: b.terminal,
            session: b.session(),
            wake: WakeId::from(1),
        })
    });
    assert_eq!(taken, Delivery::Notified, "and does not count as read");
}

/// A store whose next saves fail.
#[derive(Clone, Default)]
struct Failing {
    kept: Kept,
    fails: Arc<Mutex<u32>>,
}

impl MailboxStore for Failing {
    fn load(&self) -> Result<SavedMailbox, StoreError> {
        self.kept.load()
    }

    fn save(&self, mailbox: &SavedMailbox) -> Result<(), StoreError> {
        let mut fails = self.fails.lock();
        if *fails > 0 {
            *fails -= 1;
            return Err(StoreError::Io {
                action: "write",
                path: "agent-messages.json".to_owned(),
                source: std::io::Error::other("no space left").into(),
            });
        }
        self.kept.save(mailbox)
    }
}

/// A router on `store` in which a message was sent while no save worked.
fn unsaved(store: &Failing) -> Rig {
    let mut rig = Rig::with(store.kept.clone(), |cfg| {
        cfg.mailbox = Box::new(store.clone());
    });
    let (a, _b) = rig.pair();
    rig.saved();
    *store.fails.lock() = u32::MAX;
    rig.sent(a, "Price API", at(0));
    rig.saved();
    assert_eq!(states(&store.kept), []);
    rig
}

/// The disk was full for a while. Nothing changed since, and yet the new server needs what was not saved then.
#[test]
fn a_save_that_failed_is_made_again_for_the_new_server() {
    let store = Failing::default();
    let mut rig = unsaved(&store);
    let _peer = rig.h.handoff();
    // One failure more, which is tried again.
    *store.fails.lock() = 1;
    rig.h.finish_handoff();
    assert_eq!(states(&store.kept), [Delivery::Waiting]);
}

#[test]
fn a_save_that_failed_is_made_again_as_the_server_exits() {
    let store = Failing::default();
    let mut rig = unsaved(&store);
    *store.fails.lock() = 1;
    assert!(rig.h.r.finish_exit());
    assert_eq!(states(&store.kept), [Delivery::Waiting]);
}

/// Nothing changes the messages after a restart was asked for, so what failed before is made good then.
#[test]
fn a_no_whose_save_failed_is_saved_again_for_a_restart() {
    let store = Failing::default();
    let mut rig = Rig::with(store.kept.clone(), |cfg| {
        cfg.mailbox = Box::new(store.clone());
    });
    let (_a, mut asks) = asking(&mut rig);
    rig.saved();
    *store.fails.lock() = u32::MAX;
    rig.answer(&mut asks, "decline", A_PERSON, at(500));
    rig.saved();
    assert_eq!(stop(&store.kept), None);
    *store.fails.lock() = 0;
    rig.h.r.end_for_restart();
    assert!(rig.h.r.finish_exit());
    assert!(matches!(stop(&store.kept), Some(PairStop::Asked(_))));
}

/// Who made the last save, if it said so.
fn handed_over_by(kept: &Kept) -> Option<AgentProcess> {
    kept.0.lock().last().expect("a save").handed_over_by
}

/// This process, as a new server that takes over from it knows it.
fn this_server() -> AgentProcess {
    let pid = std::process::id();
    let start_ticks = proc_identity(pid).expect("this process").start_ticks;
    AgentProcess { pid, start_ticks }
}

/// The new server knows the last save by the server that made it. No other save has that.
#[test]
fn only_the_save_for_the_new_server_says_who_made_it() {
    let mut rig = Rig::new();
    let (a, _b) = rig.pair();
    rig.sent(a, "Price API", at(0));
    rig.saved();
    assert_eq!(handed_over_by(&rig.kept), None);
    let _peer = rig.h.handoff();
    rig.h.finish_handoff();
    rig.saved();
    assert_eq!(handed_over_by(&rig.kept), Some(this_server()));

    // The next server goes on from it, and its own saves are ordinary ones.
    let mut next = Rig::with(rig.kept.clone(), |_| {});
    let (a, _b) = next.pair();
    next.saved();
    assert_eq!(handed_over_by(&next.kept), None);
    next.sent(a, "Price API", at(0));
    assert!(next.h.r.finish_exit());
    assert_eq!(handed_over_by(&next.kept), None);
}

/// The user turned the messages off, but the file is there, and the new server must not take it for an older copy.
#[test]
fn the_last_save_is_made_with_messages_off_too() {
    let mut rig = Rig::new();
    rig.pair();
    let file = rig.saved().expect("a save");
    for kind in [CLAUDE, CODEX] {
        rig.event(messaging(kind, false));
    }
    let _peer = rig.h.handoff();
    rig.h.finish_handoff();
    rig.saved();
    assert_eq!(handed_over_by(&rig.kept), Some(this_server()));

    let mut never_on = Messages::new(file, 6);
    assert!(never_on.take_all().is_some(), "it was read from the file");
    let mut never_used = Messages::new(SavedMailbox::default(), 6);
    assert_eq!(never_used.take_all(), None, "no file is made");
}

/// Where nothing more can be done, the log says that the messages were lost, and not that they were saved.
#[test]
fn the_log_says_whether_the_last_save_worked() {
    let ends: [fn(&mut Rig); 3] = [
        |rig| {
            let _peer = rig.h.handoff();
            rig.h.finish_handoff();
        },
        |rig| assert!(rig.h.r.finish_exit()),
        |rig| {
            rig.h.r.end_for_restart();
            assert!(rig.h.r.finish_exit());
        },
    ];
    for end in ends {
        let store = Failing::default();
        let mut rig = unsaved(&store);
        let log = capture_logs(|| end(&mut rig));
        assert!(
            log.contains("the last messages between agents were not saved"),
            "{log}"
        );
        let store = Failing::default();
        let mut rig = unsaved(&store);
        *store.fails.lock() = 0;
        let log = capture_logs(|| end(&mut rig));
        assert!(
            log.contains("the messages between agents are saved"),
            "{log}"
        );
    }
}

/// Notes whether the takeover thread was told to send `Released` while a save ran.
#[derive(Clone, Default)]
struct Slow {
    kept: Kept,
    told: Arc<Mutex<Option<Receiver<()>>>>,
    early: Arc<Mutex<Vec<bool>>>,
}

impl MailboxStore for Slow {
    fn load(&self) -> Result<SavedMailbox, StoreError> {
        self.kept.load()
    }

    fn save(&self, mailbox: &SavedMailbox) -> Result<(), StoreError> {
        if let Some(told) = &*self.told.lock() {
            let while_saving = told.recv_timeout(Duration::from_millis(300));
            self.early
                .lock()
                .push(while_saving != Err(RecvTimeoutError::Timeout));
        }
        self.kept.save(mailbox)
    }
}

/// The new server reads the messages once it hears `Released`.
#[test]
fn released_waits_for_the_save() {
    let store = Slow::default();
    let mut rig = Rig::with(store.kept.clone(), |cfg| {
        cfg.mailbox = Box::new(store.clone());
    });
    let (a, _b) = rig.pair();
    rig.sent(a, "Price API", at(0));
    rig.saved();
    let (_peer, told) = rig.h.handoff_asking();
    *store.told.lock() = Some(told.clone());
    // Something to save, whatever the handoff itself changes.
    rig.event(messaging(CLAUDE, true));
    rig.h.finish_handoff();
    assert_eq!(told.try_recv(), Ok(()), "it was told in the end");
    assert_eq!(*store.early.lock(), [false]);
}

/// A question that is still open cannot be answered in the new server, so its message is not sent there either, and the
/// agent hears why.
#[test]
fn an_upgrade_ends_the_open_question() {
    let mut rig = Rig::new();
    let (_a, mut asks) = asking(&mut rig);
    let _peer = rig.h.handoff();
    rig.h.finish_handoff();
    assert_eq!(code(recv(&mut asks)), "restarting");
    let unanswered = Delivery::Failed(Undelivered::Unanswered);
    assert_eq!(states(&rig.kept).last(), Some(&unanswered));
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

/// A store whose file cannot be read. It takes saves as any other.
struct Unreadable(Kept);

impl MailboxStore for Unreadable {
    fn load(&self) -> Result<SavedMailbox, StoreError> {
        Err(StoreError::Io {
            action: "read",
            path: "agent-messages.json".to_owned(),
            source: std::io::Error::other("no permission").into(),
        })
    }

    fn save(&self, mailbox: &SavedMailbox) -> Result<(), StoreError> {
        self.0.save(mailbox)
    }

    fn file(&self) -> Option<String> {
        Some("/state/agent-messages.json".to_owned())
    }
}

/// A server that starts with `store`, and what its first two windows are told.
fn started(store: impl MailboxStore + 'static) -> (Rig, Who, [Vec<String>; 2]) {
    let mut rig = Rig::with(Kept::default(), |cfg| cfg.mailbox = Box::new(store));
    rig.h.r.keep_message_terminals(&[]);
    let (a, _b) = rig.pair();
    let told = [1, 2].map(|w| {
        let sent = rig.h.sent(w).into_iter();
        let notices = sent.filter_map(|m| match m {
            ServerMsg::Notice { text } => Some(text.to_string()),
            _ => None,
        });
        notices.collect()
    });
    (rig, a, told)
}

/// The file had every Stop, No and Off of the user, so any two agents ask, and the user is told once.
#[test]
fn a_start_without_the_saved_messages_has_every_pair_ask() {
    let (mut rig, a, told) = started(Unreadable(Kept::default()));
    let lost = "Witty could not read its saved messages between agents. It may have forgotten which agents you \
                stopped or turned off, so it asks you before any two agents go on. The file it could not read is \
                kept beside /state/agent-messages.json: its name has \".unread-\" or \".corrupt-\" and a number \
                at the end.";
    assert_eq!(told, [vec![lost.to_owned()], vec![]]);
    let reply = recv(&mut rig.message(a, "Price API", at(0)));
    let ControlReply::Ask { question } = reply else {
        panic!("no question: {reply:?}")
    };
    assert!(
        question.starts_with("Witty may have lost your last answer"),
        "{question}"
    );
}

#[test]
fn a_start_with_no_saved_messages_asks_nothing() {
    let (mut rig, a, told) = started(Kept::default());
    assert_eq!(told, [Vec::<String>::new(), vec![]]);
    assert_eq!(rig.sent(a, "Price API", at(0)), "waiting");
}

/// An upgrade's new server reads the file first while the older one still writes it. Only the older one's last save
/// counts.
#[test]
fn what_could_not_be_read_too_early_is_not_lost() {
    let mut early = Messages::unread(6);
    assert!(early.take_lost().is_some());
    let mut early_then_whole = Messages::unread(6);
    early_then_whole.reload(SavedMailbox::default());
    assert_eq!(early_then_whole.take_lost(), None);
}

/// The new server does not know of a Codex that was stopped before the upgrade until it is in front again. Its session
/// goes on in another terminal meanwhile, and its messages with it, unless the stopped one had left that session: then
/// its messages are still its own. Back in front, the stopped one is another agent once it shows another session. While
/// it shows the same one, neither reads any.
#[test]
fn a_codex_stopped_before_an_upgrade_does_not_keep_its_session_from_another_terminal() {
    for after_new in [true, false] {
        let mut old = Rig::new();
        let a = old.agent(CODEX, 1, "Dashboards");
        let c = old.agent(CLAUDE, 2, "Gallery");
        old.sent(c, "Dashboards", at(0));
        if after_new {
            old.event(AgentEvent::SessionCleared {
                terminal: a.terminal,
            });
        }
        old.event(AgentEvent::Ended {
            terminal: a.terminal,
        });
        let _peer = old.h.handoff();
        old.h.finish_handoff();
        old.saved();

        let mut rig = Rig::with(old.kept.clone(), |_| {});
        assert_eq!(rig.open(CODEX, 1).terminal, a.terminal);
        assert_eq!(rig.open(CLAUDE, 2).terminal, c.terminal);
        rig.h.r.keep_message_terminals(&[a.terminal, c.terminal]);
        rig.detect(c, "Gallery");
        let b = rig.open(CODEX, 3);
        rig.detect(b, "Price API");
        rig.event(AgentEvent::Session {
            terminal: b.terminal,
            session: a.session(),
        });
        let read = ControlRequest::Read { caller: a.caller() };
        let messages = |reply| match reply {
            ControlReply::Messages { messages, .. } => messages.len(),
            other => panic!("no messages: {other:?}"),
        };
        let (of_a, of_b) = if after_new { (1, 0) } else { (0, 1) };
        assert_eq!(messages(rig.ask(b, &read, at(0))), of_b);
        rig.sent(c, "Price API", at(0));

        rig.detect(a, "Dashboards");
        assert_eq!(code(rig.ask(a, &read, at(0))), "repeated_session");
        assert_eq!(code(rig.ask(b, &read, at(0))), "repeated_session");
        let own = Who { pid: 700, ..a };
        rig.event(AgentEvent::Session {
            terminal: a.terminal,
            session: own.session(),
        });
        let caller = own.caller();
        let own = rig.ask(a, &ControlRequest::Read { caller }, at(0));
        assert_eq!(messages(own), of_a);
        assert_eq!(messages(rig.ask(b, &read, at(0))), 1);
    }
}

/// Only the saved file tells the new server that a stopped Codex had left its session. Its mail stays its own when that
/// session goes on in another terminal, through a second upgrade too.
#[test]
fn mail_sent_after_new_stays_with_a_codex_stopped_before_an_upgrade() {
    for upgrades in [1, 2] {
        let mut rig = Rig::new();
        let a = rig.agent(CODEX, 1, "Dashboards");
        let c = rig.agent(CLAUDE, 2, "Gallery");
        rig.event(AgentEvent::SessionCleared {
            terminal: a.terminal,
        });
        rig.sent(c, "Dashboards", at(0));
        rig.event(AgentEvent::Ended {
            terminal: a.terminal,
        });
        for _ in 0..upgrades {
            let _peer = rig.h.handoff();
            rig.h.finish_handoff();
            rig.saved();
            rig = Rig::with(rig.kept.clone(), |_| {});
            assert_eq!(rig.open(CODEX, 1).terminal, a.terminal);
            assert_eq!(rig.open(CLAUDE, 2).terminal, c.terminal);
            rig.h.r.keep_message_terminals(&[a.terminal, c.terminal]);
        }
        let b = rig.open(CODEX, 3);
        rig.detect(b, "Price API");
        rig.event(AgentEvent::Session {
            terminal: b.terminal,
            session: a.session(),
        });
        let read = |who: Who| ControlRequest::Read {
            caller: who.caller(),
        };
        let reply = rig.ask(b, &read(a), at(0));
        assert_eq!(reply, ControlReply::messages([]), "{upgrades}");

        let own = Who { pid: 700, ..a };
        rig.detect(a, "Dashboards");
        rig.event(AgentEvent::Session {
            terminal: a.terminal,
            session: own.session(),
        });
        let ControlReply::Messages { messages, .. } = rig.ask(a, &read(own), at(0)) else {
            panic!("no messages")
        };
        assert_eq!(messages.len(), 1, "{upgrades}");
    }
}
