//! The activity panel through the real `ClientApp` (see `test_support`): an
//! agent's panel stays closed until the user opens it, its "N commands" pill
//! opens it, and the choice is saved for every window; and the panel's look.
//! `selection` holds an output selection's tests while something covers the
//! panes; `presses` which presses end one; `copy` the Copy command's with an
//! output's selection. `resize` counts the sizes sent when a panel opens or closes.

use egui::{Color32, Event, FullOutput, Pos2, Shape, Stroke, pos2};
use witty_config::{MenuPosition, PanelSide, SettingEdit, SettingValue};
use witty_protocol::{
    ActivityEntryView, AgentView, EntryStateView, MouseMode, ServerMsg, SplitDir, TerminalView,
};

use super::ClientApp;
use super::pointer_tests::is_mouse_press;
use super::test_support::{FrameIn, button, shapes, split, term, term_view, text, window};
use crate::test_events::primary;

/// The server's list of terminal 1's commands: `commands` of them, all passed.
pub(super) fn ran_commands(app: &mut ClientApp, commands: u64) {
    let entries = witty_protocol::WireVec::cut(
        (1..=commands)
            .map(|id| {
                let mut e = ActivityEntryView::default();
                e.id = id;
                e.command = witty_protocol::WireText::cut(format!("cargo test {id}"));
                e.state = EntryStateView::Passed;
                e
            })
            .collect(),
    );
    let msg = ServerMsg::Activity {
        term: term(1),
        reset: true,
        entries,
    };
    app.activity_message(term(1), &msg);
}

/// Terminal 1 (an agent that ran `commands` commands) above terminal 2 (a
/// shell), with the settings' defaults.
pub(super) fn agent_beside_a_shell(commands: u64) -> ClientApp {
    let mut app = ClientApp::for_test();
    app.show(split(SplitDir::Down, term(1), term(2)));
    app.add_term(term(1), term_view(80, 24, 0, 0));
    app.add_term(term(2), term_view(80, 24, 0, 0));
    let mut agent = TerminalView::default();
    agent.id = term(1);
    agent.agent = Some(AgentView::default());
    app.mirror.insert_status(agent);
    ran_commands(&mut app, commands);
    app.relayout();
    app
}

/// Whether the frame drew a command count anywhere in the window.
fn shows_count(out: &FullOutput) -> bool {
    shapes(out).into_iter().any(|s| {
        matches!(s, Shape::Text(t) if t.galley.text().ends_with(" command")
            || t.galley.text().ends_with(" commands"))
    })
}

#[test]
fn an_agents_panel_stays_closed_and_a_pill_counts_its_commands() {
    let mut app = agent_beside_a_shell(3);
    assert!(!app.activity_panel_open(term(1)), "never opens by itself");
    assert_eq!(app.mirror.panels().len(), 0);
    app.frame(FrameIn::idle());
    let out = app.frame(FrameIn::idle());
    let pill = button(&out, "3 commands");
    let mode = button(&out, "Witty mode");
    assert!(pill.right() < mode.left() && mode.y_range().contains(pill.center().y));
    assert!(!pill.intersects(app.pane_rects(term(1)).1));
}

#[test]
fn the_command_count_follows_the_focused_pane() {
    let mut app = agent_beside_a_shell(3);
    app.settle();
    app.mirror.focus(term(2));
    assert!(!shows_count(&app.frame(FrameIn::idle())));
    app.mirror.focus(term(1));
    text(&app.frame(FrameIn::idle()), "3 commands");
}

#[test]
fn the_program_receives_clicks_in_both_former_pill_positions() {
    for side in [PanelSide::Right, PanelSide::Left] {
        let mut app = agent_beside_a_shell(3);
        app.settings.get_mut().activity_panel.side = side;
        let mut view = term_view(150, 24, 0, 0);
        view.modes.mouse = MouseMode::Motion;
        app.add_term(term(1), view);
        app.settle();
        let (_, outer) = app.pane_rects(term(1));
        let x = if side == PanelSide::Left {
            outer.left() + 32.0
        } else {
            outer.right() - 32.0
        };
        let at = pos2(x, outer.top() + 18.0);
        app.move_to(at);
        app.press_at(at);
        app.release_at(at);
        assert!(
            app.take_sent().iter().any(|m| is_mouse_press(m, term(1))),
            "{side:?}"
        );
        assert!(!app.activity_panel_open(term(1)));
    }
}

