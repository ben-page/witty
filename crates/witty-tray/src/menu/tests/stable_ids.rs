use super::*;

#[test]
fn ids_are_stable_across_rebuilds() {
    let before = one(vec![
        term(1, StatusView::Idle),
        term(2, StatusView::Idle),
        term(3, StatusView::Idle),
    ]);
    let (_, old) = tray_model(&before, &MenuState::default());
    // The first terminal closes: nothing after it moves.
    let after = one(vec![
        term(2, StatusView::NeedsYou),
        term(3, StatusView::Idle),
    ]);
    let (_, new) = tray_model(&after, &MenuState::default());
    for (id, action) in &old.0 {
        if *action == TrayAction::Reveal(tid(1)) {
            assert_eq!(new.get(*id), None, "a vanished terminal's id does nothing");
        } else {
            assert_eq!(new.get(*id), Some(action), "{action:?} keeps id {id}");
        }
    }
    // Pausing changes what no id does: a click on the menu shown before still does what it said.
    let (_, paused) = tray_model(&after, &MenuState { paused: true });
    assert_eq!(paused, new);
}

/// Every item of `items` as `(id, kind)`, with `kind` one of `action`, `submenu`, `separator`.
pub(super) fn kinds(items: &[MenuEntry], out: &mut Vec<(u32, &'static str)>) {
    for i in items {
        match i {
            MenuEntry::Action { id, .. } => out.push((*id, "action")),
            MenuEntry::Submenu { id, items, .. } => {
                out.push((*id, "submenu"));
                kinds(items, out);
            }
            MenuEntry::Separator { id } => out.push((*id, "separator")),
        }
    }
}

fn menu_kinds(v: &OverviewView, paused: bool) -> Vec<(u32, &'static str)> {
    let (m, _) = tray_model(v, &MenuState { paused });
    let mut out = Vec::new();
    kinds(&m.menu, &mut out);
    out
}

#[test]
#[allow(clippy::too_many_lines)] // one scenario per menu, each checked the same way
fn no_id_changes_kind_when_the_menu_changes() {
    let more = view(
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
    let mut three = two_workspaces();
    three
        .workspaces
        .try_push(ws(3, "web", Some(4), vec![term(4, StatusView::Idle)]))
        .expect("within the cap");
    let mut without_first = two_workspaces();
    without_first.workspaces.remove(0);
    // A workspace and a terminal with one number; a workspace id beyond the range; the largest ids in range.
    let same_number = view(vec![ws(
        5,
        "five",
        Some(1),
        vec![term(5, StatusView::Idle)],
    )]);
    let beyond = view(vec![
        ws(
            u64::from(ids::LAST_WORKSPACE - ids::FIRST_WORKSPACE + 1),
            "beyond",
            Some(1),
            vec![term(9, StatusView::Idle)],
        ),
        ws(2, "docs", None, vec![term(3, StatusView::Idle)]),
    ]);
    let edge = view(vec![
        ws(
            u64::from(ids::LAST_WORKSPACE - ids::FIRST_WORKSPACE),
            "last workspace",
            Some(1),
            vec![term(
                u64::from(ids::LAST_TERMINAL - ids::FIRST_TERMINAL),
                StatusView::Idle,
            )],
        ),
        ws(
            0,
            "first workspace",
            Some(2),
            vec![term(0, StatusView::Idle)],
        ),
    ]);
    // The workspaces of `two_workspaces`, with only Git tabs left; and the largest id of such a workspace.
    let git_only = view(vec![
        ws(1, "api", Some(3), Vec::new()),
        ws(2, "docs", None, Vec::new()),
        ws(
            u64::from(ids::LAST_WORKSPACE - ids::FIRST_WORKSPACE),
            "last workspace",
            None,
            Vec::new(),
        ),
    ]);
    let views = [
        OverviewView::default(),
        two_workspaces(),
        three,
        without_first,
        more,
        same_number,
        beyond,
        edge,
        git_only,
    ];
    let mut seen: BTreeMap<u32, &str> = BTreeMap::new();
    for v in &views {
        for paused in [false, true] {
            let menu = menu_kinds(v, paused);
            let mut ids: Vec<u32> = menu.iter().map(|(id, _)| *id).collect();
            let n = ids.len();
            ids.sort_unstable();
            ids.dedup();
            assert_eq!(ids.len(), n, "an id twice in one menu: {menu:?}");
            for (id, kind) in menu {
                assert!((1..=ids::MAX).contains(&id), "id {id} out of range");
                assert_eq!(
                    *seen.entry(id).or_insert(kind),
                    kind,
                    "id {id} changed kind"
                );
            }
        }
    }
    // The kinds came from several menus: the check saw a submenu, a separator and an action of each sort.
    for kind in ["action", "submenu", "separator"] {
        assert!(seen.values().any(|k| *k == kind), "no {kind} seen");
    }
    // Each pair that moves an id: a workspace's submenu id is its own, and a terminal's is not a workspace's.
    let id_of_submenu = |v: &OverviewView, name: &str| {
        let (m, _) = tray_model(v, &MenuState::default());
        m.menu
            .iter()
            .find_map(|i| match i {
                MenuEntry::Submenu { id, label, .. } if label.starts_with(name) => Some(*id),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no submenu {name}"))
    };
    assert_eq!(
        id_of_submenu(&views[1], "docs"),
        id_of_submenu(&views[3], "docs"),
        "removing the first workspace moves no other"
    );
    assert_eq!(
        id_of_submenu(&views[1], "docs"),
        id_of_submenu(&views[2], "docs"),
        "adding a workspace moves no other"
    );
    assert_eq!(
        id_of_submenu(&views[1], "docs"),
        ids::FIRST_WORKSPACE + 2,
        "a workspace's submenu id derives from its id"
    );
    // The workspace beyond the range is left to the Overview, with its terminals.
    let (m, actions) = tray_model(&views[6], &MenuState::default());
    assert!(!labels(&m.menu).iter().any(|l| l.starts_with("beyond")));
    assert_eq!(actions.get(ids::MORE), Some(&TrayAction::OpenOverview));
    assert_eq!(actions.id_of(&TrayAction::Reveal(tid(9))), None);
}

#[test]
fn terminals_beyond_the_id_range_are_left_to_the_overview() {
    let huge = u64::from(ids::LAST_TERMINAL - ids::FIRST_TERMINAL + 1);
    let (m, actions) = tray_model(
        &one(vec![term(huge, StatusView::Idle)]),
        &MenuState::default(),
    );
    assert!(
        !actions
            .0
            .values()
            .any(|a| matches!(a, TrayAction::Reveal(_)))
    );
    assert!(labels(&m.menu).contains(&"More in the Overview…".to_owned()));
    assert_eq!(actions.get(ids::MORE), Some(&TrayAction::OpenOverview));
}
