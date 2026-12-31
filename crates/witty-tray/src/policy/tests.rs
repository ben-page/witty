#![allow(
    clippy::assert_is_empty,
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::items_after_statements
)]
use super::*;
use crate::fixtures::{muted, one, term, tid, with};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use witty_protocol::{
    AttentionView, NotificationView, OccasionView, OverviewTerminal, StatusView, UrgencyView,
};

fn settings() -> NotificationSettings {
    NotificationSettings::default()
}

/// A wall-clock time `ms` milliseconds after the epoch.
fn wall(ms: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(ms)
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
    n.title = title.map(witty_protocol::WireChars::cut);
    n.body = witty_protocol::WireChars::cut(body);
    n
}

/// The ids of closes, in numeric order; a show among them fails the test.
fn close_ids(a: &[NotifyAction]) -> Vec<u32> {
    let mut ids: Vec<u32> = a
        .iter()
        .map(|x| match x {
            NotifyAction::Close(id) => *id,
            NotifyAction::Show { .. } => panic!("a show among the closes: {a:?}"),
        })
        .collect();
    ids.sort_unstable();
    ids
}

mod in_flight;
mod looking;
mod program;
mod questions;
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
        workspace,
        summary,
        body,
        urgency,
        expiry,
    } = &a[0]
    else {
        panic!("{a:?}")
    };
    assert_eq!(*id, tid(1));
    assert_eq!(workspace, "w");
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
fn watched_follows_the_master_switch_and_shows_once() {
    let w = with(term(1, StatusView::NewOutput), |t| {
        t.attention = AttentionView::Watched;
    });
    let mut s = settings();
    s.new_output = true;
    let (mut p, t0) = primed(StatusView::Idle);
    let a = p.on_view(&one(vec![w.clone()]), &s, at(t0, 1));
    assert!(
        matches!(&a[..], [NotifyAction::Show { term, .. }] if *term == tid(1)),
        "{a:?}"
    );
    s.enabled = false;
    let (mut p, t0) = primed(StatusView::Idle);
    assert!(p.on_view(&one(vec![w]), &s, at(t0, 1)).is_empty());
}

#[test]
fn a_terminal_appearing_non_idle_notifies_and_appearing_idle_does_not() {
    let (mut p, t0) = primed(StatusView::Working);
    let a = p.on_view(
        &view_two_status(StatusView::Working, StatusView::NeedsYou),
        &settings(),
        at(t0, 1),
    );
    assert!(
        matches!(&a[..], [NotifyAction::Show { term, .. }] if *term == tid(2)),
        "{a:?}"
    );
    let (mut p, t0) = primed(StatusView::Working);
    assert!(
        p.on_view(
            &view_two_status(StatusView::Working, StatusView::Idle),
            &settings(),
            at(t0, 1),
        )
        .is_empty()
    );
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
    p.pause_until(Some(wall(1000)));
    assert!(p.paused());
    // The end stays set past it, until the service ends the pause at the wall-clock time.
    assert_eq!(p.pause_ends(), Some(wall(1000)));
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
    assert!(!p.paused());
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
fn end_pause_if_due_ends_a_due_pause_and_not_an_early_one() {
    let (mut p, _) = primed(StatusView::Idle);
    assert!(!p.end_pause_if_due(wall(5000)), "no pause: nothing to end");
    p.pause_until(Some(wall(1000)));
    assert!(!p.end_pause_if_due(wall(999)));
    assert!(p.paused());
    assert!(p.end_pause_if_due(wall(1000)), "due at its end");
    assert!(!p.paused());
    assert_eq!(p.pause_ends(), None);
    p.pause_until(Some(wall(1000)));
    assert!(p.end_pause_if_due(wall(2000)), "due after its end");
    assert!(!p.end_pause_if_due(wall(3000)), "ended once");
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
    assert_eq!(close_ids(&p.clear_all()), [3, 4]);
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

fn view_two_status(a: StatusView, b: StatusView) -> OverviewView {
    one(vec![term(1, a), term(2, b)])
}

fn view_two(a: StatusView) -> OverviewView {
    view_two_status(a, StatusView::Working)
}

fn looking() -> impl FnOnce(&mut OverviewTerminal) {
    |t| t.looking = true
}
