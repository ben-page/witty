//! The invariants through a long mixed run.

use super::*;

/// A dialog on screen: its question, its terminal and its process.
type Shown = (QuestionId, TerminalId, AgentProcess);

const NO_ANSWER: Answer = Answer::Withdrawn(Withdrawal::Unanswered);

/// Every operation in a fixed pseudo-random order, with the clock jumping both ways.
#[test]
fn any_order_of_calls_keeps_the_mailbox_whole() {
    let mut rng = 7_u64;
    let mut pick = move |n: u64| {
        rng = rng
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (rng >> 33) % n
    };
    let mut m = Mailbox::new(2);
    // What the test itself knows to be on screen.
    let mut screen: Vec<Shown> = Vec::new();
    let (mut guarded, mut late_stops) = (0, 0);
    for step in 0..25_000 {
        let now = UnixMillis([0, 4_000, 9_000, u64::MAX][usize::try_from(pick(4)).unwrap()]);
        // Half the time where a dialog is, if there is one.
        let t = match screen.first() {
            Some((_, at, _)) if pick(2) == 0 => at.get(),
            _ => 1 + pick(4),
        };
        let known: Vec<PartyId> = m.parties.keys().copied().collect();
        let party = |pick: &mut dyn FnMut(u64) -> u64| {
            let n = u64::try_from(known.len()).unwrap() + 1;
            let i = usize::try_from(pick(n)).unwrap();
            known.get(i).copied().unwrap_or(PartyId::from(9_999))
        };
        let (a, b) = (party(&mut pick), party(&mut pick));
        match pick(24) {
            0..=2 => {
                let pid = u32::try_from(pick(6)).unwrap();
                let session = ["", "s-1", "s-2", "s-3", "s-4"][usize::try_from(pick(5)).unwrap()];
                let new = (pid != 0).then(|| process(pid));
                screen.retain(|s| still_shown(&m, s, term(t), new));
                let id = m.agent_seen(seen(t, "Agent", pid, session), now);
                assert_eq!(m.party_at(term(t)).map(|p| p.id), Some(id));
            }
            3 => {
                let was = m.party_at(term(t)).cloned();
                m.agent_left(term(t));
                // Often only a gap in what Witty sees.
                if let Some(p) = was
                    && pick(4) > 0
                {
                    screen.retain(|s| still_shown(&m, s, term(t), p.process));
                    let again = SeenAgent {
                        session: p.session,
                        process: p.process,
                        ..seen(t, "Agent", 0, "")
                    };
                    m.agent_seen(again, now);
                }
            }
            4 if step % 3 == 0 => {
                m.terminal_closed(term(t), now);
                screen.retain(|(_, at, _)| *at != term(t));
                assert!(m.party_at(term(t)).is_none());
            }
            5 => guarded += u32::from(press(&mut m, &screen, t, pick(2) == 0, now)),
            6 => {
                let read = ids(&m.read(a));
                if pick(2) == 0 {
                    m.read_lost(&read, now);
                }
            }
            7 => {
                m.due_notices(now, |_| true);
                assert!(
                    m.next_due(|_| true)
                        .is_none_or(|d| d.0 <= now.0.saturating_add(5_000))
                );
            }
            8 if !screen.is_empty() => {
                let answer =
                    [Answer::Continue, Answer::Stop, NO_ANSWER][usize::try_from(pick(3)).unwrap()];
                let i = usize::try_from(pick(u64::try_from(screen.len()).unwrap())).unwrap();
                late_stops += u32::from(answer_dialog(&mut m, screen.remove(i).0, answer, now));
            }
            9 => m.wake_failed(a, &ids(m.messages()), "no", now),
            10 if step % 5 == 0 => m.set_pair_stopped(a, b, pick(3) == 0),
            11 if step % 50 == 0 => {
                m = Mailbox::restore(m.saved(), 2);
                m.keep_terminals(|t| t.get() % 2 == 0);
                screen.clear();
            }
            12 => {
                if let Some(id) = m.messages().last().map(|m| m.id) {
                    let _ = m.reply(a, id, "re".into(), now);
                }
            }
            _ => {
                let open = |t| m.party_at(term(t)).map(|p| p.id);
                if let (Some(a), Some(b)) = (open(t), open(1 + pick(4)))
                    && let Ok(SendOutcome::Ask(q)) = m.send(a, b, "hi".into(), now)
                    && let Some(p) = m.party(a).unwrap().process
                {
                    screen.push((q.id, term(t), p));
                }
            }
        }
        if step % 10 == 0 {
            check(&m);
        }
    }
    assert_eq!(m.messages().len(), 500, "the walk reached the cap");
    assert!(guarded > 10 && late_stops > 5, "{guarded}, {late_stops}");
}

