//! How Wrap uses space on a crowded bar.

use super::*;

#[test]
fn shrink_just_enough_to_avoid_wrapping_and_restore_on_resize() {
    let list = numbered(5);
    let mut bar = led_bar(&list, 100.0, 1200.0);
    let preferred = bar.cache.widths.clone();
    let used = preferred.iter().sum::<f32>();
    let fixed = 100.0 + GAP + PINNED_W;
    bar.ui.screen.x = fixed + used * 0.90;
    settle(&mut bar, &list);
    assert_eq!(bar.rows().len(), 1);
    for (i, w) in preferred.iter().enumerate() {
        let tab = resting(&bar, i);
        assert!(tab.width() >= (w - GAP) * 0.85 && tab.width() < w - GAP);
        assert!(bar.text_in(tab, &bar.cache.titles[i]).right() <= close_rect(tab).left());
    }
    assert!((bar.labeled("New Tab with Profile").unwrap().right() - bar.ui.screen.x).abs() < 0.5);
    bar.ui.screen.x = fixed + used * 0.84;
    settle(&mut bar, &list);
    assert!(bar.rows().len() > 1, "more than 15% would be needed");
    bar.ui.screen.x = 1200.0;
    settle(&mut bar, &list);
    assert_eq!(bar.cache.widths, preferred);
}

#[test]
fn only_rows_that_wrapped_fill_the_bar() {
    let list = numbered(13);
    let wide = led_bar(&list, 100.0, 2400.0);
    let bar = led_bar(&list, 100.0, 545.0);
    let rows = bar.rows();
    assert!(rows.len() >= 3);
    for row in &rows[..rows.len() - 1] {
        let end = resting(&bar, *row.last().unwrap());
        assert!((end.right() + GAP - bar.ui.screen.x).abs() < 0.5, "{end:?}");
    }
    for &i in rows.last().unwrap() {
        assert_eq!(
            bar.cache.widths[i], wide.cache.widths[i],
            "last row tab {i}"
        );
    }
}

#[test]
fn a_clipped_title_gets_spare_room_before_a_short_neighbor() {
    let list = tabs(&["vim", &letters(100), &letters(120), &letters(120)]);
    let mut bar = Bar::new(TabStyle::Wrap, &[]);
    bar.max_width = 160.0;
    bar.ui.screen.x = 360.0;
    settle(&mut bar, &list);
    assert_eq!(bar.rows()[0], vec![0, 1]);
    let narrow = bar.cache.titles[1].clone();
    let short = bar.cache.widths[0];
    assert!(narrow.ends_with('…'));
    bar.ui.screen.x += 42.0;
    settle(&mut bar, &list);
    assert_eq!(bar.rows()[0], vec![0, 1]);
    assert!(
        bar.cache.titles[1].len() > narrow.len(),
        "more of the title fits"
    );
    assert_eq!(bar.cache.widths[0], short, "no padding until the text fits");
}

#[test]
fn fitting_one_row_keeps_icon_space_out_of_the_title() {
    let list = tabs(&["WWWWWWWWWWWW"; 3]);
    let id = list[0].focused().unwrap();
    let mut bar = Bar::new(TabStyle::Wrap, &[]);
    bar.terminals.insert(
        id,
        TerminalView {
            id,
            agent: Some(witty_protocol::AgentView {
                icon: Some([[0, 0, 255, 255]; 8]),
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    bar.ui.screen.x = 1600.0;
    settle(&mut bar, &list);
    let preferred = bar.cache.widths.iter().sum::<f32>();
    for reduction in [0.88, 0.90, 0.92, 0.94, 0.96] {
        bar.ui.screen.x = PINNED_W + preferred * reduction;
        bar.step(&list, Vec::new());
        assert_eq!(bar.rows().len(), 1);
        let tab = bar.rects[0];
        let title = bar.text_in(tab, &bar.cache.titles[0]);
        assert!(
            title.right() <= repo_marker_area(tab, RepoMarker::Dot).left(),
            "{title:?} in {tab:?}"
        );
    }
}
