#![allow(
    clippy::assert_is_empty,
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::items_after_statements
)]
use super::*;
use crate::fixtures::{muted, one, term, tid, with};
use jetty_protocol::{
    AttentionView, NotificationView, OccasionView, OverviewTerminal, StatusView, UrgencyView,
};
use std::time::Duration;

fn settings() -> NotificationSettings {
    NotificationSettings::default()
}

fn at(t0: Instant, ms: u64) -> Instant {
    t0 + Duration::from_millis(ms)
}

fn shows(a: &[NotifyAction]) -> Vec<&NotifyAction> {
    a.iter()
        .filter(|x| matches!(x, NotifyAction::Show { .. }))
        .collect()
}

fn primed(status: StatusView) -> (NotifyPolicy, Instant) {
    let t0 = Instant::now();
    let mut p = NotifyPolicy::new();
    assert!(
        p.on_view(&one(vec![term(1, status)]), &settings(), t0)
            .is_empty()
    );
    (p, t0)
}

fn program(term: u64, title: Option<&str>, body: &str) -> NotificationView {
    let mut n = NotificationView::default();
    n.term = tid(term);
    n.title = title.map(jetty_protocol::WireChars::cut);
    n.body = jetty_protocol::WireChars::cut(body);
    n
}

mod in_flight;
mod program;
mod text;

#[test]
fn first_view_primes_without_notifying() {
    let mut p = NotifyPolicy::new();
    let a = p.on_view(
        &one(vec![term(1, StatusView::NeedsYou)]),
        &settings(),
        Instant::now(),
    );
    assert!(a.is_empty());
}

#[test]
fn transition_into_an_enabled_state_notifies() {
    let (mut p, t0) = primed(StatusView::Working);
    let a = p.on_view(
        &one(vec![term(1, StatusView::NeedsYou)]),
        &settings(),
        at(t0, 10),
    );
    assert_eq!(a.len(), 1);
    let NotifyAction::Show {
        term: id,
        summary,
        body,
        urgency,
        expiry,
    } = &a[0]
    else {
        panic!("{a:?}")
    };
    assert_eq!(*id, tid(1));
    assert_eq!(summary, "t1");
    assert!(body.starts_with("Needs you"), "{body}");
    // Normal urgency, never expiring: it waits until the user looks.
    assert_eq!(*urgency, 1);
    assert_eq!(*expiry, Expiry::Never);
    // Done with `done = false` shows nothing.
    let mut s = settings();
    s.done = false;
    assert!(
        p.on_view(&one(vec![term(1, StatusView::Done)]), &s, at(t0, 20))
            .is_empty()
    );
}

#[test]
fn events_stack() {
    let (mut p, t0) = primed(StatusView::Working);
    let a = p.on_view(
        &one(vec![term(1, StatusView::NeedsYou)]),
        &settings(),
        at(t0, 1),
    );
    assert_eq!(shows(&a).len(), 1);
    p.shown(tid(1), 10);
    assert!(
        p.on_view(
            &one(vec![term(1, StatusView::Working)]),
            &settings(),
            at(t0, 2)
        )
        .is_empty()
    );
    let a = p.on_view(
        &one(vec![term(1, StatusView::Failed)]),
        &settings(),
        at(t0, 3),
    );
    assert_eq!(shows(&a).len(), 1);
    p.shown(tid(1), 11);
    assert_eq!(p.term_of(10), Some(tid(1)));
    assert_eq!(p.term_of(11), Some(tid(1)));
    p.closed(10);
    assert_eq!(p.term_of(10), None);
}

