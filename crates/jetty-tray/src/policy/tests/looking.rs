use super::*;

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
    let a = p.on_view(&one(vec![looked]), &settings(), at(t0, 3));
    assert_eq!(close_ids(&a), [5, 6]);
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
