use super::*;

#[test]
fn labels_are_cleaned_and_capped() {
    // The `_` is left alone: witty-dbus doubles it for dbusmenu.
    let nasty = format!("a\x1b[31m_b\n{}", "x".repeat(5000));
    let mut w = ws(
        1,
        &nasty,
        Some(1),
        vec![with(term(1, StatusView::Idle), |t| {
            t.view.title = witty_protocol::WireName::cut(nasty.as_str());
        })],
    );
    w.window = None;
    let (m, _) = tray_model(&view(vec![w]), &MenuState::default());
    let MenuEntry::Submenu { label, items, .. } = &m.menu[1] else {
        panic!()
    };
    assert!(label.starts_with("a[31m_b x"), "{label}");
    assert_eq!(label.chars().count(), 61 + " — detached".chars().count());
    let MenuEntry::Action { label, .. } = &items[0] else {
        panic!()
    };
    assert_eq!(label.chars().count(), 61);
    assert!(!label.contains('\x1b') && !label.contains('\n'));
    let (m, _) = tray_model(
        &one(vec![with(term(1, StatusView::Idle), |t| {
            t.view.title = witty_protocol::WireName::cut("\x07");
        })]),
        &MenuState::default(),
    );
    let MenuEntry::Submenu { items, .. } = &m.menu[1] else {
        panic!()
    };
    assert_eq!(labels(items), ["Terminal"]);
}

#[test]
fn spoofing_characters_never_reach_a_menu_label() {
    let only = "\u{202e}\u{200b}\u{2066}\u{feff}\u{2063}\u{200d}\u{3164}";
    let spaced: String = "y"
        .chars()
        .cycle()
        .take(60)
        .flat_map(|c| [c, '\u{202e}'])
        .collect();
    let w = ws(
        1,
        &format!("n{only}m"),
        Some(1),
        vec![
            with(term(1, StatusView::Idle), |t| {
                t.view.title = witty_protocol::WireName::try_new(only).expect("within the cap");
            }),
            with(term(2, StatusView::Idle), |t| {
                t.view.title = witty_protocol::WireName::cut(spaced.as_str());
            }),
        ],
    );
    let (m, _) = tray_model(&view(vec![w]), &MenuState::default());
    let MenuEntry::Submenu { label, items, .. } = &m.menu[1] else {
        panic!()
    };
    assert!(label.starts_with("nm"), "{label}");
    assert_eq!(labels(items)[0], "Terminal");
    assert_eq!(labels(items)[1], "y".repeat(60));
    assert!(labels(&m.menu).iter().all(|l| !l.contains('\u{202e}')));
}

#[test]
fn idle_terminals_have_no_state_suffix() {
    let (m, _) = tray_model(&one(vec![term(1, StatusView::Idle)]), &MenuState::default());
    let MenuEntry::Submenu { items, .. } = &m.menu[1] else {
        panic!()
    };
    assert_eq!(labels(items), ["t1"]);
}

#[test]
fn scratch_is_labelled_scratch() {
    let mut w = ws(1, "w", Some(1), vec![]);
    w.scratch_terminal = Some(term(7, StatusView::Idle));
    let (m, _) = tray_model(&view(vec![w]), &MenuState::default());
    let MenuEntry::Submenu { items, .. } = &m.menu[1] else {
        panic!()
    };
    assert_eq!(labels(items), ["Scratch"]);
    let _ = action("");
}
