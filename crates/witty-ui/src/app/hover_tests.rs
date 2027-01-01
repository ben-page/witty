//! A hover card or tooltip never shows over, or under, a dialog, a sheet or
//! a menu (`crate::hover`): it goes when one opens with the pointer left
//! where it was, and none opens while one is open.

use egui::{Event, Key, Modifiers, Order, Pos2};
use witty_protocol::{OverviewRequest, TabId};

use super::ClientApp;
use super::overview_tests::{select_term, with_overview};
use super::tab_bar_tests::two_tabs;
use super::test_support::{FrameIn, button, term};
use crate::command::Command;
use crate::test_events::press_with;

/// Whether the last frame drew a tooltip.
fn tooltip(app: &ClientApp) -> bool {
    app.ctx.memory(|m| {
        let layers = m.areas().visible_layer_ids();
        layers.iter().any(|l| l.order == Order::Tooltip)
    })
}

/// Runs `n` frames with no events; whether any but the first drew a
/// tooltip. A dialog's first frame sizes it unseen.
fn tooltip_later(app: &mut ClientApp, n: usize) -> bool {
    app.frame(FrameIn::idle().after(0.02));
    (0..n).any(|_| {
        app.frame(FrameIn::idle().after(0.5));
        tooltip(app)
    })
}

/// Rests the pointer at `at` until a tooltip shows.
fn rest(app: &mut ClientApp, at: Pos2) {
    app.frame(vec![Event::PointerMoved(at)]);
    app.frame(FrameIn::idle());
    app.frame(FrameIn::idle());
}

/// The commands that open a dialog, and the one that opens the Overview.
fn openers() -> Vec<Command> {
    let tab = TabId::from(1);
    vec![
        Command::OpenSettings,
        Command::OpenPalette,
        Command::ShowShortcuts,
        Command::ShowTabMarkers,
        Command::ShowAbout,
        Command::WorkspaceManager,
        Command::AgentMessages,
        Command::NewWorkspace,
        Command::RenameWorkspace,
        Command::RenameTab(tab),
        Command::QuitAll,
        Command::OpenLayout,
        Command::OpenOverview,
    ]
}

/// Asserts that what `command` opens is open.
fn assert_opened(app: &ClientApp, command: Command) {
    assert!(
        app.dialog.is_open() || app.overview.is_some(),
        "{command:?} opens nothing"
    );
}

#[test]
fn a_tabs_card_goes_when_a_dialog_or_the_overview_opens() {
    let mut stayed = Vec::new();
    for command in openers() {
        let mut app = two_tabs();
        let tab = app.windows.tab_rects()[1].center();
        rest(&mut app, tab);
        assert!(tooltip(&app), "the tab's card shows");
        app.run(command);
        if tooltip_later(&mut app, 8) {
            stayed.push(command);
        }
        assert_opened(&app, command);
    }
    assert!(stayed.is_empty(), "the card stays over {stayed:?}");
}

/// Whether a tab's card shows, and not a dialog's own tooltip: only the
/// card names the other tab's terminal by its status.
fn tabs_card(app: &ClientApp, out: &egui::FullOutput) -> bool {
    tooltip(app)
        && super::test_support::shapes(out)
            .into_iter()
            .any(|s| matches!(s, egui::Shape::Text(t) if t.galley.text() == "Idle"))
}

#[test]
fn no_card_opens_under_a_dialog_or_the_overview() {
    for command in openers() {
        let mut app = two_tabs();
        let tab = app.windows.tab_rects()[1].center();
        app.run(command);
        for _ in 0..3 {
            app.frame(FrameIn::idle());
        }
        assert_opened(&app, command);
        app.frame(vec![Event::PointerMoved(tab)]);
        for _ in 0..4 {
            let out = app.frame(FrameIn::idle());
            assert!(!tabs_card(&app, &out), "a card under {command:?}");
        }
    }
    let mut app = two_tabs();
    let tab = app.windows.tab_rects()[1].center();
    rest(&mut app, tab);
    let out = app.frame(FrameIn::idle());
    assert!(tabs_card(&app, &out), "the card, with nothing open");
}

/// Opens the Tab menu in menu mode.
fn open_tab_menu(app: &mut ClientApp) {
    app.toggle_menu_mode();
    app.frame(FrameIn::new(vec![press_with(Key::T, Modifiers::NONE)]).after(0.1));
}

#[test]
fn a_tabs_card_goes_when_a_menu_opens_from_the_keyboard() {
    let mut app = two_tabs();
    let tab = app.windows.tab_rects()[1].center();
    rest(&mut app, tab);
    assert!(tooltip(&app), "the tab's card shows");
    open_tab_menu(&mut app);
    assert!(!tooltip_later(&mut app, 8), "the card stays by a menu");
}

/// The Overview over the panes, the pointer resting on its Close button,
/// whose tooltip shows.
fn over_the_overviews_close() -> ClientApp {
    let mut app = with_overview();
    select_term(&mut app, term(1));
    let out = app.frame(FrameIn::idle());
    rest(&mut app, button(&out, "Close").center());
    assert!(tooltip(&app), "the button's tooltip shows");
    app
}

#[test]
fn the_overviews_tooltips_go_when_something_opens_over_it() {
    type Open = fn(&mut ClientApp);
    let openers: [(&str, Open); 3] = [
        ("the row menu", |app| {
            let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
            app.frame(FrameIn::new(vec![press_with(Key::Enter, ctrl)]).after(0.1));
            assert!(app.overview.as_ref().is_some_and(|ov| ov.menu().is_some()));
        }),
        ("a menu of the bar", open_tab_menu),
        ("Settings", |app| app.run(Command::OpenSettings)),
    ];
    let mut stayed = Vec::new();
    for (name, open) in openers {
        let mut app = over_the_overviews_close();
        open(&mut app);
        if tooltip_later(&mut app, 8) {
            stayed.push(name);
        }
    }
    assert!(stayed.is_empty(), "the tooltip stays by {stayed:?}");
}

#[test]
fn a_tooltip_comes_back_when_the_dialog_closes() {
    let mut app = two_tabs();
    let tab = app.windows.tab_rects()[1].center();
    rest(&mut app, tab);
    app.run(Command::ShowAbout);
    assert!(!tooltip_later(&mut app, 3));
    app.close_dialog();
    app.open_overview(OverviewRequest::Show);
    assert!(!tooltip_later(&mut app, 3));
    app.close_overview();
    assert!(tooltip_later(&mut app, 3), "no card after the dialogs");
}

/// A tooltip that does not show still describes its widget to assistive
/// technology.
#[test]
fn a_covered_button_keeps_its_description() {
    let mut app = over_the_overviews_close();
    app.ctx.enable_accesskit();
    let described = |app: &mut ClientApp| {
        let out = app.frame(FrameIn::idle());
        let update = out.platform_output.accesskit_update.expect("accesskit");
        let tip = Some("Close the Overview");
        update.nodes.iter().any(|(_, n)| n.description() == tip)
    };
    assert!(described(&mut app), "with its tooltip");
    open_tab_menu(&mut app);
    assert!(!tooltip_later(&mut app, 3));
    assert!(described(&mut app), "by a menu");
}
