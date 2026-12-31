//! What a settled frame of the window's chrome allocates, and what it lays out again: whole
//! windows through their own frames, with the chrome's fonts ([`chrome_app`]). An allocation test
//! compares two windows' frames, so it holds whatever egui itself allocates. `tab_bar` tests the
//! tab bar, `menu_bar` the menu bar, `workspace_picker` the workspace picker, `panes` the panes
//! and the menu bar's command count for an agent; the test of all the texts together is here.

use egui::epaint::FontsView;
use egui::{Event, FullOutput, Modifiers, PointerButton, Pos2, Shape};
use witty_config::{MenuHints, TabStyle, WindowMode};
use witty_platform::conformance::allocations;
use witty_protocol::{
    AgentView, BranchView, ContextView, StatusView, TerminalView, WireName, WirePath, WireVec,
    WorkspaceView,
};

use super::ClientApp;
use super::activity_tests::ran_commands;
use super::test_support::{FrameIn, shapes, tabs, term, term_view, text};
use crate::menus::hints::HINT_LIGHT_DELAY;
use crate::test_events::button;
use crate::test_frame::{MARKER_GALLEYS, settled_costs};

mod menu_bar;
mod panes;
mod tab_bar;
mod workspace_picker;

/// The time between two frames (a 60 Hz display).
const STEP: f64 = 1.0 / 60.0;

/// The frames a window runs before a test reads it: egui's own buffers have grown by then.
const SETTLE: usize = 10;

/// What tab `i` is titled: one width for every tab.
fn title(i: u64) -> String {
    format!("tab {i:02}")
}

/// A workspace name of 120 characters, which the picker cuts.
fn long_name() -> String {
    "a long workspace name ".chars().cycle().take(120).collect()
}

/// A workspace named `name` of `n` one-terminal tabs, the first active, each terminal working on
/// a branch of a repo.
fn workspace(n: u64, name: &str) -> WorkspaceView {
    let mut ws = tabs(&(1..=n).map(|i| (i, i)).collect::<Vec<_>>(), 0);
    ws.name = WireName::cut(name);
    for (i, tab) in (1..).zip(ws.tabs.iter_mut()) {
        tab.title = WireName::cut(title(i));
        tab.status = StatusView::Working;
    }
    let terminal = |i| {
        let mut context = ContextView::default();
        context.repo = WirePath::new("/repo/.git".to_owned()).expect("fits");
        context.repo_name = WireName::cut("repo");
        context.branch = BranchView::Named(WireName::cut("main"));
        let mut t = TerminalView::default();
        t.id = term(i);
        t.status = StatusView::Working;
        t.context = Some(context);
        t
    };
    ws.terminals = WireVec::cut((1..=n).map(terminal).collect());
    ws
}

/// A window showing [`workspace`]`(n, name)`, with the chrome's fonts and what `setup` changes
/// before its first frame, settled.
fn chrome_app(n: u64, name: &str, setup: impl FnOnce(&mut ClientApp)) -> ClientApp {
    let mut app = ClientApp::for_test();
    crate::chrome::install_fonts(&app.ctx);
    setup(&mut app);
    app.show(workspace(n, name));
    for i in 1..=n {
        app.add_term(term(i), term_view(80, 24, 0, 0));
    }
    settle(&mut app);
    app
}

/// Makes terminal 1 of `app` an agent that ran `commands` commands: the menu bar shows the pill that
/// counts them. Settled.
fn run_agent(app: &mut ClientApp, commands: u64) {
    let mut view = app.mirror.statuses()[&term(1)].clone();
    view.agent = Some(AgentView::default());
    app.mirror.insert_status(view);
    ran_commands(app, commands);
    settle(app);
}

/// Runs [`SETTLE`] frames.
fn settle(app: &mut ClientApp) {
    for _ in 0..SETTLE {
        step(app, Vec::new());
    }
}

/// One frame, [`STEP`] after the last.
fn step(app: &mut ClientApp, events: Vec<Event>) -> FullOutput {
    app.frame(FrameIn::new(events).after(STEP))
}

