//! Scroll style navigation, including dragging beyond the initial viewport.

use super::*;

#[test]
fn holding_a_drag_at_either_edge_reaches_the_other_end() {
    let list = numbered(16);
    let end = list.len() - 1;
    for (from, to) in [(0, end), (end, 0)] {
        let mut bar = Bar::new(TabStyle::Scroll, &[]);
        bar.active = from;
        bar.lead = Some(92.0);
        settle(&mut bar, &list);
        let at = if from == 0 {
            bar.labeled("All tabs").unwrap().left_center() - vec2(6.0, 0.0)
        } else {
            bar.lead_rect.right_center() + vec2(GAP + 6.0, 0.0)
        };
        let mut picked = start_drag(&mut bar, &list, from, at);
        for _ in 0..240 {
            picked.push(bar.step(&list, Vec::new()));
            if shown_before_new(&bar, to) {
                break;
            }
        }
        assert!(
            shown_before_new(&bar, to),
            "holding at {at:?} reaches tab {to}"
        );
        picked.extend(release(&mut bar, &list, at));
        assert_eq!(
            commands(picked),
            vec![Command::MoveTab {
                tab: list[from].id,
                to
            }]
        );
    }
}

#[test]
fn only_scrollable_directions_have_arrows() {
    let list = numbered(15);
    let mut bar = Bar::new(TabStyle::Scroll, &[]);
    settle(&mut bar, &list);
    assert!(bar.labeled("Scroll tabs left").is_none());
    let right = bar.labeled("Scroll tabs right").unwrap();
    let first = resting(&bar, 0);
    assert_eq!(
        commands(click(&mut bar, &list, right.center())),
        Vec::<Command>::new()
    );
    settle(&mut bar, &list);
    assert!(resting(&bar, 0).left() < first.left());
    assert!(bar.labeled("Scroll tabs left").is_some());
    assert!(bar.labeled("Scroll tabs right").is_some());
    bar.active = list.len() - 1;
    settle(&mut bar, &list);
    assert!(bar.labeled("Scroll tabs right").is_none());
    let left = bar.labeled("Scroll tabs left").unwrap();
    let end = resting(&bar, 0);
    assert_eq!(
        commands(click(&mut bar, &list, left.center())),
        Vec::<Command>::new()
    );
    settle(&mut bar, &list);
    assert!(resting(&bar, 0).left() > end.left());
    bar.active = 0;
    settle(&mut bar, &list[..2]);
    assert!(bar.labeled("Scroll tabs left").is_none());
    assert!(bar.labeled("Scroll tabs right").is_none());
}

#[test]
fn the_translucent_edge_catches_clicks_over_a_close_button() {
    let list = numbered(15);
    let mut bar = Bar::new(TabStyle::Scroll, &[]);
    settle(&mut bar, &list);
    let right = bar.labeled("Scroll tabs right").unwrap();
    // Put the inner edge of the fade just inside a close button.
    bar.ui.screen.x += close_rect(resting(&bar, 3)).center().x - right.left();
    settle(&mut bar, &list);
    let at = bar.labeled("Scroll tabs right").unwrap().left_center() + vec2(2.0, 0.0);
    assert!(close_rect(resting(&bar, 3)).contains(at));
    for b in [egui::PointerButton::Middle, egui::PointerButton::Secondary] {
        bar.step(&list, vec![egui::Event::PointerMoved(at)]);
        assert_eq!(
            bar.step(
                &list,
                vec![
                    button(at, b, true, egui::Modifiers::NONE),
                    button(at, b, false, egui::Modifiers::NONE)
                ]
            ),
            None
        );
        bar.step(&list, Vec::new());
        assert!(bar.text_rect("Close").is_none());
    }
    assert_eq!(commands(click(&mut bar, &list, at)), Vec::<Command>::new());
    settle(&mut bar, &list);
    assert!(!shown_before_new(&bar, 0));
}

#[test]
fn the_tab_list_selects_an_offscreen_tab_and_closes() {
    let list = numbered(8);
    let mut bar = Bar::new(TabStyle::Scroll, &[]);
    settle(&mut bar, &list);
    let button = bar.labeled("All tabs").unwrap();
    assert!(button.right() < bar.labeled("New Tab").unwrap().left());
    assert!(!shown_before_new(&bar, 7));
    assert_eq!(
        commands(click(&mut bar, &list, button.center())),
        Vec::<Command>::new()
    );
    settle(&mut bar, &list);
    let mut previous = button.bottom();
    for tab in &list {
        let row = bar.text_rects(&tab.title).last().copied().unwrap();
        assert!(row.top() > previous, "ordered menu row for {}", tab.title);
        previous = row.bottom();
    }
    let at = bar.text_rects("tab 7").last().unwrap().center();
    assert_eq!(
        commands(click(&mut bar, &list, at)),
        vec![Command::SelectTab(list[7].id)]
    );
    bar.active = 7;
    settle(&mut bar, &list);
    assert!(shown_before_new(&bar, 7));
    assert_eq!(bar.text_rects("tab 7").len(), 1);
}

#[test]
fn picking_the_active_tab_again_reveals_it_after_scrolling_away() {
    let list = numbered(48);
    let mut bar = Bar::new(TabStyle::Scroll, &[]);
    bar.active = list.len() - 1;
    settle(&mut bar, &list);
    let left = bar.labeled("Scroll tabs left").unwrap().center();
    click(&mut bar, &list, left);
    settle(&mut bar, &list);
    assert!(!wholly_shown(&bar, bar.active));
    let picker = bar.labeled("All tabs").unwrap();
    click(&mut bar, &list, picker.center());
    settle(&mut bar, &list);
    let over_list = picker.right_bottom() + vec2(-75.0, 65.0);
    let actions = wheel_at(&mut bar, &list, over_list, wheel(vec2(0.0, -4000.0)));
    assert_eq!(actions, Vec::<Command>::new());
    let entry = bar.text_rects("tab 47").last().copied().unwrap();
    assert!(
        entry.top() > picker.bottom() && entry.bottom() <= bar.ui.screen.y,
        "{entry:?}"
    );
    assert_eq!(
        commands(click(&mut bar, &list, entry.center())),
        vec![Command::SelectTab(list[47].id)]
    );
    settle(&mut bar, &list);
    assert!(wholly_shown(&bar, bar.active));
}

#[test]
fn the_tab_list_opens_at_the_active_tab_wherever_it_was_scrolled_to() {
    let list = numbered(48);
    for (active, other_end) in [(0, -4000.0), (30, 4000.0), (47, 4000.0)] {
        let mut bar = Bar::new(TabStyle::Scroll, &[]);
        bar.active = active;
        settle(&mut bar, &list);
        let picker = bar.labeled("All tabs").unwrap();
        let over_list = picker.right_bottom() + vec2(-75.0, 65.0);
        let in_list = |bar: &Bar| {
            let rows = bar.text_rects(&format!("tab {active}"));
            rows.iter()
                .any(|r| r.top() > picker.bottom() && r.bottom() <= bar.ui.screen.y)
        };
        for opening in 0..2 {
            click(&mut bar, &list, picker.center());
            settle(&mut bar, &list);
            assert!(in_list(&bar), "tab {active}, opening {opening}");
            wheel_at(&mut bar, &list, over_list, wheel(vec2(0.0, other_end)));
            assert!(!in_list(&bar), "tab {active} is scrolled out of view");
            click(&mut bar, &list, picker.center());
            settle(&mut bar, &list);
        }
    }
}
