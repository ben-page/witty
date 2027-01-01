//! The page on the Overview's sheet: its tab beside the others, its toolbar, and what is typed on the tabs.

use super::*;

#[test]
fn messages_opens_and_the_other_tabs_leave_it() {
    let mut app = window(0, 1, MessagesStateView::On);
    crate::chrome::apply_style(&app.ctx, &app.chrome);
    app.run(Command::OpenOverview);
    let view = all_on(&app);
    app.overview_view(view);
    look(&mut app, WIDE);
    let toolbar = sheet(&app, WIDE).toolbar;
    let tabs = |app: &mut ClientApp| {
        let out = look(app, WIDE);
        ["Activity", "Workspaces", "Messages", "Manage"].map(|t| button_in(&out, t, toolbar))
    };
    let before = tabs(&mut app);
    for leave in ["Activity", "Workspaces", "Manage"] {
        click_on(&mut app, WIDE, "Messages");
        assert!(is_open(&app), "before {leave}");
        assert_eq!(tabs(&mut app), before, "the tabs keep their places");
        text(&look(&mut app, WIDE), "Search messages");
        assert!(subscriptions(&app).ends_with(&[true]), "before {leave}");
        click_on(&mut app, WIDE, leave);
        assert!(!is_open(&app), "{leave}");
        assert_eq!(tabs(&mut app), before, "the tabs keep their places");
        assert_eq!(subscriptions(&app), [false], "{leave}");
        let group = app.overview.as_ref().expect("open").list_options().group;
        match leave {
            "Activity" => assert_eq!(group, GroupBy::Status),
            "Workspaces" => assert_eq!(group, GroupBy::Workspace),
            _ => assert!(matches!(
                app.dialog.as_ref(),
                Some(Dialog::WorkspaceManager(_))
            )),
        }
    }
    // From Manage, and closed with its button.
    click_on(&mut app, WIDE, "Messages");
    click_on(&mut app, WIDE, "Close");
    assert!(!app.dialog.is_open() && app.overview.is_none());
}

/// The panel's page beside a terminal still needs the feed when the sheet over it goes.
#[test]
fn leaving_the_page_keeps_the_feed_that_a_panel_shows() {
    let mut app = window(0, 1, MessagesStateView::On);
    app.open_panel(term(1));
    look(&mut app, WIDE);
    assert_eq!(subscriptions(&app), [true]);
    app.run(Command::AgentMessages);
    look(&mut app, WIDE);
    events(&mut app, WIDE, vec![press(Key::Escape)]);
    look(&mut app, WIDE);
    assert!(!is_open(&app));
    assert_eq!(subscriptions(&app), [false; 0]);
}

/// Nothing leaves the sheet or covers the toolbar, however small the window.
#[test]
fn everything_stays_inside_a_small_sheet() {
    for height in [160.0, 220.0, 300.0, 420.0] {
        for width in [240.0, 326.0, 480.0, 700.0, 1000.0] {
            let mut app = open(talks(), vec![asking(1, 2, 1)]);
            for open in [false, true] {
                let size = (width, height);
                if open {
                    events(&mut app, size, vec![press(Key::Enter)]);
                }
                if !is_open(&app) {
                    continue;
                }
                let out = look(&mut app, size);
                let r = sheet(&app, size);
                // What the page draws comes after the dimmed window.
                let scrim = |s: &egui::epaint::ClippedShape| matches!(&s.shape, Shape::Rect(r) if r.fill == app.chrome.scrim);
                let first = out.shapes.iter().rposition(scrim).expect("the scrim");
                for s in &out.shapes[first..] {
                    let Shape::Text(t) = &s.shape else { continue };
                    let at = t.visual_bounding_rect().intersect(s.clip_rect);
                    if !at.is_positive() {
                        continue;
                    }
                    assert!(
                        r.sheet.expand(0.5).contains_rect(at),
                        "{size:?} {open}: {:?}",
                        t.galley.text()
                    );
                }
            }
        }
    }
}