#[test]
fn looking_suppresses_and_never_fires_later() {
    let (mut p, t0) = primed(StatusView::Working);
    let looked = with(term(1, StatusView::NeedsYou), |t| t.looking = true);
    assert!(
        p.on_view(&one(vec![looked]), &settings(), at(t0, 1))
            .is_empty()
    );
    // Looking stops; the state is unchanged, so nothing fires.
    assert!(
        p.on_view(
            &one(vec![term(1, StatusView::NeedsYou)]),
            &settings(),
            at(t0, 2)
        )
        .is_empty()
    );
    // `when = Always` ignores looking.
    let mut s = settings();
    s.when = NotifyWhen::Always;
    let looked = with(term(1, StatusView::Failed), |t| t.looking = true);
    assert_eq!(
        shows(&p.on_view(&one(vec![looked]), &s, at(t0, 3))).len(),
        1
    );
}

#[test]
fn looking_withdraws_all_of_a_terminals_notifications() {
    let (mut p, t0) = primed(StatusView::Working);
    p.on_view(
        &one(vec![term(1, StatusView::NeedsYou)]),
        &settings(),
        at(t0, 1),
    );
    p.shown(tid(1), 5);
    p.on_view(
        &one(vec![term(1, StatusView::Failed)]),
        &settings(),
        at(t0, 2),
    );
    p.shown(tid(1), 6);
    let looked = with(term(1, StatusView::Failed), |t| t.looking = true);
    let mut a = p.on_view(&one(vec![looked]), &settings(), at(t0, 3));
    a.sort_by_key(|x| format!("{x:?}"));
    assert_eq!(a, vec![NotifyAction::Close(5), NotifyAction::Close(6)]);
}

#[test]
fn ended_terminal_withdraws_all() {
    let (mut p, t0) = primed(StatusView::Working);
    p.on_view(
        &one(vec![term(1, StatusView::NeedsYou)]),
        &settings(),
        at(t0, 1),
    );
    p.shown(tid(1), 5);
    let a = p.on_view(
        &one(vec![term(2, StatusView::Idle)]),
        &settings(),
        at(t0, 2),
    );
    assert_eq!(a, vec![NotifyAction::Close(5)]);
}

#[test]
fn muted_never_notifies_watched_always_does() {
    let (mut p, t0) = primed(StatusView::Idle);
    let m = with(term(1, StatusView::NeedsYou), muted());
    assert!(p.on_view(&one(vec![m]), &settings(), at(t0, 1)).is_empty());
    let w = with(term(1, StatusView::NewOutput), |t| {
        t.attention = AttentionView::Watched;
    });
    let a = p.on_view(&one(vec![w]), &settings(), at(t0, 2));
    let NotifyAction::Show { body, .. } = &a[0] else {
        panic!("{a:?}")
    };
    assert!(body.starts_with("New output"), "{body}");
    // Normal with the switch off stays quiet.
    let n = term(1, StatusView::Working);
    assert!(p.on_view(&one(vec![n]), &settings(), at(t0, 3)).is_empty());
}

#[test]
fn only_needs_you_never_expires() {
    let (mut p, t0) = primed(StatusView::Working);
    let a = p.on_view(
        &one(vec![term(1, StatusView::Done)]),
        &settings(),
        at(t0, 10),
    );
    assert!(
        matches!(
            &a[..],
            [NotifyAction::Show {
                expiry: Expiry::ServiceDefault,
                urgency: 1,
                ..
            }]
        ),
        "{a:?}"
    );
    let v = one(vec![term(1, StatusView::Done)]);
    let a = p.on_program(&program(1, None, "x"), &v, &settings(), at(t0, 20));
    assert!(
        matches!(
            &a[..],
            [NotifyAction::Show {
                expiry: Expiry::ServiceDefault,
                ..
            }]
        ),
        "{a:?}"
    );
}

