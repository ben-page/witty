//! The row menu drawn: a label whose name was cut shows it whole under the mouse.

use egui::{Event, Key, Modifiers, Order, pos2, vec2};
use witty_protocol::{ContextView, WireName, WirePath};

use super::menu;
use crate::overview::Row;
use crate::overview::overlay::OverviewState;
use crate::overview::tests::{mine, open, overlay_sample, press, t};
use crate::test_events::press_with;
use crate::test_frame::{Drawn, HeadlessUi};

/// Frames the pointer rests: a second of egui's clock, long enough for a tooltip to show.
const REST: usize = 60;

/// The row menu of terminal 1, which is in the repo `repo_name`, whose workspace it is not in.
fn menu_of_a_terminal_in(repo_name: &str) -> OverviewState {
    let mut view = overlay_sample();
    view.workspaces[0].tabs[0].terminals[0].view.context = Some(ContextView {
        repo: WirePath::new("/src/it/.git").expect("within the cap"),
        repo_name: WireName::cut(repo_name),
        ..ContextView::default()
    });
    let mut s = open();
    s.set_view(view);
    s.refresh(&[], mine());
    let row = s
        .rows()
        .iter()
        .position(|r| matches!(r, Row::Terminal { id, .. } if *id == t(1)));
    s.select(row.expect("terminal 1's row"));
    press(&mut s, &press_with(Key::Enter, Modifiers::CTRL));
    assert!(s.menu().is_some(), "the menu is open");
    s
}

/// The last frame after the mouse has rested on the entry `label` of `s`'s menu, and whether a tooltip shows.
fn rest_on(s: &OverviewState, label: &str) -> (Drawn, bool) {
    let mut h = HeadlessUi::new(vec2(1200.0, 800.0));
    let colors = crate::chrome::chrome_colors(&witty_config::scheme("crisp-dark").unwrap());
    let mut step = |events| {
        h.frame(events, |ui| {
            menu(ui.ctx(), s, None, &colors);
        })
    };
    // The pointer is in the window, off the menu: entering it is no movement.
    step(vec![Event::PointerMoved(pos2(1190.0, 790.0))]);
    step(Vec::new());
    let mut drawn = step(Vec::new());
    let at = drawn.text_rect(label).center();
    step(vec![Event::PointerMoved(at)]);
    for _ in 0..REST {
        drawn = step(Vec::new());
    }
    let tooltip = h.ctx.memory(|m| {
        let layers = m.areas().visible_layer_ids();
        layers.iter().any(|l| l.order == Order::Tooltip)
    });
    (drawn, tooltip)
}

#[test]
fn a_cut_repo_workspace_label_shows_whole_under_the_mouse() {
    let long = "r".repeat(60);
    let s = menu_of_a_terminal_in(&long);
    let cut = format!("Move to {}\u{2026} workspace", "r".repeat(47));
    let (drawn, tooltip) = rest_on(&s, &cut);
    assert!(tooltip, "no tooltip");
    assert!(drawn.has_text(&format!("Move to {long} workspace")));

    let s = menu_of_a_terminal_in("short");
    let (_, tooltip) = rest_on(&s, "Move to short workspace");
    assert!(!tooltip, "nothing was cut");
}

#[test]
fn overview_context_menu_uses_the_window_menu_style() {
    let s = menu_of_a_terminal_in("short");
    let label = "Move to short workspace";
    let (drawn, _) = rest_on(&s, label);
    let c = crate::chrome::chrome_colors(&witty_config::scheme("crisp-dark").unwrap());
    let menu = s.menu().unwrap();
    let highlighted = &menu.labels()[menu.highlight()];
    assert_eq!(drawn.text_color(highlighted), drawn.text_color(label));
    let row = drawn.text_rect(label);
    assert!(drawn.filled_rect_at(c.menu, row.center()).is_some());
    let hover = drawn
        .filled_rect_at(c.menu_hover, row.center())
        .expect("menu hover");
    assert!(hover.height() >= row.height() + 2. * crate::chrome::BUTTON_PADDING.y);
}