#[test]
fn a_bottom_bar_keeps_the_count_below_the_grid_and_drops_it_when_short_of_space() {
    let mut app = agent_beside_a_shell(3);
    app.settings.get_mut().menus.position = MenuPosition::Bottom;
    app.settle();
    let out = app.frame(FrameIn::idle());
    let pill = button(&out, "3 commands");
    assert!(pill.top() >= app.pane_rects(term(2)).1.bottom());
    // Leave room for the two existing controls, but no room for the count.
    let spare = button(&out, "Witty mode").left() - text(&out, "Help").1.right();
    let narrow = window(super::test_support::AREA.width() - spare + 40.0, 600.0);
    let out = app.frame(FrameIn::idle().screen(narrow));
    text(&out, "Overview");
    text(&out, "Witty mode");
    assert!(!shows_count(&out));
}

#[test]
fn an_agent_with_no_commands_has_no_pill() {
    let mut app = agent_beside_a_shell(0);
    app.settle();
    assert!(!shows_count(&app.frame(FrameIn::idle())));
}

/// The pill's words for its action: its tooltip after the pointer rests on it, and its name for
/// assistive technology whether or not the tooltip shows.
#[test]
fn the_pill_says_what_a_click_does() {
    const TIP: &str = "Show the agent's activity panel";
    let mut app = agent_beside_a_shell(3);
    app.ctx.enable_accesskit();
    let named = |out: &FullOutput| {
        let update = out.platform_output.accesskit_update.as_ref();
        let nodes = update.expect("accesskit is on").nodes.iter();
        nodes
            .filter(|(_, n)| n.label() == Some(TIP) && n.description() == Some(TIP))
            .count()
    };
    let tips = |out: &FullOutput| {
        let is_tip = |s: &&Shape| matches!(s, Shape::Text(t) if t.galley.text() == TIP);
        shapes(out).into_iter().filter(is_tip).count()
    };
    app.frame(FrameIn::idle());
    let out = app.frame(FrameIn::idle());
    assert_eq!((tips(&out), named(&out)), (0, 1), "at rest");
    let at = button(&out, "3 commands").center();
    app.frame(vec![Event::PointerMoved(at)]);
    // egui sizes the tooltip unseen first.
    app.frame(FrameIn::idle());
    let out = app.frame(FrameIn::idle());
    assert_eq!((tips(&out), named(&out)), (1, 1), "hovered");
}

#[test]
fn the_pill_toggles_the_panel_and_saves_the_choice_for_every_window() {
    let mut app = agent_beside_a_shell(1);
    let at = button(&app.frame(FrameIn::idle()), "1 command").center();
    app.frame(vec![Event::PointerMoved(at), primary(at, true)]);
    app.frame(FrameIn::new(vec![primary(at, false)]).after(0.1));
    assert!(app.settings.get().activity_panel.open_for_agents);
    assert_eq!(
        app.take_saved(),
        [ClientApp::catalogue_edit(
            "activity_panel.open_for_agents",
            &SettingValue::Bool(true)
        )]
    );
    app.relayout();
    assert!(app.activity_panel_open(term(1)));
    assert_eq!(app.mirror.panels().len(), 1);
    let out = app.frame(FrameIn::idle());
    assert_eq!(button(&out, "1 command").center(), at);
    app.press_at(at);
    app.frame(FrameIn::new(vec![primary(at, false)]).after(0.1));
    assert!(!app.activity_panel_open(term(1)));
    assert_eq!(
        app.take_saved(),
        [ClientApp::catalogue_edit(
            "activity_panel.open_for_agents",
            &SettingValue::Bool(false)
        )]
    );
}

