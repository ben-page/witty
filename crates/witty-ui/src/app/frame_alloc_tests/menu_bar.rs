//! The menu bar: its letters' badges and the count of terminals that need the user.

use egui::Shape;
use witty_config::MenuHints;

use super::{chrome_app, frame_cost, step};
use crate::app::ClientApp;
use crate::app::test_support::shapes;
use crate::test_frame::isolated;

#[test]
fn the_letters_cost_no_allocation() {
    isolated(|| {
        let cost = |hints| {
            let mut app = chrome_app(3, "api", |app| {
                app.settings.get_mut().menus.hints = hints;
            });
            frame_cost(&mut app)
        };
        let (always, never) = (cost(MenuHints::Always), cost(MenuHints::Never));
        assert_eq!(always, never, "letters drawn, letters left out");
    });
}

/// A settled window told that `count` terminals need the user.
fn needing(count: u32) -> ClientApp {
    chrome_app(3, "api", |app| app.mirror.set_needs_you(count))
}

#[test]
fn a_count_costs_no_allocation() {
    isolated(|| {
        let costs = [0, 3, 99, 100].map(|count| (count, frame_cost(&mut needing(count))));
        for (count, cost) in costs {
            assert_eq!(cost, costs[0].1, "{count} terminals need you: {costs:?}");
        }
    });
}

#[test]
fn a_changed_count_shows_in_its_first_frame() {
    let mut app = needing(3);
    let mut drawn = |count| {
        app.mirror.set_needs_you(count);
        let out = step(&mut app, Vec::new());
        ["3", "4"].map(|digit| {
            let is_digit = |s: &&Shape| matches!(s, Shape::Text(t) if t.galley.text() == digit);
            shapes(&out).into_iter().filter(is_digit).count()
        })
    };
    assert_eq!(drawn(3), [1, 0]);
    assert_eq!(drawn(4), [0, 1]);
}
