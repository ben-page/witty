//! An agent that asks the user about its messages: one notification for each question, whatever else its program
//! says about it.
use super::*;
use witty_protocol::{AgentView, OverviewView, WireName};

/// Terminal 1 with `status`, whose agent asks about Level map if `asks`.
fn asker(status: StatusView, asks: bool) -> OverviewTerminal {
    let mut t = term(1, status);
    let mut agent = AgentView::default();
    agent.messages.asking = asks.then(|| WireName::cut("Level map"));
    t.view.agent = Some(agent);
    t
}

fn view(status: StatusView, asks: bool) -> OverviewView {
    one(vec![asker(status, asks)])
}

/// How many notifications `p` shows for each view, given with when it comes.
fn counts(
    p: &mut NotifyPolicy,
    s: &NotificationSettings,
    t0: Instant,
    views: &[(u64, StatusView, bool)],
) -> Vec<usize> {
    let shown = views
        .iter()
        .map(|&(ms, status, asks)| shows(&p.on_view(&view(status, asks), s, at(t0, ms))).len());
    shown.collect()
}

#[test]
fn a_question_notifies_once_and_opens_its_terminal() {
    let (mut p, t0) = primed(StatusView::Working);
    let a = p.on_view(&view(StatusView::Working, true), &settings(), at(t0, 10));
    let [
        NotifyAction::Show {
            term: id,
            summary,
            body,
            urgency,
            expiry,
            ..
        },
    ] = &a[..]
    else {
        panic!("{a:?}")
    };
    assert_eq!((*id, summary.as_str()), (tid(1), "t1"));
    assert!(body.starts_with("Needs you"), "{body}");
    assert!(body.contains("Asks: keep messaging Level map?"), "{body}");
    assert_eq!((*urgency, *expiry), (1, Expiry::Never));
    p.shown(tid(1), 7);
    assert_eq!(p.term_of(7), Some(tid(1)), "a click opens the terminal");

    let views = [
        (20, StatusView::Working, true),
        (30, StatusView::Working, false),
    ];
    assert_eq!(counts(&mut p, &settings(), t0, &views), [0, 0]);
    // The next question is another one.
    let next = [(9000, StatusView::Working, true)];
    assert_eq!(counts(&mut p, &settings(), t0, &next), [1]);
}

#[test]
fn a_question_follows_the_needs_you_setting() {
    let mut off = settings();
    off.needs_you = false;
    let ask = [(10, StatusView::Working, true)];
    let (mut p, t0) = primed(StatusView::Working);
    assert_eq!(counts(&mut p, &off, t0, &ask), [0]);

    let mut disabled = settings();
    disabled.enabled = false;
    let (mut p, t0) = primed(StatusView::Working);
    assert_eq!(counts(&mut p, &disabled, t0, &ask), [0]);

    let of = |change: fn(&mut OverviewTerminal), s: &NotificationSettings| {
        let (mut p, t0) = primed(StatusView::Working);
        let mut t = asker(StatusView::Working, true);
        change(&mut t);
        shows(&p.on_view(&one(vec![t]), s, at(t0, 10))).len()
    };
    assert_eq!(of(|t| t.attention = AttentionView::Muted, &settings()), 0);
    assert_eq!(of(|t| t.attention = AttentionView::Watched, &off), 1);
    assert_eq!(of(|t| t.looking = true, &settings()), 0);
    let mut always = settings();
    always.when = NotifyWhen::Always;
    assert_eq!(of(|t| t.looking = true, &always), 1);
}

/// While its question is open Claude Code reports that it waits for the user, some seconds in and again at the end.
#[test]
fn what_the_agent_says_of_its_question_is_no_second_notification() {
    let (mut p, t0) = primed(StatusView::Working);
    let views = [
        (0, StatusView::Working, true),
        (6000, StatusView::NeedsYou, true),
        (6100, StatusView::Working, true),
        (7000, StatusView::NeedsYou, true),
        (9000, StatusView::Working, false),
        (9500, StatusView::NeedsYou, false),
        (9600, StatusView::Working, false),
        // Later it needs the user for something else.
        (15000, StatusView::NeedsYou, false),
    ];
    assert_eq!(
        counts(&mut p, &settings(), t0, &views),
        [1, 0, 0, 0, 0, 0, 0, 1]
    );
}

#[test]
fn a_programs_own_notification_of_its_question_is_the_same_event() {
    let says = program(1, Some("Claude Code"), "Claude Code needs your input");
    // After the question's, however late, and just after its end.
    let (mut p, t0) = primed(StatusView::Working);
    let open = view(StatusView::Working, true);
    assert_eq!(shows(&p.on_view(&open, &settings(), at(t0, 0))).len(), 1);
    assert_eq!(p.on_program(&says, &open, &settings(), at(t0, 6000)), []);
    let ended = view(StatusView::Working, false);
    assert_eq!(p.on_view(&ended, &settings(), at(t0, 8000)), []);
    assert_eq!(p.on_program(&says, &ended, &settings(), at(t0, 9000)), []);
    let later = p.on_program(&says, &ended, &settings(), at(t0, 10_100));
    assert_eq!(shows(&later).len(), 1);

    // Before the question's.
    let (mut p, t0) = primed(StatusView::Working);
    let first = p.on_program(&says, &ended, &settings(), at(t0, 0));
    assert_eq!(shows(&first).len(), 1);
    assert_eq!(p.on_view(&open, &settings(), at(t0, 500)), []);
    let views = [(6000, StatusView::NeedsYou, true)];
    assert_eq!(counts(&mut p, &settings(), t0, &views), [0]);
}

/// A terminal that already waited for the user asks them something new.
#[test]
fn a_question_of_a_terminal_that_needs_you_notifies() {
    let (mut p, t0) = primed(StatusView::NeedsYou);
    let views = [(10, StatusView::NeedsYou, true)];
    assert_eq!(counts(&mut p, &settings(), t0, &views), [1]);
}

/// The user was looking when it asked and is not when the agent says that it waits: they are told then, once.
#[test]
fn a_question_not_notified_yet_is_with_the_agents_word() {
    let (mut p, t0) = primed(StatusView::Working);
    let mut looked_at = asker(StatusView::Working, true);
    looked_at.looking = true;
    assert_eq!(p.on_view(&one(vec![looked_at]), &settings(), at(t0, 0)), []);
    let views = [
        (3000, StatusView::Working, true),
        (6000, StatusView::NeedsYou, true),
        (6100, StatusView::Working, true),
        (7000, StatusView::NeedsYou, true),
    ];
    assert_eq!(counts(&mut p, &settings(), t0, &views), [0, 1, 0, 0]);
}

#[test]
fn a_question_already_open_in_the_first_view_does_not_notify() {
    let mut p = NotifyPolicy::new();
    let t0 = Instant::now();
    let views = [
        (0, StatusView::Working, true),
        (6000, StatusView::NeedsYou, true),
    ];
    assert_eq!(counts(&mut p, &settings(), t0, &views), [0, 0]);
}