#[test]
fn closing_an_agents_panel_is_saved_too_but_a_shells_stays_in_this_window() {
    let mut app = agent_beside_a_shell(1);
    app.settings.get_mut().activity_panel.open_for_agents = true;
    app.relayout();
    assert!(app.activity_panel_open(term(1)));
    app.toggle_activity_panel(term(1));
    assert!(!app.settings.get().activity_panel.open_for_agents);
    assert_eq!(
        app.take_saved(),
        [ClientApp::catalogue_edit(
            "activity_panel.open_for_agents",
            &SettingValue::Bool(false)
        )]
    );
    // A shell's panel is its own, in this window: nothing is saved.
    app.toggle_activity_panel(term(2));
    assert!(app.activity_panel_open(term(2)));
    assert_eq!(app.take_saved(), Vec::<SettingEdit>::new());
}

/// Terminal 1's panel open over `cargo test 1` to `3`, passed in 1, 2 and 3
/// seconds, and drawn.
fn timed_panel() -> ClientApp {
    let mut app = agent_beside_a_shell(0);
    let entries = witty_protocol::WireVec::cut(
        (1..=3)
            .map(|id| {
                let mut e = ActivityEntryView::default();
                e.id = id;
                e.command = witty_protocol::WireText::cut(format!("cargo test {id}"));
                e.state = EntryStateView::Passed;
                e.duration_ms = Some(id * 1000);
                e
            })
            .collect(),
    );
    let msg = ServerMsg::Activity {
        term: term(1),
        reset: true,
        entries,
    };
    app.activity_message(term(1), &msg);
    crate::chrome::apply_style(&app.ctx, &app.chrome);
    app.open_panel(term(1));
    app.frame(FrameIn::idle());
    app.frame(FrameIn::idle());
    app.take_sent();
    app
}

/// The fills drawn under `at` inside terminal 1's panel, the panel's own
/// fill left out.
fn row_fills(app: &ClientApp, out: &FullOutput, at: Pos2) -> Vec<Color32> {
    let panel = app.panel_rect(term(1));
    shapes(out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Rect(r)
                if r.rect != panel
                    && panel.contains_rect(r.rect)
                    && r.rect.contains(at)
                    && r.fill.a() > 0 =>
            {
                Some(r.fill)
            }
            _ => None,
        })
        .collect()
}

