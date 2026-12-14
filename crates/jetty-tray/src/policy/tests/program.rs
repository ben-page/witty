use super::*;

#[test]
fn program_notification_shows_with_its_title() {
    let (mut p, t0) = primed(StatusView::Working);
    let v = one(vec![term(1, StatusView::Working)]);
    let a = p.on_program(&program(1, Some("Build"), "ok"), &v, &settings(), t0);
    let NotifyAction::Show {
        summary,
        body,
        urgency,
        ..
    } = &a[0]
    else {
        panic!("{a:?}")
    };
    assert_eq!(summary, "Build");
    assert_eq!(body, "ok\nw");
    assert_eq!(*urgency, 1);
    let a = p.on_program(&program(1, None, "x"), &v, &settings(), t0);
    let NotifyAction::Show { summary, .. } = &a[0] else {
        panic!("{a:?}")
    };
    assert_eq!(summary, "t1");
}

#[test]
fn program_respects_mute_looking_and_setting() {
    let (mut p, t0) = primed(StatusView::Idle);
    let n = program(1, Some("a"), "b");
    let m = one(vec![with(term(1, StatusView::Idle), muted())]);
    assert!(p.on_program(&n, &m, &settings(), t0).is_empty());
    let l = one(vec![with(term(1, StatusView::Idle), |t| t.looking = true)]);
    assert!(p.on_program(&n, &l, &settings(), t0).is_empty());
    let mut s = settings();
    s.when = NotifyWhen::Always;
    assert_eq!(p.on_program(&n, &l, &s, t0).len(), 1);
    let plain = one(vec![term(1, StatusView::Idle)]);
    let mut s = settings();
    s.program = false;
    assert!(p.on_program(&n, &plain, &s, t0).is_empty());
    // Unknown terminal: held for a view that has it, nothing shown now.
    assert!(
        p.on_program(&program(9, None, "x"), &plain, &settings(), t0)
            .is_empty()
    );
}

#[test]
fn program_always_overrides_looking() {
    let (mut p, t0) = primed(StatusView::Idle);
    let l = one(vec![with(term(1, StatusView::Idle), |t| t.looking = true)]);
    let mut n = program(1, Some("a"), "b");
    n.occasion = Some(OccasionView::Always);
    assert_eq!(p.on_program(&n, &l, &settings(), t0).len(), 1);
    for o in [OccasionView::Unfocused, OccasionView::Invisible] {
        n.occasion = Some(o);
        assert!(p.on_program(&n, &l, &settings(), t0).is_empty());
    }
    // Still never for a muted terminal.
    n.occasion = Some(OccasionView::Always);
    let m = one(vec![with(term(1, StatusView::Idle), muted())]);
    assert!(p.on_program(&n, &m, &settings(), t0).is_empty());
}

#[test]
fn program_urgency_maps() {
    let (mut p, t0) = primed(StatusView::Idle);
    let v = one(vec![term(1, StatusView::Idle)]);
    let mut got = Vec::new();
    for u in [
        Some(UrgencyView::Low),
        Some(UrgencyView::Normal),
        None,
        Some(UrgencyView::Critical),
    ] {
        let mut n = program(1, Some("a"), "b");
        n.urgency = u;
        let a = p.on_program(&n, &v, &settings(), t0);
        let NotifyAction::Show { urgency, .. } = &a[0] else {
            panic!("{a:?}")
        };
        got.push(*urgency);
    }
    assert_eq!(got, [0, 1, 1, 2]);
}

#[test]
fn program_then_needs_you_is_one_notification() {
    for (gap, expect) in [(1000, 1), (3000, 2)] {
        let (mut p, t0) = primed(StatusView::Working);
        let v = one(vec![term(1, StatusView::Working)]);
        let mut n = program(1, Some("a"), "b");
        n.occasion = None;
        let mut total = shows(&p.on_program(&n, &v, &settings(), t0)).len();
        let a = p.on_view(
            &one(vec![term(1, StatusView::NeedsYou)]),
            &settings(),
            at(t0, gap),
        );
        total += shows(&a).len();
        assert_eq!(total, expect, "gap {gap}");
    }
}

#[test]
fn program_suppresses_one_needs_you_only() {
    let (mut p, t0) = primed(StatusView::Working);
    let v = view_two(StatusView::Working);
    assert_eq!(
        p.on_program(&program(1, Some("a"), "b"), &v, &settings(), t0)
            .len(),
        1
    );
    // Another terminal's Needs-you is not covered.
    let a = p.on_view(
        &view_two_status(StatusView::Working, StatusView::NeedsYou),
        &settings(),
        at(t0, 400),
    );
    assert_eq!(shows(&a).len(), 1);
    // This terminal's first Needs-you is; the next is not.
    let a = p.on_view(
        &view_two_status(StatusView::NeedsYou, StatusView::NeedsYou),
        &settings(),
        at(t0, 500),
    );
    assert!(shows(&a).is_empty());
    p.on_view(
        &view_two_status(StatusView::Working, StatusView::NeedsYou),
        &settings(),
        at(t0, 1000),
    );
    let a = p.on_view(
        &view_two_status(StatusView::NeedsYou, StatusView::NeedsYou),
        &settings(),
        at(t0, 1500),
    );
    assert_eq!(shows(&a).len(), 1);
}

