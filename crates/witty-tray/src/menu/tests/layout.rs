use super::*;

#[test]
fn count_excludes_muted_and_other_states() {
    let v = one(vec![
        term(1, StatusView::NeedsYou),
        with(term(2, StatusView::NeedsYou), muted()),
        term(3, StatusView::Failed),
        term(4, StatusView::NeedsYou),
    ]);
    assert_eq!(needs_you_count(&v), 2);
    assert_eq!(needs_you_count(&OverviewView::default()), 0);
}

/// A terminal whose agent asks the user about its messages needs them, whatever its status.
#[test]
fn an_asking_terminal_needs_you() {
    let asking = |status| {
        with(term(1, status), |t| {
            let mut agent = witty_protocol::AgentView::default();
            agent.messages.asking = Some(witty_protocol::WireName::cut("Price API"));
            t.view.agent = Some(agent);
        })
    };
    let v = one(vec![
        asking(StatusView::Working),
        term(2, StatusView::Working),
    ]);
    assert_eq!(needs_you_count(&v), 1);
    let (m, _) = tray_model(&v, &MenuState::default());
    let MenuEntry::Submenu { items, .. } = &m.menu[1] else {
        panic!()
    };
    assert_eq!(labels(items), ["t1 — Needs you", "t2 — Working"]);
    assert_eq!(needs_you_count(&one(vec![asking(StatusView::NeedsYou)])), 1);
    let muted = with(asking(StatusView::Working), |t| {
        t.attention = AttentionView::Muted;
    });
    assert_eq!(needs_you_count(&one(vec![muted])), 0);
}

#[test]
fn one_terminal_is_counted_in_the_singular() {
    let (m, _) = tray_model(
        &one(vec![term(1, StatusView::NeedsYou)]),
        &MenuState::default(),
    );
    assert_eq!(m.tooltip, "Witty — 1 needs you");
    assert_eq!(labels(&m.menu)[0], "1 needs you");
}

#[test]
#[allow(clippy::too_many_lines)] // one menu, checked entry by entry
fn menu_lists_workspaces_terminals_then_commands() {
    let (m, actions) = tray_model(&two_workspaces(), &MenuState::default());
    assert_eq!(m.tooltip, "Witty — 2 need you");
    assert!(m.attention);
    assert_eq!(m.count, 2);
    let top = labels(&m.menu);
    assert_eq!(
        top,
        [
            "2 need you",
            "api — window 3",
            "docs — detached",
            "---",
            "Open Overview",
            "New Window",
            "---",
            "Clear All Notifications",
            "Pause Notifications",
            "Hide Icon",
            "---",
            "Close All…"
        ]
    );
    assert!(matches!(
        &m.menu[0],
        MenuEntry::Action { enabled: false, .. }
    ));
    let MenuEntry::Submenu { items, .. } = &m.menu[1] else {
        panic!()
    };
    assert_eq!(labels(items), ["t1 — Needs you", "t2 — Working"]);
    let MenuEntry::Submenu { items: pause, .. } = &m.menu[8] else {
        panic!()
    };
    assert_eq!(labels(pause), ["For 1 Hour", "Until Tomorrow"]);
    let MenuEntry::Submenu { items: hide, .. } = &m.menu[10] else {
        panic!()
    };
    assert_eq!(labels(hide), ["Until Next Launch", "Permanently"]);
    // Stable ids: each fixed entry has its reserved id, each terminal an id from its terminal id.
    for (items, label, id, action) in [
        (
            &m.menu,
            "Open Overview",
            ids::OPEN_OVERVIEW,
            TrayAction::OpenOverview,
        ),
        (
            &m.menu,
            "New Window",
            ids::NEW_WINDOW,
            TrayAction::NewWindow,
        ),
        (&m.menu, "Close All…", ids::CLOSE_ALL, TrayAction::CloseAll),
        (
            &m.menu,
            "Clear All Notifications",
            ids::CLEAR,
            TrayAction::ClearNotifications,
        ),
        (
            hide,
            "Permanently",
            ids::HIDE_PERMANENTLY,
            TrayAction::HidePermanently,
        ),
        (
            hide,
            "Until Next Launch",
            ids::HIDE_UNTIL_RESTART,
            TrayAction::HideUntilRestart,
        ),
        (pause, "For 1 Hour", ids::PAUSE_HOUR, TrayAction::PauseHour),
        (
            pause,
            "Until Tomorrow",
            ids::PAUSE_UNTIL_TOMORROW,
            TrayAction::PauseUntilTomorrow,
        ),
    ] {
        assert_eq!(id_of(items, label), id, "{label}");
        assert_eq!(actions.get(id), Some(&action), "{label}");
    }
    let t1 = id_of(items, "t1 — Needs you");
    assert_eq!(actions.get(t1), Some(&TrayAction::Reveal(tid(1))));
    assert_eq!(actions.id_of(&TrayAction::Reveal(tid(1))), Some(t1));
    // The header is not an action: a click on it does nothing.
    assert_eq!(id_of_any(&m.menu, "2 need you"), ids::HEADER);
    assert_eq!(actions.get(ids::HEADER), None);
    let mut all = Vec::new();
    fn walk(items: &[MenuEntry], ids: &mut Vec<u32>) {
        for i in items {
            match i {
                MenuEntry::Action { id, .. } => ids.push(*id),
                MenuEntry::Submenu { items, .. } => walk(items, ids),
                _ => {}
            }
        }
    }
    walk(&m.menu, &mut all);
    let n = all.len();
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), n, "every id once");
    assert!(all.iter().all(|&id| (1..=ids::MAX).contains(&id)));
}

