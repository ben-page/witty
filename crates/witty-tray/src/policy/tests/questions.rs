//! An agent that asks the user about its messages: one notification for each question, whatever else its program
//! says about it.
use super::*;
use witty_protocol::{AgentView, OverviewView, WireName};

/// Terminal 1 with `status`, whose agent asks question `asks` about Level map.
fn asker(status: StatusView, asks: Option<u64>) -> OverviewTerminal {
    let mut t = term(1, status);
    let mut agent = AgentView::default();
    agent.messages.asking = asks.map(|_| WireName::cut("Level map"));
    agent.messages.question = asks.unwrap_or_default();
    t.view.agent = Some(agent);
    t
}

fn view(status: StatusView, asks: Option<u64>) -> OverviewView {
    one(vec![asker(status, asks)])
}

/// How many notifications `p` shows for each view, given with when it comes.
fn counts(
    p: &mut NotifyPolicy,
    s: &NotificationSettings,
    t0: Instant,
    views: &[(u64, StatusView, Option<u64>)],
) -> Vec<usize> {
    let shown = views
        .iter()
        .map(|&(ms, status, asks)| shows(&p.on_view(&view(status, asks), s, at(t0, ms))).len());
    shown.collect()
}

#[test]
fn a_question_notifies_once_and_opens_its_terminal() {
    let (mut p, t0) = primed(StatusView::Working);
    let a = p.on_view(&view(StatusView::Working, Some(1)), &settings(), at(t0, 10));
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
        (20, StatusView::Working, Some(1)),
        (30, StatusView::Working, None),
    ];
    assert_eq!(counts(&mut p, &settings(), t0, &views), [0, 0]);
    // The next question is another one.
    let next = [(9000, StatusView::Working, Some(2))];
    assert_eq!(counts(&mut p, &settings(), t0, &next), [1]);
}