#[test]
fn pause_drops_events_and_resume_restores() {
    let (mut p, t0) = primed(StatusView::Idle);
    p.pause_until(Some(at(t0, 1000)));
    assert!(p.paused(at(t0, 500)));
    assert!(!p.paused(at(t0, 1000)));
    // The end stays set past it, for the service to wake at and resume.
    assert_eq!(p.pause_ends(), Some(at(t0, 1000)));
    let a = p.on_view(
        &one(vec![term(1, StatusView::NeedsYou)]),
        &settings(),
        at(t0, 500),
    );
    assert!(a.is_empty());
    let v = one(vec![term(1, StatusView::NeedsYou)]);
    assert!(
        p.on_program(&program(1, None, "x"), &v, &settings(), at(t0, 500))
            .is_empty()
    );
    // The consumed event is not replayed on resume.
    p.pause_until(None);
    assert!(!p.paused(at(t0, 500)));
    assert_eq!(p.pause_ends(), None);
    assert!(p.on_view(&v, &settings(), at(t0, 600)).is_empty());
    let a = p.on_view(
        &one(vec![term(1, StatusView::Failed)]),
        &settings(),
        at(t0, 700),
    );
    assert_eq!(shows(&a).len(), 1);
}

#[test]
fn clear_all_closes_everything() {
    let (mut p, t0) = primed(StatusView::Working);
    p.on_view(
        &one(vec![term(1, StatusView::NeedsYou)]),
        &settings(),
        at(t0, 1),
    );
    p.shown(tid(1), 3);
    p.shown(tid(2), 4);
    let mut a = p.clear_all();
    a.sort_by_key(|x| format!("{x:?}"));
    assert_eq!(a, vec![NotifyAction::Close(3), NotifyAction::Close(4)]);
    assert!(p.clear_all().is_empty());
}

#[test]
fn disabled_notifies_nothing() {
    let (mut p, t0) = primed(StatusView::Working);
    let mut s = settings();
    s.enabled = false;
    assert!(
        p.on_view(&one(vec![term(1, StatusView::NeedsYou)]), &s, at(t0, 1))
            .is_empty()
    );
    let v = one(vec![term(1, StatusView::NeedsYou)]);
    assert!(
        p.on_program(&program(1, Some("a"), "b"), &v, &s, at(t0, 1))
            .is_empty()
    );
}
#[test]
fn look_edge_withdraws_even_when_always() {
    let (mut p, t0) = primed(StatusView::Working);
    let mut s = settings();
    s.when = NotifyWhen::Always;
    p.on_view(&one(vec![term(1, StatusView::NeedsYou)]), &s, at(t0, 1));
    p.shown(tid(1), 5);
    let looked = with(term(1, StatusView::NeedsYou), |t| t.looking = true);
    assert_eq!(
        p.on_view(&one(vec![looked.clone()]), &s, at(t0, 2)),
        vec![NotifyAction::Close(5)]
    );
    assert!(p.on_view(&one(vec![looked]), &s, at(t0, 3)).is_empty());
}

#[test]
fn always_occasion_survives_until_the_user_looks_again() {
    let (mut p, t0) = primed(StatusView::Idle);
    let looked = one(vec![with(term(1, StatusView::Idle), |t| t.looking = true)]);
    // Looking before the notification arrives: no edge later while it stays looked at.
    p.on_view(&looked, &settings(), at(t0, 1));
    let mut n = program(1, Some("a"), "b");
    n.occasion = Some(OccasionView::Always);
    assert_eq!(p.on_program(&n, &looked, &settings(), at(t0, 2)).len(), 1);
    p.shown(tid(1), 8);
    assert!(p.on_view(&looked, &settings(), at(t0, 3)).is_empty());
    assert_eq!(p.term_of(8), Some(tid(1)));
    // Look away, then back: withdrawn.
    assert!(
        p.on_view(
            &one(vec![term(1, StatusView::Idle)]),
            &settings(),
            at(t0, 4)
        )
        .is_empty()
    );
    assert_eq!(
        p.on_view(&looked, &settings(), at(t0, 5)),
        vec![NotifyAction::Close(8)]
    );
}
fn view_two_status(a: StatusView, b: StatusView) -> OverviewView {
    one(vec![term(1, a), term(2, b)])
}

fn view_two(a: StatusView) -> OverviewView {
    view_two_status(a, StatusView::Working)
}

fn looking() -> impl FnOnce(&mut OverviewTerminal) {
    |t| t.looking = true
}
