//! The layout, group properties and the calls that are answered with an error.

use super::*;

#[test]
fn layout_honours_parent_depth_and_property_names() {
    let bar = bar(&sample());
    let Reply::Ok(_, body) = get_layout(&bar, 0, 1, &["label"]) else {
        panic!()
    };
    let (_, root_props, children) = node(&body[1]);
    assert!(root_props.is_empty(), "the root has no label");
    let (sub, sub_props, sub_children) = node(&children[1]);
    assert_eq!(sub_props.len(), 1, "only the names asked for");
    assert!(sub_children.is_empty(), "depth 1 stops at the root's items");
    // The submenu's own layout.
    let Reply::Ok(_, body) = get_layout(&bar, sub, 0, &[]) else {
        panic!()
    };
    let (id, _, children) = node(&body[1]);
    assert_eq!(id, sub);
    assert_eq!(children, Vec::<Value>::new());
    assert!(matches!(
        get_layout(&bar, 77, -1, &[]),
        Reply::Error(name, _) if name == error_name::INVALID_ARGS
    ));
}

#[test]
fn group_properties_property_and_about_to_show() {
    let bar = bar(&sample());
    let ids = |list: &[i32]| {
        Value::Array(
            Signature::fixed("i"),
            list.iter().map(|i| Value::I32(*i)).collect(),
        )
    };
    let reply = bar.answer(
        &call(
            "GetGroupProperties",
            "aias",
            vec![ids(&[3, 99]), names(&["label"])],
        ),
        &mut Vec::new(),
    );
    let Reply::Ok(sig, body) = reply else {
        panic!("{reply:?}")
    };
    assert_eq!(sig.as_str(), "a(ia{sv})");
    let expected_entry = Value::Struct(vec![
        Value::I32(3),
        Value::Dict(
            Signature::fixed("s"),
            Signature::fixed("v"),
            vec![(
                Value::Str("label".into()),
                Value::Variant(Box::new(Value::Str("Open Overview".into()))),
            )],
        ),
    ]);
    assert_eq!(
        body,
        vec![Value::Array(
            Signature::fixed("(ia{sv})"),
            vec![expected_entry]
        )]
    );
    assert_eq!(
        bar.answer(
            &call(
                "GetProperty",
                "is",
                vec![Value::I32(1), Value::Str("enabled".into())]
            ),
            &mut Vec::new()
        ),
        Reply::Ok(
            Signature::fixed("v"),
            vec![Value::Variant(Box::new(Value::Bool(false)))]
        )
    );
    assert_eq!(
        bar.answer(
            &call("AboutToShow", "i", vec![Value::I32(0)]),
            &mut Vec::new()
        ),
        Reply::Ok(Signature::fixed("b"), vec![Value::Bool(false)])
    );
    assert_eq!(
        bar.answer(
            &call("AboutToShowGroup", "ai", vec![ids(&[0, 99])]),
            &mut Vec::new()
        ),
        Reply::Ok(Signature::fixed("aiai"), vec![ids(&[]), ids(&[99])])
    );
}

#[test]
fn group_properties_answer_each_distinct_known_id_once() {
    let bar = bar(&sample());
    let mut ids = vec![Value::I32(3); crate::MAX_ARRAY];
    ids.push(Value::I32(99));
    let mut wanted = vec![Value::Str("label".into()); 1000];
    wanted.push(Value::Str("nope".into()));
    let reply = bar.answer(
        &call(
            "GetGroupProperties",
            "aias",
            vec![
                Value::Array(Signature::fixed("i"), ids),
                Value::Array(Signature::fixed("s"), wanted),
            ],
        ),
        &mut Vec::new(),
    );
    let expected = bar.answer(
        &call(
            "GetGroupProperties",
            "aias",
            vec![
                Value::Array(Signature::fixed("i"), vec![Value::I32(3)]),
                names(&["label"]),
            ],
        ),
        &mut Vec::new(),
    );
    let Reply::Ok(_, body) = &reply else {
        panic!("{reply:?}")
    };
    let [Value::Array(_, entries)] = body.as_slice() else {
        panic!()
    };
    assert_eq!(entries.len(), 1, "one entry per distinct known id");
    assert_eq!(
        reply, expected,
        "duplicate and unknown names change nothing"
    );
}

#[test]
fn wrong_arguments_and_unknown_methods_are_errors() {
    let bar = bar(&sample());
    assert!(matches!(
        bar.answer(&call("GetLayout", "i", vec![Value::I32(0)]), &mut Vec::new()),
        Reply::Error(name, _) if name == error_name::INVALID_ARGS
    ));
    assert!(matches!(
        bar.answer(&call("Nope", "", vec![]), &mut Vec::new()),
        Reply::Error(name, _) if name == error_name::UNKNOWN_METHOD
    ));
}
