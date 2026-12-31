//! The messages between agents, which the older server saves for the last time after this one is ready.

use super::*;
use witty_core::messaging::{
    AgentProcess, DEFAULT_PAUSE_AFTER, Delivery, Mailbox, Pair, Party, SavedMailbox, SeenAgent,
};
use witty_core::{AdapterId, AgentSessionId, MailboxStore, UnixMillis};
use witty_persist::JsonMailboxStore;

const NOW: UnixMillis = UnixMillis(1_800_000_000_000);

/// `count` messages from the agent in terminal 5 to one in terminal 9, which the new server is not handed.
fn mail(count: usize) -> SavedMailbox {
    let mut mailbox = Mailbox::new(DEFAULT_PAUSE_AFTER);
    let [from, to] = [5, 9].map(|t| {
        let seen = SeenAgent {
            adapter: AdapterId::new("claude-code").expect("adapter id"),
            agent_name: "Claude Code".to_owned(),
            name: format!("agent {t}"),
            tab_name: None,
            session: AgentSessionId::new(&format!("s-{t}")).ok(),
            process: Some(AgentProcess {
                pid: t,
                start_ticks: 7,
            }),
            terminal: CoreTerminalId::from(u64::from(t)),
        };
        mailbox.agent_seen(seen, NOW)
    });
    for n in 0..count {
        mailbox
            .send(from, to, format!("message {n}"), NOW)
            .expect("sent");
    }
    mailbox.saved()
}

/// Whether `saved` holds `count` messages, and its agents are the ones a new server without terminal 9 goes on with.
fn taken_over(saved: &SavedMailbox, count: usize) -> bool {
    let terminals: Vec<Option<u64>> = saved
        .parties
        .iter()
        .map(|p: &Party| p.terminal.map(CoreTerminalId::get))
        .collect();
    let waits = saved.messages.iter().all(|m| m.state == Delivery::Waiting);
    terminals == [Some(5), None] && saved.messages.len() == count && waits
}

/// The process of `old`, as both servers know it.
fn process(old: &Old) -> AgentProcess {
    let pid = old.pid();
    let start_ticks = witty_platform::proc_identity(pid)
        .expect("the older server's process")
        .start_ticks;
    AgentProcess { pid, start_ticks }
}

/// How the older server goes once the new one is ready.
#[derive(Clone, Copy)]
enum Goes {
    Released,
    /// It exits without a word, as after a crash.
    Silently,
}

/// Runs an upgrade in which the older server saves with `last`, told its own process, once the new one is ready, and
/// waits for the messages in the new server to be `count`. What it saved then.
fn upgrade(
    speaks: u32,
    last: impl FnOnce(&Path, AgentProcess),
    goes: Goes,
    count: usize,
) -> SavedMailbox {
    let mut old = Old::start();
    let store = JsonMailboxStore::new(old.state.path());
    store.save(&mail(1)).expect("save");
    let state = old.state.path().to_path_buf();
    let mut new = start(&old, &[5, 6], |cfg, upgrade| {
        cfg.mailbox = Box::new(JsonMailboxStore::new(&state));
        upgrade.speaks = speaks;
    });
    assert!(matches!(new.peer.recv(), Some(Takeover::Hello { .. })));
    if speaks == TAKEOVER_PROTO {
        let layout = JsonLayoutCodec.encode(&layout(7));
        new.peer.hand_over(&layout, &SCREENS, &old.handed_fds());
    } else {
        let proto = TAKEOVER_PROTO;
        new.peer.send(&Takeover::Refused { proto }, &[]);
    }
    new.peer.ready();
    last(&state, process(&old));
    match goes {
        Goes::Released => release(&mut old, &new.peer),
        Goes::Silently => {
            old.exit();
            drop(new.peer.stream.shutdown(std::net::Shutdown::Both));
        }
    }
    let (ok, why) = new.keeper.result();
    assert!(ok, "{why}");
    poll_until("the messages in the new server", || {
        store.load().is_ok_and(|saved| taken_over(&saved, count))
    });
    store.load().expect("the messages")
}

/// The older server's last save.
fn save_three(state: &Path, by: AgentProcess) {
    save_three_by(state, Some(by));
}

fn save_three_by(state: &Path, by: Option<AgentProcess>) {
    let last = SavedMailbox {
        handed_over_by: by,
        ..mail(3)
    };
    JsonMailboxStore::new(state).save(&last).expect("save");
}

/// What each pair of agents has written since its user took part.
fn counts(saved: &SavedMailbox) -> Vec<u32> {
    saved.pairs.iter().map(|p| p.count).collect()
}

/// Whether every pair of agents, and there is one, asks its user first.
fn all_ask(saved: &SavedMailbox) -> bool {
    !saved.pairs.is_empty() && saved.pairs.iter().all(Pair::answer_may_be_lost)
}

/// The agents whose terminals did not come over have none any more, so that an agent in a new terminal is not taken for
/// one of them.
#[test]
fn the_last_save_of_the_older_server_counts() {
    let saved = upgrade(TAKEOVER_PROTO, save_three, Goes::Released, 3);
    assert_eq!(
        counts(&saved),
        [3],
        "nothing was lost, so nobody is asked early"
    );
    assert_eq!(saved.handed_over_by, None, "that was for this server alone");
}

/// The same when the older server speaks another version of the state part, and hands no listeners over.
#[test]
fn the_last_save_counts_without_the_state_part() {
    let saved = upgrade(TAKEOVER_PROTO + 1, save_three, Goes::Released, 3);
    assert_eq!(counts(&saved), [3]);
}

/// The older server saved everything and then went before it could say so.
#[test]
fn the_last_save_counts_without_released() {
    let saved = upgrade(TAKEOVER_PROTO, save_three, Goes::Silently, 3);
    assert_eq!(counts(&saved), [3]);
}

/// The file can be read, but the older server never got to its last save, so a No of the user may be missing.
#[test]
fn an_older_server_that_goes_before_its_last_save_makes_every_pair_ask() {
    let ordinary = |state: &Path, _| save_three_by(state, None);
    let saved = upgrade(TAKEOVER_PROTO, ordinary, Goes::Silently, 3);
    assert!(all_ask(&saved));
}

/// The last save of an upgrade before this one is an older copy too, also when a pid was used again.
#[test]
fn the_last_save_of_another_server_makes_every_pair_ask() {
    let earlier = |state: &Path, by: AgentProcess| {
        let start_ticks = by.start_ticks - 1;
        save_three_by(state, Some(AgentProcess { start_ticks, ..by }));
    };
    let saved = upgrade(TAKEOVER_PROTO, earlier, Goes::Released, 3);
    assert!(all_ask(&saved));
}

/// Older messages are better than none. What the user decided since may be missing, so each pair asks them first.
#[test]
fn messages_that_cannot_be_read_again_stay_as_they_were() {
    let damage = |state: &Path, _| {
        let file = std::fs::read_dir(state)
            .expect("the state folder")
            .map(|e| e.expect("an entry").path())
            .find(|p| p.to_string_lossy().contains("message"))
            .expect("the messages' file");
        std::fs::write(&file, "{").expect("write");
    };
    let saved = upgrade(TAKEOVER_PROTO, damage, Goes::Released, 1);
    assert!(all_ask(&saved));
}
