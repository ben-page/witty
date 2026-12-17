//! A window losing focus closes every menu open in it: the bar's menus,
//! their submenus, a pane's context menu and the Overview's row menu. The
//! signal is the `WindowFocused(false)` event: a frame without it, focused
//! or not, closes nothing.

use egui::{Event, FullOutput, Modifiers, PointerButton, Popup, Pos2};

use super::tests::{click, entry_at, menu_frame, two_tabs};
use crate::app::ClientApp;
use crate::app::overview_tests::with_overview;
use crate::app::test_support::{FrameIn, shapes, term, term_view};
use crate::test_events::{button, press_with};

/// The frame after a menu opens.
#[derive(Clone, Copy, Debug)]
enum Next {
    /// The window loses focus: the event, and the window unfocused.
    FocusLoss,
    /// Nothing happens (the control).
    Idle,
    /// The window reads as unfocused, with no event.
    Unfocused,
}

impl Next {
    fn input(self) -> FrameIn {
        match self {
            Self::FocusLoss => FrameIn::new(vec![Event::WindowFocused(false)]).focused(false),
            Self::Idle => FrameIn::idle(),
            Self::Unfocused => FrameIn::idle().focused(false),
        }
    }
}

/// Whether a text ending in `label` is drawn in `out`.
fn drawn(out: &FullOutput, label: &str) -> bool {
    shapes(out)
        .into_iter()
        .any(|s| matches!(s, egui::Shape::Text(t) if t.galley.text().ends_with(label)))
}

/// Where the menu bar drew the title `title` (exactly that text).
fn title_at(out: &FullOutput, title: &str) -> Pos2 {
    shapes(out)
        .into_iter()
        .find_map(|s| match s {
            egui::Shape::Text(t) if t.galley.text() == title => {
                Some(t.galley.rect.translate(t.pos.to_vec2()).center())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("{title:?} is drawn"))
}

/// Idle frames until the window settles (a new drop-down's first frame
/// only sizes it). Returns the last.
fn settled(app: &mut ClientApp) -> FullOutput {
    let mut out = menu_frame(app, Vec::new());
    for _ in 0..3 {
        out = menu_frame(app, Vec::new());
    }
    out
}

/// Opens a menu with the mouse; returns an entry it draws.
type Opener = fn(&mut ClientApp) -> &'static str;

/// Edit, clicked in the bar.
fn edit(app: &mut ClientApp) -> &'static str {
    let out = settled(app);
    click(app, entry_at(&out, "Edit"));
    "Find…"
}

/// Tab, clicked in the bar, then its Tab Position entry: the submenu.
fn tab_position(app: &mut ClientApp) -> &'static str {
    let out = settled(app);
    click(app, title_at(&out, "Tab"));
    let out = settled(app);
    click(app, entry_at(&out, "Tab Position"));
    "Bottom"
}

/// A secondary click over terminal 1, which does not report: its pane's
/// context menu.
fn pane_menu(app: &mut ClientApp) -> &'static str {
    settled(app);
    let p = app.pane_rects(term(1)).0.center();
    menu_frame(app, vec![Event::PointerMoved(p)]);
    menu_frame(
        app,
        vec![
            button(p, PointerButton::Secondary, true, Modifiers::NONE),
            button(p, PointerButton::Secondary, false, Modifiers::NONE),
        ],
    );
    "Split Right"
}

const OPENERS: [(&str, Opener); 3] = [
    ("Edit", edit),
    ("Tab ▸ Tab Position", tab_position),
    ("the pane menu", pane_menu),
];

/// The two-tab window with `open`'s menu open and drawn: its entry.
fn opened(name: &str, open: Opener) -> (ClientApp, &'static str) {
    let mut app = two_tabs();
    crate::chrome::install_fonts(&app.ctx);
    app.add_term(term(1), term_view(80, 24, 0, 0));
    let entry = open(&mut app);
    let out = settled(&mut app);
    assert!(Popup::is_any_open(&app.ctx), "{name}: a popup opens");
    assert!(drawn(&out, entry), "{name}: {entry:?} is drawn");
    (app, entry)
}

#[test]
fn a_focus_loss_closes_every_open_menu() {
    for (name, open) in OPENERS {
        let (mut app, entry) = opened(name, open);
        let out = app.frame(Next::FocusLoss.input());
        assert!(!Popup::is_any_open(&app.ctx), "{name}: a popup stays open");
        assert!(!drawn(&out, entry), "{name}: {entry:?} is drawn");
        // The window is focused again: the menu stays closed.
        let out = settled(&mut app);
        assert!(!Popup::is_any_open(&app.ctx), "{name}: a popup reopened");
        assert!(!drawn(&out, entry), "{name}: {entry:?} is drawn again");
    }
}

/// The reopened-submenu check pins egui's own reset of the open submenu
/// (`MenuState`), not Witty code.
#[test]
fn a_reopened_menu_does_not_reopen_the_submenu_a_focus_loss_closed() {
    let (mut app, entry) = opened("Tab ▸ Tab Position", tab_position);
    app.frame(Next::FocusLoss.input());
    let out = settled(&mut app);
    click(&mut app, title_at(&out, "Tab"));
    let out = settled(&mut app);
    assert!(drawn(&out, "Tab Position"), "the Tab menu reopens");
    assert!(!drawn(&out, entry), "its submenu reopens with it");
}

#[test]
fn a_frame_without_the_event_keeps_every_menu_open() {
    for next in [Next::Idle, Next::Unfocused] {
        for (name, open) in OPENERS {
            let (mut app, entry) = opened(name, open);
            let out = app.frame(next.input());
            assert!(Popup::is_any_open(&app.ctx), "{name}, {next:?}: closed");
            assert!(
                drawn(&out, entry),
                "{name}, {next:?}: {entry:?} is not drawn"
            );
        }
    }
}

#[test]
fn a_focus_loss_closes_the_overview_s_row_menu_and_the_overview_stays() {
    let ctrl = Modifiers {
        ctrl: true,
        command: true,
        ..Modifiers::NONE
    };
    let menu_open = |app: &ClientApp| app.overview.as_ref().is_some_and(|ov| ov.menu().is_some());
    // One of the row menu's entries, drawn nowhere else.
    let entry = "Move to New Window";
    for next in [Next::FocusLoss, Next::Idle, Next::Unfocused] {
        let mut app = with_overview();
        app.frame(FrameIn::new(vec![press_with(egui::Key::Enter, ctrl)]).after(0.1));
        let out = app.frame(FrameIn::idle().after(0.1));
        assert!(menu_open(&app), "{next:?}: the row menu opens");
        assert!(drawn(&out, entry), "{next:?}: {entry:?} is not drawn");
        let out = app.frame(next.input());
        assert!(app.overview.is_some(), "{next:?}: the Overview closed");
        match next {
            Next::FocusLoss => {
                assert!(!menu_open(&app), "the row menu stays open");
                assert!(!drawn(&out, entry), "{entry:?} is drawn");
                // The window is focused again: the menu stays closed.
                let out = app.frame(FrameIn::idle());
                assert!(!menu_open(&app), "the row menu reopened");
                assert!(!drawn(&out, entry), "{entry:?} is drawn again");
                assert!(app.overview.is_some(), "the Overview closed");
            }
            Next::Idle | Next::Unfocused => {
                assert!(menu_open(&app), "{next:?}: the row menu closed");
                assert!(drawn(&out, entry), "{next:?}: {entry:?} is not drawn");
            }
        }
    }
}
