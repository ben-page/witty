//! The clicks a menu reports.

use super::*;

#[test]
fn clicks_are_reported_for_enabled_actions_only() {
    let bar = bar(&sample());
    let Reply::Ok(_, body) = get_layout(&bar, 0, -1, &[]) else {
        panic!()
    };
    let (_, _, children) = node(&body[1]);
    let submenu = node(&children[1]).0;
    let separator = node(&children[2]).0;
    assert_eq!((submenu, separator), (SUBMENU, SEPARATOR));
    let event = |id: i32, kind: &str| {
        call(
            "Event",
            "isvu",
            vec![
                Value::I32(id),
                Value::Str(kind.into()),
                Value::Variant(Box::new(Value::I32(0))),
                Value::U32(0),
            ],
        )
    };
    let mut clicks = Vec::new();
    assert_eq!(
        bar.answer(&event(3, "clicked"), &mut clicks),
        Reply::empty()
    );
    assert_eq!(
        bar.answer(&event(3, "hovered"), &mut clicks),
        Reply::empty()
    );
    assert_eq!(
        bar.answer(&event(1, "clicked"), &mut clicks),
        Reply::empty()
    );
    assert_eq!(
        bar.answer(&event(submenu, "clicked"), &mut clicks),
        Reply::empty()
    );
    assert_eq!(
        bar.answer(&event(separator, "clicked"), &mut clicks),
        Reply::empty()
    );
    assert!(matches!(
        bar.answer(&event(99, "clicked"), &mut clicks),
        Reply::Error(name, _) if name == error_name::INVALID_ARGS
    ));
    assert_eq!(clicks, vec![3], "only the enabled action");
    let group = call(
        "EventGroup",
        "a(isvu)",
        vec![Value::Array(
            Signature::fixed("(isvu)"),
            [2, 99]
                .into_iter()
                .map(|id| {
                    Value::Struct(vec![
                        Value::I32(id),
                        Value::Str("clicked".into()),
                        Value::Variant(Box::new(Value::Str(String::new()))),
                        Value::U32(0),
                    ])
                })
                .collect(),
        )],
    );
    assert_eq!(
        bar.answer(&group, &mut clicks),
        Reply::Ok(
            Signature::fixed("ai"),
            vec![Value::Array(Signature::fixed("i"), vec![Value::I32(99)])]
        )
    );
    assert_eq!(clicks, vec![3, 2]);
}

#[test]
fn one_event_group_reports_a_bounded_number_of_clicks() {
    let bar = bar(&sample());
    let events = (0..1000)
        .map(|_| {
            Value::Struct(vec![
                Value::I32(3),
                Value::Str("clicked".into()),
                Value::Variant(Box::new(Value::I32(0))),
                Value::U32(0),
            ])
        })
        .collect();
    let mut clicks = Vec::new();
    let reply = bar.answer(
        &call(
            "EventGroup",
            "a(isvu)",
            vec![Value::Array(Signature::fixed("(isvu)"), events)],
        ),
        &mut clicks,
    );
    assert!(matches!(reply, Reply::Ok(..)), "{reply:?}");
    assert_eq!(clicks, vec![3; MAX_CLICKS_PER_CALL]);
}