#[test]
fn quiet_menu_has_no_attention() {
    let (m, _) = tray_model(&one(vec![term(1, StatusView::Done)]), &MenuState::default());
    assert_eq!(m.tooltip, "Witty");
    assert!(!m.attention);
    assert_eq!(m.count, 0);
    assert_eq!(labels(&m.menu)[0], "Nothing needs you");
}

#[test]
fn paused_menu_offers_resume() {
    let (m, actions) = tray_model(&two_workspaces(), &MenuState { paused: true });
    let l = labels(&m.menu);
    assert!(l.contains(&"Resume Notifications".to_owned()), "{l:?}");
    assert!(!l.contains(&"Pause Notifications".to_owned()));
    assert_eq!(id_of(&m.menu, "Resume Notifications"), ids::RESUME);
    assert_eq!(actions.get(ids::RESUME), Some(&TrayAction::Resume));
}

/// A host that gets one entry in place of another may draw the entries after it in the wrong order (#866).
#[test]
fn pausing_hides_and_shows_entries_and_moves_none() {
    let menu = |paused| tray_model(&two_workspaces(), &MenuState { paused }).0.menu;
    let ids = |items: &[MenuEntry]| {
        let mut out = Vec::new();
        stable_ids::kinds(items, &mut out);
        out
    };
    let (running, paused) = (menu(false), menu(true));
    assert_eq!(ids(&running), ids(&paused), "the same entries in one order");
    let hidden = |items: &[MenuEntry]| -> Vec<u32> {
        items
            .iter()
            .filter(|i| !shown(i))
            .map(|i| match i {
                MenuEntry::Action { id, .. }
                | MenuEntry::Submenu { id, .. }
                | MenuEntry::Separator { id } => *id,
            })
            .collect()
    };
    assert_eq!(hidden(&running), [ids::RESUME]);
    assert_eq!(hidden(&paused), [ids::PAUSE_MENU]);
}

#[test]
fn menu_caps_long_lists() {
    let many_ws = view(
        (1..=25)
            .map(|i| {
                ws(
                    i,
                    &format!("w{i}"),
                    Some(i),
                    vec![term(i, StatusView::Idle)],
                )
            })
            .collect(),
    );
    let (m, actions) = tray_model(&many_ws, &MenuState::default());
    let subs = m
        .menu
        .iter()
        .filter(|i| matches!(i, MenuEntry::Submenu { label, .. } if label.starts_with('w')))
        .count();
    assert_eq!(subs, 20);
    assert_eq!(id_of(&m.menu, "More in the Overview…"), ids::MORE);
    assert_eq!(actions.get(ids::MORE), Some(&TrayAction::OpenOverview));
    let many_t = one((1..=40).map(|i| term(i, StatusView::Idle)).collect());
    let (m, _) = tray_model(&many_t, &MenuState::default());
    let MenuEntry::Submenu { items, .. } = &m.menu[1] else {
        panic!()
    };
    assert_eq!(items.len(), 30);
    assert!(labels(&m.menu).contains(&"More in the Overview…".to_owned()));
    // No cap hit, no entry.
    let (m, _) = tray_model(&two_workspaces(), &MenuState::default());
    assert!(!labels(&m.menu).contains(&"More in the Overview…".to_owned()));
}