/// Presses and releases `with` at `at`, each in its own frame: the release's frame.
fn click(app: &mut ClientApp, at: Pos2, with: PointerButton) -> FullOutput {
    click_with(app, at, with, Modifiers::NONE)
}

/// [`click`] with `mods` on the press and the release.
fn click_with(app: &mut ClientApp, at: Pos2, with: PointerButton, mods: Modifiers) -> FullOutput {
    step(app, vec![Event::PointerMoved(at)]);
    step(app, vec![button(at, with, true, mods)]);
    step(app, vec![button(at, with, false, mods)])
}

/// Where `out` draws exactly the text `wanted`, if it does.
fn text_at(out: &FullOutput, wanted: &str) -> Option<Pos2> {
    shapes(out).into_iter().find_map(|s| match s {
        Shape::Text(t) if t.galley.text() == wanted => Some(t.pos),
        _ => None,
    })
}

/// What an idle frame of `app` allocates. Call it inside [`isolated`](crate::test_frame::isolated): the end of a frame
/// allocates more while other tests' threads wait for egui.
fn frame_cost(app: &mut ClientApp) -> u64 {
    let [cost] = settled_costs(|| [allocations(|| step(app, Vec::new())).1]);
    cost
}

/// How many galleys egui's own cache holds after `out`, a frame of `app` that shows every text of
/// the bars (the Witty mode pill, the Overview button and its count, the menu letters lit or not
/// (`lit`) and, with `picker`, the workspace picker with its name cut) and an agent's pill.
fn egui_galleys(app: &ClientApp, out: &FullOutput, picker: bool, lit: bool) -> usize {
    for shown in ["Witty mode", "Overview", "3", "2 commands"] {
        text(out, shown);
    }
    let shapes = shapes(out);
    let cut = |s: &&Shape| matches!(s, Shape::Text(t) if t.galley.text().ends_with('\u{2026}'));
    assert_eq!(shapes.iter().any(cut), picker, "the picker's cut name");
    let badge = |s: &&Shape| matches!(s, Shape::Rect(r) if r.fill == app.chrome.hint_lit);
    assert_eq!(shapes.iter().any(badge), lit, "lit letters");
    app.ctx.fonts(|f: &FontsView<'_>| f.num_galleys_in_cache())
}

/// The guard for the next text added to a bar or a pill: one drawn with `painter.text`,
/// `ui.label` or anything else that lays out through egui is copied and hashed in every frame, and
/// fails here. Draw it with `kept_text`.
#[test]
fn an_idle_window_lays_out_no_text_through_egui() {
    let name = long_name();
    for style in [TabStyle::Scroll, TabStyle::Wrap] {
        for mode in [WindowMode::Window, WindowMode::Switcher, WindowMode::Single] {
            for hints in [MenuHints::Always, MenuHints::Never] {
                for witty_mode in [true, false] {
                    let what = format!("{style:?}, {mode:?}, {hints:?}, Witty mode {witty_mode}");
                    let mut app = chrome_app(3, &name, |app| {
                        app.settings.choose_tab_style(style);
                        let settings = app.settings.get_mut();
                        settings.workspaces.window_mode = mode;
                        settings.menus.hints = hints;
                        app.witty_mode = witty_mode;
                        app.mirror.set_needs_you(3);
                    });
                    run_agent(&mut app, 2);
                    let picker = true;
                    let out = step(&mut app, Vec::new());
                    let idle = egui_galleys(&app, &out, picker, false);
                    assert_eq!(idle, MARKER_GALLEYS, "{what}");

                    step(&mut app, vec![Event::ModifiersChanged(Modifiers::CTRL)]);
                    app.frame(FrameIn::idle().after(HINT_LIGHT_DELAY));
                    let out = step(&mut app, Vec::new());
                    let lit = witty_mode && hints == MenuHints::Always;
                    let held = egui_galleys(&app, &out, picker, lit);
                    assert_eq!(held, MARKER_GALLEYS, "{what}, Ctrl held");
                }
            }
        }
    }
}
