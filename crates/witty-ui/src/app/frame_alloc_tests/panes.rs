//! The panes: their context menus, and the pill that counts an agent's commands.

use egui::{Event, Key, Modifiers, PointerButton, Pos2};
use witty_protocol::{MouseMode, SplitDir};

use super::{chrome_app, click, click_with, frame_cost, run_agent, settle, step, text_at};
use crate::app::ClientApp;
use crate::app::activity_tests::ran_commands;
use crate::app::test_support::{split, term, term_view};
use crate::test_events::press;

/// What the pane menu's first row says.
const FIRST_ROW: &str = "Copy";

/// A settled window of one tab: terminal 1 in one pane, with terminal 2 beside it if `two`.
fn panes(two: bool) -> ClientApp {
    let mut app = chrome_app(2, "api", |_| {});
    let mut ws = app.mirror.workspace().cloned().expect("a workspace");
    if two {
        ws.tabs[0].content = split(SplitDir::Right, term(1), term(2)).tabs[0]
            .content
            .clone();
    }
    app.show(ws);
    settle(&mut app);
    app
}

/// Has terminal `n`'s program read the mouse, so its pane has no menu without Shift.
fn report_mouse(app: &mut ClientApp, n: u64) {
    let mut view = term_view(80, 24, 0, 0);
    view.modes.mouse = MouseMode::Motion;
    app.add_term(term(n), view);
}

#[test]
fn a_panes_closed_menu_costs_no_allocation() {
    crate::test_frame::isolated(|| {
        let costs =
            [(false, false), (false, true), (true, false), (true, true)].map(|(two, reads)| {
                let mut app = panes(two);
                if reads {
                    report_mouse(&mut app, 1);
                    report_mouse(&mut app, 2);
                    settle(&mut app);
                }
                (two, reads, frame_cost(&mut app))
            });
        for (two, reads, cost) in costs {
            assert_eq!(
                cost, costs[0].2,
                "two panes {two}, programs that read the mouse {reads}: {costs:?}"
            );
        }
    });
}

/// The middle of terminal `n`'s pane.
fn middle(app: &ClientApp, n: u64) -> Pos2 {
    app.pane_rects(term(n)).1.center()
}

/// Whether the next frame shows `row`, a pane menu's row.
fn shows(app: &mut ClientApp, row: &str) -> bool {
    text_at(&step(app, Vec::new()), row).is_some()
}

#[test]
fn a_panes_menu_opens_on_a_right_click_and_closes_on_a_click_or_escape() {
    let mut app = panes(true);
    for (n, other) in [(1, 2), (2, 1)] {
        let at = middle(&app, n);
        click(&mut app, at, PointerButton::Secondary);
        // egui sizes a new menu unseen in the click's frame.
        assert!(
            shows(&mut app, FIRST_ROW),
            "pane {n}: the frame after its click"
        );
        assert!(shows(&mut app, FIRST_ROW), "pane {n}: it stays");
        let aside = middle(&app, other);
        click(&mut app, aside, PointerButton::Primary);
        assert!(!shows(&mut app, FIRST_ROW), "pane {n}: a click elsewhere");
        click(&mut app, at, PointerButton::Secondary);
        assert!(shows(&mut app, FIRST_ROW), "pane {n}: again");
        step(&mut app, vec![press(Key::Escape)]);
        assert!(!shows(&mut app, FIRST_ROW), "pane {n}: Escape");
    }
}

#[test]
fn a_pane_whose_program_reads_the_mouse_opens_its_menu_only_with_shift() {
    let mut app = panes(false);
    report_mouse(&mut app, 1);
    let at = middle(&app, 1);
    click(&mut app, at, PointerButton::Secondary);
    assert!(!shows(&mut app, FIRST_ROW), "the program's click");
    step(&mut app, vec![Event::ModifiersChanged(Modifiers::SHIFT)]);
    click_with(&mut app, at, PointerButton::Secondary, Modifiers::SHIFT);
    step(&mut app, vec![Event::ModifiersChanged(Modifiers::NONE)]);
    assert!(shows(&mut app, FIRST_ROW), "it stays once Shift is let go");
    step(&mut app, vec![press(Key::Escape)]);
    assert!(!shows(&mut app, FIRST_ROW), "Escape");
}

/// A settled window whose one pane is an agent's that ran `commands` commands.
fn agent(commands: u64) -> ClientApp {
    let mut app = panes(false);
    run_agent(&mut app, commands);
    app
}

#[test]
fn a_count_of_commands_costs_no_allocation() {
    crate::test_frame::isolated(|| {
        let costs = [1, 2, 99, 100].map(|count| (count, frame_cost(&mut agent(count))));
        for (count, cost) in costs {
            assert_eq!(cost, costs[0].1, "{count} commands: {costs:?}");
        }
    });
}

#[test]
fn a_changed_count_of_commands_shows_in_its_first_frame() {
    let mut app = agent(1);
    for (count, label) in [(1, "1 command"), (2, "2 commands"), (12, "12 commands")] {
        ran_commands(&mut app, count);
        assert!(shows(&mut app, label), "{label}");
    }
}