#[test]
fn a_question_follows_the_needs_you_setting() {
    let mut off = settings();
    off.needs_you = false;
    let ask = [(10, StatusView::Working, Some(1))];
    let (mut p, t0) = primed(StatusView::Working);
    assert_eq!(counts(&mut p, &off, t0, &ask), [0]);

    let mut disabled = settings();
    disabled.enabled = false;
    let (mut p, t0) = primed(StatusView::Working);
    assert_eq!(counts(&mut p, &disabled, t0, &ask), [0]);

    let of = |change: fn(&mut OverviewTerminal), s: &NotificationSettings| {
        let (mut p, t0) = primed(StatusView::Working);
        let mut t = asker(StatusView::Working, Some(1));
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
        (0, StatusView::Working, Some(1)),
        (6000, StatusView::NeedsYou, Some(1)),
        (6100, StatusView::Working, Some(1)),
        (7000, StatusView::NeedsYou, Some(1)),
        (9000, StatusView::Working, None),
        (9500, StatusView::NeedsYou, None),
        (9600, StatusView::Working, None),
        // Later it needs the user for something else.
        (15000, StatusView::NeedsYou, None),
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
    let open = view(StatusView::Working, Some(1));
    assert_eq!(shows(&p.on_view(&open, &settings(), at(t0, 0))).len(), 1);
    assert_eq!(p.on_program(&says, &open, &settings(), at(t0, 6000)), []);
    let ended = view(StatusView::Working, None);
    assert_eq!(p.on_view(&ended, &settings(), at(t0, 8000)), []);
    assert_eq!(p.on_program(&says, &ended, &settings(), at(t0, 9000)), []);
    let later = p.on_program(&says, &ended, &settings(), at(t0, 10_100));
    assert_eq!(shows(&later).len(), 1);

    // Before the question's.
    let (mut p, t0) = primed(StatusView::Working);
    let first = p.on_program(&says, &ended, &settings(), at(t0, 0));
    assert_eq!(shows(&first).len(), 1);
    assert_eq!(p.on_view(&open, &settings(), at(t0, 500)), []);
    let views = [(6000, StatusView::NeedsYou, Some(1))];
    assert_eq!(counts(&mut p, &settings(), t0, &views), [0]);
}

/// A terminal that already waited for the user asks them something new.
#[test]
fn a_question_of_a_terminal_that_needs_you_notifies() {
    let (mut p, t0) = primed(StatusView::NeedsYou);
    let views = [(10, StatusView::NeedsYou, Some(1))];
    assert_eq!(counts(&mut p, &settings(), t0, &views), [1]);
}

/// The user was looking when it asked and is not when the agent says that it waits: they are told then, once.
#[test]
fn a_question_not_notified_yet_is_with_the_agents_word() {
    let (mut p, t0) = primed(StatusView::Working);
    let mut looked_at = asker(StatusView::Working, Some(1));
    looked_at.looking = true;
    assert_eq!(p.on_view(&one(vec![looked_at]), &settings(), at(t0, 0)), []);
    let views = [
        (3000, StatusView::Working, Some(1)),
        (6000, StatusView::NeedsYou, Some(1)),
        (6100, StatusView::Working, Some(1)),
        (7000, StatusView::NeedsYou, Some(1)),
    ];
    assert_eq!(counts(&mut p, &settings(), t0, &views), [0, 1, 0, 0]);
}

#[test]
fn a_question_already_open_in_the_first_view_does_not_notify() {
    let mut p = NotifyPolicy::new();
    let t0 = Instant::now();
    let views = [
        (0, StatusView::Working, Some(1)),
        (6000, StatusView::NeedsYou, Some(1)),
    ];
    assert_eq!(counts(&mut p, &settings(), t0, &views), [0, 0]);
}

/// An agent asks about two others at once, and the view has the older question; or the next one starts between two views.
#[test]
fn a_question_that_takes_the_place_of_another_notifies() {
    let (mut p, t0) = primed(StatusView::Working);
    let views = [
        (0, StatusView::Working, Some(1)),
        (500, StatusView::Working, Some(2)),
        (600, StatusView::Working, Some(2)),
        (6500, StatusView::NeedsYou, Some(2)),
    ];
    assert_eq!(counts(&mut p, &settings(), t0, &views), [1, 1, 0, 0]);
}

/// Behind the shell the agent is in no view, so its question is not either; it is the same one when the agent is back.
#[test]
fn a_question_that_comes_back_with_its_agent_is_no_new_one() {
    let (mut p, t0) = primed(StatusView::Working);
    let views = [
        (0, StatusView::Working, Some(1)),
        (5000, StatusView::Idle, None),
        (60_000, StatusView::Working, Some(1)),
        (66_000, StatusView::NeedsYou, Some(1)),
        (70_000, StatusView::Working, None),
        (80_000, StatusView::Working, Some(2)),
    ];
    assert_eq!(counts(&mut p, &settings(), t0, &views), [1, 0, 0, 0, 0, 1]);
}

/// The user answers and turns to something else, and at once the agent needs them for another reason.
#[test]
fn what_an_agent_needs_after_an_answer_the_user_gave_notifies() {
    let ends = |looking: bool, when: NotifyWhen| {
        let mut s = settings();
        s.when = when;
        let (mut p, t0) = primed(StatusView::Working);
        p.on_view(&view(StatusView::Working, Some(1)), &s, at(t0, 0));
        let mut t = asker(StatusView::Working, None);
        t.looking = looking;
        p.on_view(&one(vec![t]), &s, at(t0, 5000));
        let needs = p.on_view(&view(StatusView::NeedsYou, None), &s, at(t0, 6000));
        shows(&needs).len()
    };
    assert_eq!(ends(true, NotifyWhen::Unfocused), 1);
    assert_eq!(
        ends(false, NotifyWhen::Unfocused),
        0,
        "nobody answered it there"
    );
    assert_eq!(
        ends(true, NotifyWhen::Always),
        0,
        "looking says nothing then"
    );
}