/// Where the other tabs have their Show under the search, this page has none, and starts there.
#[test]
fn the_page_starts_right_under_its_toolbar() {
    for (width, two_rows) in [
        (240.0, false),
        (380.0, false),
        (600.0, true),
        (1200.0, true),
    ] {
        let size = (width, 700.0);
        let mut app = open(talks(), Vec::new());
        look(&mut app, size);
        let toolbar = sheet(&app, size).toolbar;
        let parts = crate::overview::toolbar_layout::parts(toolbar);
        let out = look(&mut app, size);
        let row = shapes(&out).into_iter().find_map(|s| match s {
            Shape::Rect(r) if r.fill == app.chrome.selection && r.rect.height() > 40.0 => {
                Some(r.rect)
            }
            _ => None,
        });
        let row = row.expect("the chosen row");
        let gap = row.top() - parts.search.bottom();
        assert!((gap - 12.0).abs() < 0.6, "{width}: {gap} under the search");
        assert_eq!(toolbar.bottom() - parts.search.bottom() < 1.0, two_rows);
    }
}

/// Only the page's own content moves for it: the tabs, the search box and Close are where the other pages have them.
#[test]
fn a_narrow_toolbar_does_not_move_with_the_tab() {
    let mut app = open(talks(), Vec::new());
    let places = |app: &mut ClientApp| {
        ["Activity", "Workspaces", "Messages", "Manage", "Close"].map(|t| place(app, NARROW, t))
    };
    let here = places(&mut app);
    for tab in ["Manage", "Messages", "Workspaces", "Activity"] {
        click_on(&mut app, NARROW, tab);
        assert_eq!(places(&mut app), here, "{tab}");
    }
}

/// The tabs keep the keyboard over all four, both ways.
#[test]
fn the_arrows_go_on_from_page_to_page() {
    let mut app = window(0, 1, MessagesStateView::On);
    app.run(Command::OpenOverview);
    look(&mut app, WIDE);
    click_on(&mut app, WIDE, "Activity");
    let at = |app: &ClientApp| match app.dialog.as_ref() {
        Some(Dialog::Messages(_)) => "Messages",
        Some(Dialog::WorkspaceManager(_)) => "Manage",
        _ => match app.overview.as_ref().expect("open").list_options().group {
            GroupBy::Status => "Activity",
            GroupBy::Workspace => "Workspaces",
        },
    };
    let mut seen = vec![at(&app)];
    for key in [Key::ArrowRight, Key::ArrowLeft] {
        for _ in 0..3 {
            events(&mut app, WIDE, vec![press(key)]);
            look(&mut app, WIDE);
            seen.push(at(&app));
        }
    }
    let there = ["Activity", "Workspaces", "Messages", "Manage"];
    let back = ["Messages", "Workspaces", "Activity"];
    assert_eq!(seen, [&there[..], &back[..]].concat());
}

/// A page opened with a click or its shortcut takes what is typed into its search, also from tabs that had the keyboard.
#[test]
fn a_clicked_page_takes_what_is_typed() {
    let manage_keys = Event::Key {
        key: Key::E,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::CTRL | Modifiers::SHIFT,
    };
    for from in ["Workspaces", "the arrows"] {
        for to in ["Messages", "Manage", "the shortcut"] {
            let mut app = window(0, 1, MessagesStateView::On);
            crate::chrome::apply_style(&app.ctx, &app.chrome);
            app.run(Command::OpenOverview);
            look(&mut app, WIDE);
            click_on(&mut app, WIDE, "Workspaces");
            if from == "the arrows" {
                // On the page beside the wanted one, with the keyboard on its tab.
                for _ in 0..if to == "Messages" { 2 } else { 1 } {
                    events(&mut app, WIDE, vec![press(Key::ArrowRight)]);
                    look(&mut app, WIDE);
                }
            }
            if to == "the shortcut" {
                events(&mut app, WIDE, vec![manage_keys.clone()]);
            } else {
                click_on(&mut app, WIDE, to);
            }
            look(&mut app, WIDE);
            events(&mut app, WIDE, vec![typed("dragon")]);
            look(&mut app, WIDE);
            let out = look(&mut app, WIDE);
            let written = shapes(&out)
                .into_iter()
                .any(|s| matches!(s, Shape::Text(t) if t.galley.text() == "dragon"));
            assert!(written, "from {from} to {to}");
        }
    }
}