/// Presses a key in terminal `t`. With a dialog on screen there, no count and no stop may change; true
/// if the key was Enter then.
fn press(m: &mut Mailbox, screen: &[Shown], t: u64, enter: bool, now: UnixMillis) -> bool {
    let before: Vec<Pair> = m.pairs().copied().collect();
    m.user_typed(term(t), enter, now);
    let guarded = screen.iter().any(|(_, at, _)| *at == term(t));
    if guarded {
        assert_eq!(m.pairs().copied().collect::<Vec<_>>(), before);
    }
    guarded && enter
}

/// Answers a dialog that is on screen: No always stops the pair. True for a No after its message had
/// failed.
fn answer_dialog(m: &mut Mailbox, q: QuestionId, answer: Answer, now: UnixMillis) -> bool {
    let late = m.questions().all(|open| open.id != q);
    let dialog = m.dialogs.iter().find(|d| d.id == q).expect("a record");
    let (from, to) = (dialog.from, dialog.to);
    let answered = m.answer(q, answer, now);
    if answer != Answer::Stop {
        return false;
    }
    assert_eq!(answered, Ok(None));
    let stopped = |p: &Pair| p.has(from) && p.has(to) && p.stopped.is_some();
    assert!(from == to || m.pairs().any(stopped));
    late
}

/// Whether a dialog in terminal `s.1` of process `s.2` is surely still on screen once an agent is seen
/// in `t`: no other process is there, and the session of one that isn't seen now can't have moved.
fn still_shown(m: &Mailbox, s: &Shown, t: TerminalId, new: Option<AgentProcess>) -> bool {
    let (_, at, shown_by) = *s;
    if at == t {
        new.is_none_or(|p| p == shown_by)
    } else {
        m.party_at(at).is_some_and(|p| p.process == Some(shown_by))
    }
}

fn check(m: &Mailbox) {
    let saved = m.saved();
    assert!(saved.messages.len() <= MAX_KEPT_MESSAGES);
    assert!(saved.messages.is_sorted_by(|a, b| a.id < b.id));
    let mut marked = m.announced_again.iter();
    assert!(marked.all(|id| m.message(*id).is_some()), "marks go too");
    let held = saved
        .messages
        .iter()
        .filter(|m| m.state == Delivery::NotSent);
    assert_eq!(held.count(), m.questions().count());
    let asked: Vec<_> = m.questions().collect();
    assert!(asked.iter().all(|q| m.is_open(q.from)));
    let between: BTreeSet<_> = asked.iter().map(|q| pair::key(q.from, q.to)).collect();
    assert_eq!(between.len(), asked.len(), "one question for a pair");
    for d in &m.dialogs {
        assert!(m.party(d.from).is_some() && m.party(d.to).is_some());
    }
    for (id, e) in &m.parties {
        let twins = m
            .open_parties()
            .filter(|p| p.session.is_some())
            .filter(|p| p.adapter == e.party.adapter && p.session == e.party.session);
        assert!(m.is_open(*id) || twins.count() != 1, "joined at once");
    }
    for message in &saved.messages {
        assert!(m.party(message.to).is_some());
        if let Sender::Agent(p) = message.from {
            assert!(m.party(p).is_some());
        }
    }
    for pair in &saved.pairs {
        assert!(pair.a < pair.b && m.party(pair.a).is_some() && m.party(pair.b).is_some());
    }
    let open: Vec<_> = m.open_parties().map(|p| p.terminal).collect();
    let distinct: BTreeSet<_> = open.iter().collect();
    assert!(!open.contains(&None) && distinct.len() == open.len());
    let mut restored = saved.clone();
    // A dialog is not saved, so an agent that only a dialog still names goes with it.
    let named = |id: PartyId| {
        let in_messages = saved
            .messages
            .iter()
            .any(|m| m.to == id || m.from == Sender::Agent(id));
        in_messages || saved.pairs.iter().any(|p| p.has(id))
    };
    restored.parties.retain(|p| {
        let in_dialog = m.dialogs.iter().any(|d| d.from == p.id || d.to == p.id);
        !in_dialog || m.is_open(p.id) || p.terminal.is_some() || named(p.id)
    });
    for message in &mut restored.messages {
        if message.state == Delivery::NotSent {
            message.state = Delivery::Failed(Undelivered::Unanswered);
        }
    }
    assert_eq!(Mailbox::restore(saved, 3).saved(), restored);
}
