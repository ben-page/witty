use super::*;

#[test]
fn withdrawn_while_in_flight_is_closed_on_arrival() {
    // Looked at while the notification was on its way.
    let (mut p, t0) = primed(StatusView::Working);
    let a = p.on_view(
        &one(vec![term(1, StatusView::NeedsYou)]),
        &settings(),
        at(t0, 1),
    );
    assert_eq!(shows(&a).len(), 1);
    let seen = one(vec![with(term(1, StatusView::NeedsYou), looking())]);
    assert!(
        p.on_view(&seen, &settings(), at(t0, 2)).is_empty(),
        "nothing known to close yet"
    );
    assert!(!p.shown(tid(1), 5), "it arrives withdrawn");
    assert_eq!(p.term_of(5), None);

    // Ended while the notification was on its way.
    let (mut p, t0) = primed(StatusView::Working);
    p.on_view(
        &one(vec![term(1, StatusView::NeedsYou)]),
        &settings(),
        at(t0, 1),
    );
    p.on_view(&one(vec![]), &settings(), at(t0, 2));
    assert!(!p.shown(tid(1), 6));

    // Cleared while on its way.
    let (mut p, t0) = primed(StatusView::Working);
    p.on_view(
        &one(vec![term(1, StatusView::NeedsYou)]),
        &settings(),
        at(t0, 1),
    );
    assert!(p.clear_all().is_empty());
    assert!(!p.shown(tid(1), 7));
}

#[test]
fn a_show_decided_after_the_withdrawal_is_kept() {
    let (mut p, t0) = primed(StatusView::Working);
    p.on_view(
        &one(vec![term(1, StatusView::NeedsYou)]),
        &settings(),
        at(t0, 1),
    );
    let seen = one(vec![with(term(1, StatusView::NeedsYou), looking())]);
    p.on_view(&seen, &settings(), at(t0, 2));
    p.on_view(
        &one(vec![term(1, StatusView::NeedsYou)]),
        &settings(),
        at(t0, 3),
    );
    let a = p.on_view(
        &one(vec![term(1, StatusView::Failed)]),
        &settings(),
        at(t0, 4),
    );
    assert_eq!(shows(&a).len(), 1);
    // The service reports in the order it showed them.
    assert!(!p.shown(tid(1), 1), "the first was withdrawn");
    assert!(p.shown(tid(1), 2), "the second came after");
    assert_eq!(p.term_of(2), Some(tid(1)));
}

#[test]
fn a_failed_show_dooms_nothing_later() {
    let (mut p, t0) = primed(StatusView::Working);
    p.on_view(
        &one(vec![term(1, StatusView::NeedsYou)]),
        &settings(),
        at(t0, 1),
    );
    p.show_failed(tid(1));
    let seen = one(vec![with(term(1, StatusView::NeedsYou), looking())]);
    p.on_view(&seen, &settings(), at(t0, 2));
    p.on_view(
        &one(vec![term(1, StatusView::NeedsYou)]),
        &settings(),
        at(t0, 3),
    );
    p.on_view(
        &one(vec![term(1, StatusView::Failed)]),
        &settings(),
        at(t0, 4),
    );
    assert!(
        p.shown(tid(1), 9),
        "nothing was in flight at the withdrawal"
    );
}

#[test]
fn a_show_failed_after_clear_all_dooms_nothing_later() {
    let (mut p, t0) = primed(StatusView::Working);
    p.on_view(
        &one(vec![term(1, StatusView::NeedsYou)]),
        &settings(),
        at(t0, 1),
    );
    assert!(p.clear_all().is_empty());
    p.show_failed(tid(1));
    p.on_view(
        &one(vec![term(1, StatusView::Failed)]),
        &settings(),
        at(t0, 2),
    );
    assert!(p.shown(tid(1), 9), "the cleared show was settled");
}

#[test]
fn abandoned_shows_doom_nothing_later() {
    let (mut p, t0) = primed(StatusView::Working);
    p.on_view(
        &one(vec![term(1, StatusView::NeedsYou)]),
        &settings(),
        at(t0, 1),
    );
    assert!(p.clear_all().is_empty());
    p.abandon_in_flight();
    p.on_view(
        &one(vec![term(1, StatusView::Failed)]),
        &settings(),
        at(t0, 2),
    );
    assert!(p.shown(tid(1), 9));
}