/// Text typed while the tabs have the keyboard starts a search, on both pages that have one of their own, and the
/// keyboard goes there. A space presses the tab, as Enter does.
#[test]
fn typing_on_the_tabs_starts_a_search() {
    for (to, steps) in [("Messages", 1), ("Manage", 2)] {
        let mut app = window(0, 1, MessagesStateView::On);
        crate::chrome::apply_style(&app.ctx, &app.chrome);
        app.run(Command::OpenOverview);
        look(&mut app, WIDE);
        click_on(&mut app, WIDE, "Workspaces");
        for _ in 0..steps {
            events(&mut app, WIDE, vec![press(Key::ArrowRight)]);
            look(&mut app, WIDE);
        }
        let shows = |app: &mut ClientApp, text: &str| {
            let out = look(app, WIDE);
            shapes(&out)
                .into_iter()
                .any(|s| matches!(s, Shape::Text(t) if t.galley.text() == text))
        };
        let hint = if to == "Messages" {
            "Search messages"
        } else {
            "Filter by name or path"
        };
        for keys in [vec![press(Key::Space), typed(" ")], vec![press(Key::Enter)]] {
            events(&mut app, WIDE, keys);
            assert!(shows(&mut app, hint), "{to}: the search is empty");
        }
        for part in ["d", "ra", "gon"] {
            events(&mut app, WIDE, vec![typed(part)]);
        }
        assert!(shows(&mut app, "dragon"), "{to}");
        // The keyboard has left the tabs.
        events(&mut app, WIDE, vec![press(Key::ArrowLeft)]);
        assert!(shows(&mut app, "dragon"), "{to}: still open");
        events(&mut app, WIDE, vec![typed("i")]);
        assert!(shows(&mut app, "dragoin"), "{to}: the caret moved");
    }
}

/// An input method works on the tabs as in the search box: the first word that it commits is searched for.
#[test]
fn an_input_method_on_the_tabs_starts_a_search() {
    for steps in [1, 2] {
        let mut app = window(0, 1, MessagesStateView::On);
        crate::chrome::apply_style(&app.ctx, &app.chrome);
        app.run(Command::OpenOverview);
        look(&mut app, WIDE);
        click_on(&mut app, WIDE, "Workspaces");
        for _ in 0..steps {
            events(&mut app, WIDE, vec![press(Key::ArrowRight)]);
            look(&mut app, WIDE);
        }
        let out = look(&mut app, WIDE);
        let ime = out.platform_output.ime.expect("the platform's is on");
        let search = crate::overview::toolbar_layout::parts(sheet(&app, WIDE).toolbar).search;
        assert!(search.contains_rect(ime.cursor_rect), "{ime:?}");
        // The keyboard stays on the tabs while a word is composed: moving it would end that.
        let keyboard = |app: &ClientApp| app.ctx.memory(egui::Memory::focused);
        let on_tabs = keyboard(&app);
        for end in [vec![preedit("rsyuu")], vec![preedit(""), commit("")]] {
            events(&mut app, WIDE, end);
            assert_eq!(keyboard(&app), on_tabs, "{steps}");
        }
        let mut shows = |events_: Vec<Event>, text: &str| {
            events(&mut app, WIDE, events_);
            shapes(&look(&mut app, WIDE))
                .into_iter()
                .any(|s| matches!(s, Shape::Text(t) if t.galley.text() == text))
        };
        assert!(shows(vec![preedit(""), commit("竜")], "竜"), "{steps}");
        assert!(shows(vec![typed("a")], "竜a"), "{steps}: typed on");
    }
}

/// The user turned input methods off, which holds here as in the search box.
#[test]
fn no_input_method_works_on_the_tabs_once_it_is_turned_off() {
    for steps in [1, 2] {
        let mut app = window(0, 1, MessagesStateView::On);
        crate::chrome::apply_style(&app.ctx, &app.chrome);
        app.settings.get_mut().keyboard.ime = false;
        app.run(Command::OpenOverview);
        look(&mut app, WIDE);
        click_on(&mut app, WIDE, "Workspaces");
        for _ in 0..steps {
            events(&mut app, WIDE, vec![press(Key::ArrowRight)]);
            look(&mut app, WIDE);
        }
        assert!(
            look(&mut app, WIDE).platform_output.ime.is_none(),
            "{steps}"
        );
        events(&mut app, WIDE, vec![preedit(""), commit("竜")]);
        let draws = |app: &mut ClientApp, text: &str| {
            let is = |s: &Shape| matches!(s, Shape::Text(t) if t.galley.text() == text);
            shapes(&look(app, WIDE)).into_iter().any(is)
        };
        assert!(!draws(&mut app, "竜"), "{steps}");
        events(&mut app, WIDE, vec![typed("dragon")]);
        assert!(
            draws(&mut app, "dragon"),
            "{steps}: the keyboard still searches"
        );
    }
}