#[test]
fn a_program_notification_before_its_terminal_is_held() {
    let n = program(2, Some("Build"), "ok");
    let early = one(vec![term(1, StatusView::Working)]);
    let hold = |p: &mut NotifyPolicy, n: &NotificationView, t: Instant| {
        assert!(p.on_program(n, &early, &settings(), t).is_empty());
    };
    let is_build = |a: &[NotifyAction]| {
        matches!(a, [NotifyAction::Show { term, summary, .. }]
            if *term == tid(2) && summary == "Build")
    };
    // The next view has the terminal: it shows.
    let (mut p, t0) = primed(StatusView::Working);
    hold(&mut p, &n, t0);
    let a = p.on_view(&view_two(StatusView::Working), &settings(), at(t0, 1000));
    assert!(is_build(&a), "{a:?}");
    // The same view brings its Needs-you: still one notification.
    let (mut p, t0) = primed(StatusView::Working);
    hold(&mut p, &n, t0);
    let a = p.on_view(
        &view_two_status(StatusView::Working, StatusView::NeedsYou),
        &settings(),
        at(t0, 1000),
    );
    assert!(is_build(&a), "{a:?}");
    // Still absent at the next view: dropped, and not shown by a later one.
    let (mut p, t0) = primed(StatusView::Working);
    hold(&mut p, &n, t0);
    assert!(p.on_view(&early, &settings(), at(t0, 500)).is_empty());
    assert!(
        p.on_view(&view_two(StatusView::Working), &settings(), at(t0, 1000))
            .is_empty()
    );
    // Too old by the view.
    let (mut p, t0) = primed(StatusView::Working);
    hold(&mut p, &n, t0);
    assert!(
        p.on_view(
            &view_two(StatusView::Working),
            &settings(),
            t0 + PROGRAM_WINDOW
        )
        .is_empty()
    );
    // At most eight are held: the oldest goes.
    let (mut p, t0) = primed(StatusView::Working);
    for i in 0..9 {
        hold(&mut p, &program(2, Some(&i.to_string()), "ok"), at(t0, i));
    }
    let a = p.on_view(&view_two(StatusView::Working), &settings(), at(t0, 1000));
    let got: Vec<&str> = a
        .iter()
        .map(|x| match x {
            NotifyAction::Show { summary, .. } => summary.as_str(),
            NotifyAction::Close(_) => panic!("{a:?}"),
        })
        .collect();
    assert_eq!(got, ["1", "2", "3", "4", "5", "6", "7", "8"]);
    // Paused at the view: dropped.
    let (mut p, t0) = primed(StatusView::Working);
    hold(&mut p, &n, t0);
    p.pause_until(Some(wall(1500)));
    assert!(
        p.on_view(&view_two(StatusView::Working), &settings(), at(t0, 1000))
            .is_empty()
    );
    p.pause_until(None);
    assert!(
        p.on_view(&view_two(StatusView::Working), &settings(), at(t0, 1200))
            .is_empty()
    );
    // Raised during a pause that ends before the view: never held, so never shown.
    let (mut p, t0) = primed(StatusView::Working);
    p.pause_until(Some(wall(500)));
    hold(&mut p, &n, t0);
    assert!(p.end_pause_if_due(wall(1000)));
    assert!(
        p.on_view(&view_two(StatusView::Working), &settings(), at(t0, 1000))
            .is_empty()
    );
    // Raised while the program setting is off: never held either.
    let (mut p, t0) = primed(StatusView::Working);
    let mut off = settings();
    off.program = false;
    assert!(p.on_program(&n, &early, &off, t0).is_empty());
    assert!(
        p.on_view(&view_two(StatusView::Working), &settings(), at(t0, 1000))
            .is_empty()
    );
}

#[test]
fn last_program_forgets_old_entries() {
    let (mut p, t0) = primed(StatusView::Working);
    let v = one(vec![term(1, StatusView::Working)]);
    assert_eq!(
        p.on_program(&program(1, Some("a"), "b"), &v, &settings(), t0)
            .len(),
        1
    );
    p.on_view(&v, &settings(), at(t0, 1000));
    assert!(!p.last_program.is_empty(), "young: kept");
    p.on_view(&v, &settings(), t0 + PROGRAM_WINDOW);
    assert!(p.last_program.is_empty());
}