/// The colour `label` was drawn in.
fn color_of(out: &FullOutput, label: &str) -> Color32 {
    shapes(out)
        .into_iter()
        .find_map(|s| match s {
            Shape::Text(t) if t.galley.text() == label => {
                Some(match t.galley.job.sections[0].format.color {
                    Color32::PLACEHOLDER => t.fallback_color,
                    c => c,
                })
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("{label:?} is drawn"))
}

#[test]
fn the_activity_panel_is_the_raised_shade() {
    let mut app = timed_panel();
    let out = app.frame(FrameIn::idle());
    let panel = app.panel_rect(term(1));
    assert!(
        shapes(&out).into_iter().any(|s| matches!(
            s,
            Shape::Rect(r) if r.rect == panel && r.fill == app.chrome.menu_bar
        )),
        "the panel is filled in menu_bar"
    );
    // At rest a row is unfilled, its duration de-emphasised (`dim` reads on
    // the panel's fill).
    let at = text(&out, "cargo test 2").1.center();
    assert_eq!(row_fills(&app, &out, at), []);
    assert_eq!(color_of(&out, "2.0s"), app.chrome.dim);
    // The shell's panel, with no commands.
    app.open_panel(term(2));
    let out = app.frame(FrameIn::idle());
    assert_eq!(color_of(&out, "No commands yet."), app.chrome.dim);
}

/// The straight lines drawn inside terminal 1's panel: their ends and stroke.
/// A row's mark is drawn with a thicker stroke and is left out.
fn panel_lines(app: &ClientApp, out: &FullOutput) -> Vec<([Pos2; 2], Stroke)> {
    let panel = app.panel_rect(term(1));
    shapes(out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::LineSegment { points, stroke }
                if stroke.width <= 1.0 && points.iter().all(|&p| panel.contains(p)) =>
            {
                Some((*points, *stroke))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn the_panels_edge_is_the_divider() {
    for side in [PanelSide::Right, PanelSide::Left] {
        let mut app = timed_panel();
        app.settings.get_mut().activity_panel.side = side;
        app.relayout();
        let out = app.frame(FrameIn::idle());
        let panel = app.panel_rect(term(1));
        // On the terminal's side, where the panel's width is dragged.
        let x = if side == PanelSide::Left {
            panel.right() - 0.5
        } else {
            panel.left() + 0.5
        };
        let upright: Vec<_> = panel_lines(&app, &out)
            .into_iter()
            .filter(|([a, b], _)| (a.x - b.x).abs() < 0.1)
            .collect();
        let edge = [pos2(x, panel.top()), pos2(x, panel.bottom())];
        assert_eq!(
            upright,
            [(edge, Stroke::new(1.0, app.chrome.divider))],
            "{side:?}"
        );
    }
}

#[test]
fn the_panels_header_has_no_line() {
    let mut app = timed_panel();
    let at = text(&app.frame(FrameIn::idle()), "cargo test 1").1.center();
    let out = app.frame(FrameIn::new(vec![Event::PointerMoved(at)]).after(0.1));
    let level: Vec<_> = panel_lines(&app, &out)
        .into_iter()
        .filter(|([a, b], _)| (a.y - b.y).abs() < 0.1)
        .collect();
    assert_eq!(level, []);
    // The room the line had is still there: the first row starts 40 points
    // under the panel's top, as it did with the line.
    let panel = app.panel_rect(term(1));
    let row = shapes(&out)
        .into_iter()
        .find_map(|s| match s {
            Shape::Rect(r) if r.fill == app.chrome.hover && r.rect.contains(at) => Some(r.rect),
            _ => None,
        })
        .expect("the hovered first row is filled");
    let below = row.top() - panel.top();
    assert!((below - 40.0).abs() < 0.1, "the first row is {below} under");
}

#[test]
fn an_expanded_row_has_the_active_fill() {
    let mut app = timed_panel();
    let at = text(&app.frame(FrameIn::idle()), "cargo test 1").1.center();
    app.frame(vec![Event::PointerMoved(at), primary(at, true)]);
    app.frame(FrameIn::new(vec![primary(at, false)]).after(0.1));
    assert!(app.mirror.activity_panels()[&term(1)].is_expanded(1));
    // The pointer off the panel, over the terminal.
    let off = app.pane_rects(term(1)).0.left_center();
    let out = app.frame(FrameIn::new(vec![Event::PointerMoved(off)]).after(0.1));
    let at = text(&out, "cargo test 1").1.center();
    assert_eq!(row_fills(&app, &out, at), [app.chrome.active]);
    // `dim` is not guarded on a filled row: the duration there is `text`.
    assert_eq!(color_of(&out, "1.0s"), app.chrome.text);
    let rest = text(&out, "cargo test 2").1.center();
    assert_eq!(
        row_fills(&app, &out, rest),
        [],
        "the other rows stay unfilled"
    );
}

#[test]
fn an_outputs_box_is_a_field() {
    let mut app = timed_panel();
    let at = text(&app.frame(FrameIn::idle()), "cargo test 1").1.center();
    app.frame(vec![Event::PointerMoved(at), primary(at, true)]);
    app.frame(FrameIn::new(vec![primary(at, false)]).after(0.1));
    app.deliver(ServerMsg::ActivityOutput {
        term: term(1),
        entry: 1,
        text: witty_protocol::WireText::cut("ok: 3 passed"),
        truncated: false,
    });
    app.frame(FrameIn::idle());
    let out = app.frame(FrameIn::idle());
    let shown = text(&out, "ok: 3 passed").1.center();
    // The innermost fill under the output's text is its box.
    let fills = row_fills(&app, &out, shown);
    assert_eq!(fills.last(), Some(&app.chrome.field), "{fills:?}");
    assert_ne!(
        app.chrome.field,
        app.ctx.global_style().visuals.extreme_bg_color
    );
}

#[test]
fn a_hovered_row_has_the_hover_fill() {
    let mut app = timed_panel();
    let at = text(&app.frame(FrameIn::idle()), "cargo test 2").1.center();
    let out = app.frame(FrameIn::new(vec![Event::PointerMoved(at)]).after(0.1));
    assert_eq!(row_fills(&app, &out, at), [app.chrome.hover]);
    assert_eq!(color_of(&out, "2.0s"), app.chrome.text);
}

mod copy;
mod presses;
mod resize;
mod selection;

pub(super) use selection::{big_frame, selected_activity_output};
