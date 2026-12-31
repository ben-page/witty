//! The tooltip of a row whose name was cut, on every surface that has one:
//! the menu bar's lists by mouse and from the keyboard, a context menu's
//! workspaces, the palette and the workspace picker; and that keys never
//! show it.

use std::cell::RefCell;

use egui::{Event, Key, Order, Pos2, Rect, Ui, vec2};
use witty_config::{Profile, default_profiles};
use witty_protocol::{SessionView, TabView, WireChars, WirePath};

use super::*;
use crate::chrome::ChromeColors;
use crate::command::SwitcherEntry;
use crate::menus::hints::HintFacts;
use crate::menus::mode::MenuBarMode;
use crate::menus::tree::TOP_MENUS;
use crate::menus::{OverviewButton, menu_bar, menu_entries, tab_menu};
use crate::palette::{Palette, PaletteSource};
use crate::profiles::ProfileSource;
use crate::test_events::{click_at, commit, press, text};
use crate::test_frame::{Drawn, HeadlessUi};
use crate::workspaces::{WorkspaceSource, workspace_switcher};

/// The Tab menu's index in the bar.
const TAB_MENU: usize = 3;
/// Frames the pointer rests: a second of egui's clock, long enough for a
/// tooltip to show.
const REST: usize = 60;

fn colors() -> ChromeColors {
    crate::chrome::chrome_colors(&witty_config::scheme("crisp-dark").expect("a built-in scheme"))
}

/// A name of 60 columns of `c`, over both limits.
fn long(c: char) -> String {
    String::from(c).repeat(60)
}

/// [`long`] as a list shows it.
fn cut(c: char) -> String {
    format!("{}…", String::from(c).repeat(47))
}

/// A window whose lists hold, of each kind, names that are cut and one that
/// is not.
struct Lists {
    tabs: Vec<TabView>,
    workspaces: Vec<SwitcherEntry>,
    closed: Vec<SessionView>,
    profiles: Vec<Profile>,
}

impl Lists {
    fn new() -> Self {
        let tab = |id: u64, title: &str| {
            let mut t = TabView::default();
            t.id = TabId::from(id);
            t.title = WireChars::cut(title);
            t
        };
        let workspace = |id: u64, name: &str, elsewhere: bool| SwitcherEntry {
            id: WorkspaceId::from(id),
            name: name.to_owned(),
            here: id == 1,
            elsewhere,
            needs_you: 0,
        };
        let closed = |id: u64, title: &str, cwd: &str| {
            let mut s = SessionView::default();
            s.id = SessionId::from(id);
            s.title = WireChars::cut(title);
            s.cwd = WirePath::new(cwd);
            s
        };
        let mut profiles = default_profiles();
        let mut wordy = profiles[0].clone();
        wordy.name = long('p');
        profiles.push(wordy);
        Self {
            tabs: vec![tab(1, "zsh"), tab(2, &long('t'))],
            workspaces: vec![
                workspace(1, "witty", false),
                workspace(2, &long('w'), true),
                workspace(3, "notes", false),
                workspace(4, &long('i'), false),
            ],
            closed: vec![
                closed(7, &long('c'), "/tmp"),
                closed(8, "vim", &format!("/{}", long('f'))),
                closed(9, "htop", "/src"),
            ],
            profiles,
        }
    }

    fn facts(&self) -> WindowFacts<'_> {
        WindowFacts {
            tabs: &self.tabs,
            active_tab: self.tabs.first().map(|t| t.id),
            workspaces: &self.workspaces,
            closed: &self.closed,
            profiles: &self.profiles,
            has_workspace: true,
            workspace: Some(WorkspaceId::from(1)),
            ..WindowFacts::empty()
        }
    }
}

/// A surface drawn by `draw` in a headless window, a frame at a time.
struct Surface<'a> {
    h: HeadlessUi,
    draw: Box<dyn FnMut(&mut Ui) + 'a>,
}

impl<'a> Surface<'a> {
    /// The pointer starts in the window's far corner, on nothing.
    fn new(draw: impl FnMut(&mut Ui) + 'a) -> Self {
        let mut h = HeadlessUi::new(vec2(1440.0, 900.0));
        h.frame(vec![Event::PointerMoved(Pos2::new(1430.0, 890.0))], |_| {});
        Self {
            h,
            draw: Box::new(draw),
        }
    }

    /// One frame with `events`.
    fn step(&mut self, events: Vec<Event>) -> Drawn {
        self.h.frame(events, &mut self.draw)
    }

    /// A frame with `events`, then [`REST`] without; the last one.
    fn rest(&mut self, events: Vec<Event>) -> Drawn {
        self.step(events);
        (1..REST).for_each(|_| {
            self.step(Vec::new());
        });
        self.step(Vec::new())
    }

    /// Where `text` is drawn once everything has settled.
    fn find(&mut self, text: &str) -> Pos2 {
        self.rest(Vec::new()).text_rect(text).center()
    }

    /// Rests the mouse on the text `text`.
    fn hover(&mut self, text: &str) -> Drawn {
        let at = self.find(text);
        self.rest(vec![Event::PointerMoved(at)])
    }

    /// Clicks the text `text`.
    fn click(&mut self, text: &str) {
        let at = self.find(text);
        self.step(vec![Event::PointerMoved(at)]);
        self.rest(click_at(at));
    }

    /// Whether the last frame showed a tooltip.
    fn tooltip(&self) -> bool {
        self.h.ctx.memory(|m| {
            m.areas()
                .visible_layer_ids()
                .iter()
                .any(|l| l.order == Order::Tooltip)
        })
    }

    /// Asserts that hovering the row `row` shows `whole` in a tooltip.
    fn assert_shows(&mut self, row: &str, whole: &str) {
        let drawn = self.hover(row);
        assert!(self.tooltip(), "no tooltip over {row:?}");
        assert!(drawn.has_text(whole), "the tooltip of {row:?}: {whole:?}");
    }

    /// Asserts that hovering the row `row` shows no tooltip.
    fn assert_none(&mut self, row: &str) {
        self.hover(row);
        assert!(!self.tooltip(), "a tooltip over {row:?}");
    }
}

/// The menu bar in `mode`, for `facts`.
fn bar(facts: WindowFacts<'_>, mode: MenuBarMode) -> Surface<'_> {
    let colors = colors();
    let overview = OverviewButton {
        count: 0,
        open: false,
        shown: false,
    };
    let hints = HintFacts {
        witty_mode: true,
        hints: witty_config::MenuHints::Never,
        held: false,
    };
    Surface::new(move |ui| {
        egui::Panel::top("witty-menu").show(ui, |ui| {
            let _ = menu_bar(ui, &facts, &mode, None, &colors, overview, hints);
        });
    })
}

/// The menu bar for `facts` with the list `list` of the menu `menu` opened
/// with the mouse.
fn mouse_list<'a>(facts: WindowFacts<'a>, menu: &str, list: &str) -> Surface<'a> {
    let mut s = bar(facts, MenuBarMode::Off);
    s.click(menu);
    s.hover(list);
    s
}

/// Menu mode with the Tab menu's Go to Tab list open.
fn go_to_tab_mode(facts: &WindowFacts<'_>) -> MenuBarMode {
    let go = menu_entries(&TOP_MENUS[TAB_MENU], facts)
        .iter()
        .position(|e| e.label == "Go to Tab")
        .expect("the Tab menu has Go to Tab");
    MenuBarMode::Open(vec![TAB_MENU, go])
}

/// The palette's rows from the workspaces and the profiles of `facts`.
fn palette_of(facts: &WindowFacts<'_>) -> Palette {
    let mut rows = Vec::new();
    WorkspaceSource.entries(facts, &mut rows);
    ProfileSource.entries(facts, &mut rows);
    Palette::new(rows)
}

/// The palette `p` open over a window with `facts`.
fn palette<'a>(p: &'a RefCell<Palette>, facts: WindowFacts<'a>) -> Surface<'a> {
    let colors = colors();
    Surface::new(move |ui| {
        let _ = crate::palette::show(ui.ctx(), &mut p.borrow_mut(), &facts, None, &colors);
    })
}

#[test]
fn a_menu_s_list_opened_with_the_mouse_shows_a_cut_name_whole() {
    let lists = Lists::new();
    let mut tabs = mouse_list(lists.facts(), "Tab", "Go to Tab");
    tabs.assert_shows(&cut('t'), &long('t'));
    tabs.assert_none("zsh");
    let mut switch = mouse_list(lists.facts(), "Workspace", "Switch to Workspace");
    // The mark of a workspace shown elsewhere is no part of its name.
    switch.assert_shows(&format!("{} (in another window)", cut('w')), &long('w'));
    switch.assert_shows(&cut('i'), &long('i'));
    switch.assert_none("notes");
    let mut to = mouse_list(lists.facts(), "Workspace", "Move Tab to Workspace");
    to.assert_shows(&cut('i'), &long('i'));
    to.assert_none("notes");
}

#[test]
fn a_greyed_menu_entry_shows_its_cut_name_whole() {
    let lists = Lists::new();
    let facts = WindowFacts {
        has_workspace: false,
        ..lists.facts()
    };
    let mut tabs = mouse_list(facts, "Tab", "Go to Tab");
    tabs.assert_shows(&cut('t'), &long('t'));
    tabs.assert_none("zsh");
}

#[test]
fn recently_closed_shows_the_whole_label_when_either_part_was_cut() {
    let lists = Lists::new();
    let mut closed = mouse_list(lists.facts(), "Tab", "Recently Closed");
    closed.assert_shows(
        &format!("{} — /tmp", cut('c')),
        &format!("{} — /tmp", long('c')),
    );
    closed.assert_shows(
        &format!("vim — …{}", "f".repeat(31)),
        &format!("vim — /{}", long('f')),
    );
    closed.assert_none("htop — /src");
}

#[test]
fn a_menu_opened_from_the_keyboard_shows_a_cut_name_under_the_mouse() {
    let lists = Lists::new();
    let facts = lists.facts();
    let mut tabs = bar(facts, go_to_tab_mode(&facts));
    tabs.assert_shows(&cut('t'), &long('t'));
    tabs.assert_none("zsh");
}

#[test]
fn a_context_menu_s_workspaces_show_a_cut_name_whole() {
    let lists = Lists::new();
    let facts = lists.facts();
    let styles = crate::chrome::menu_styles(&HeadlessUi::new(vec2(1.0, 1.0)).ctx, &colors());
    let mut menu = Surface::new(move |ui| {
        egui::CentralPanel::default().show(ui, |ui| tab_menu(ui, &facts, &styles));
    });
    menu.click("Move to Workspace");
    menu.assert_shows(&format!("{} (in another window)", cut('w')), &long('w'));
    menu.assert_none("notes");
}

#[test]
fn a_palette_row_shows_a_cut_name_whole_greyed_or_not() {
    let lists = Lists::new();
    let facts = lists.facts();
    let p = RefCell::new(palette_of(&facts));
    // With one tab it cannot move: its rows are greyed.
    let alone = WindowFacts {
        tabs: &lists.tabs[..1],
        ..facts
    };
    let mut rows = palette(&p, alone);
    for (row, whole) in [
        ("Switch to Workspace", 'w'),
        ("Move Tab to Workspace", 'w'),
        ("New Tab", 'p'),
    ] {
        rows.assert_shows(&format!("{row}: {}", cut(whole)), &long(whole));
    }
    rows.assert_none("Switch to Workspace: notes");
    rows.assert_none("Move Tab to Workspace: notes");
    rows.assert_none(&format!("New Tab: {}", lists.profiles[0].name));
}

#[test]
fn a_palette_row_whose_workspace_is_gone_shows_no_tooltip() {
    let lists = Lists::new();
    let facts = lists.facts();
    let p = RefCell::new(palette_of(&facts));
    let gone = WindowFacts {
        workspaces: &lists.workspaces[..1],
        ..facts
    };
    palette(&p, gone).assert_none(&format!("Switch to Workspace: {}", cut('i')));
}

#[test]
fn the_workspace_picker_s_list_shows_a_cut_name_whole() {
    let lists = Lists::new();
    let colors = colors();
    let button = Rect::from_min_size(Pos2::new(8.0, 4.0), vec2(120.0, 30.0));
    let tab_bar = Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 40.0));
    let mut picker = Surface::new(|ui| {
        let _ = workspace_switcher(
            ui,
            button,
            tab_bar,
            &lists.facts(),
            "witty",
            &colors,
            crate::workspaces::PickerMoves::default(),
        );
    });
    picker.rest(Vec::new());
    picker.rest(click_at(button.center()));
    picker.assert_shows(&format!("{} (in another window)", cut('w')), &long('w'));
    picker.assert_shows(&cut('i'), &long('i'));
    picker.assert_none("notes");
}

/// `open` drawn over a pointer already at rest where the row `row` will be,
/// as keys open a list: asserts that no tooltip shows until the pointer
/// moves, that each of `keys` hides it until the pointer moves again, and
/// that the list opened again waits again.
fn assert_waits_for_the_mouse<'a>(
    mut open: impl FnMut() -> Surface<'a>,
    row: &str,
    whole: &str,
    keys: Vec<Event>,
) {
    let at = open().find(row);
    let mut s = open();
    // The pointer comes to rest there before the list is drawn.
    let mut draw = std::mem::replace(&mut s.draw, Box::new(|_| {}));
    s.rest(vec![Event::PointerMoved(at)]);
    std::mem::swap(&mut s.draw, &mut draw);
    assert!(s.rest(Vec::new()).has_text(row), "the row is drawn");
    assert!(!s.tooltip(), "a tooltip over a pointer at rest");
    for (i, key) in keys.into_iter().enumerate() {
        let what = format!("{key:?}");
        s.rest(vec![key.clone()]);
        assert!(!s.tooltip(), "{what} shows a tooltip");
        // Several frames of motion that end as the key arrives: egui takes
        // the pointer to be moving for a little longer.
        #[allow(clippy::cast_precision_loss)] // test: small counts
        let nudge = |n: usize| Event::PointerMoved(at + vec2((i * 4 + n) as f32 + 1.0, 0.0));
        for n in 0..3 {
            s.step(vec![nudge(n)]);
        }
        let drawn = s.rest(Vec::new());
        assert!(s.tooltip() && drawn.has_text(whole), "{what}: moved, none");
        s.step(vec![nudge(3), key]);
        assert!(!s.tooltip(), "{what} hides it at once");
        s.rest(Vec::new());
        assert!(!s.tooltip(), "{what}: the tooltip is back by itself");
    }
    // Closed while its tooltip shows, then opened again over the pointer.
    s.rest(vec![Event::PointerMoved(at)]);
    assert!(s.tooltip(), "moved back, none");
    std::mem::swap(&mut s.draw, &mut draw);
    s.rest(Vec::new());
    std::mem::swap(&mut s.draw, &mut draw);
    assert!(s.rest(Vec::new()).has_text(row), "the row is drawn again");
    assert!(
        !s.tooltip(),
        "a tooltip over a pointer at rest, opened again"
    );
}

#[test]
fn a_palette_s_tooltip_waits_for_the_mouse_and_a_key_hides_it() {
    let lists = Lists::new();
    let facts = lists.facts();
    let p = RefCell::new(palette_of(&facts));
    let row = format!("Switch to Workspace: {}", cut('i'));
    // The arrows are consumed before the rows are drawn; the typed text and
    // the input method's keep the row where it is.
    assert_waits_for_the_mouse(
        || {
            *p.borrow_mut() = palette_of(&facts);
            palette(&p, facts)
        },
        &row,
        &long('i'),
        vec![
            press(Key::ArrowDown),
            press(Key::ArrowUp),
            text(" "),
            commit(" "),
            Event::Paste(" ".to_owned()),
        ],
    );
}

#[test]
fn a_keyboard_menu_s_tooltip_waits_for_the_mouse_and_a_key_hides_it() {
    let lists = Lists::new();
    let facts = lists.facts();
    assert_waits_for_the_mouse(
        || bar(facts, go_to_tab_mode(&facts)),
        &cut('t'),
        &long('t'),
        vec![press(Key::ArrowDown)],
    );
}

/// The width of the text `text` in `drawn`.
fn width(drawn: &Drawn, text: &str) -> f32 {
    drawn.text_rect(text).width()
}

#[test]
fn a_second_name_at_the_same_place_has_the_width_it_has_alone() {
    let lists = Lists::new();
    let facts = lists.facts();
    let row = |c: char| format!("Switch to Workspace: {}", cut(c));
    let only = |p: &RefCell<Palette>, c: char| {
        p.borrow_mut()
            .set_query(&format!("switch{}", long(c)), |_| true);
    };
    let alone = {
        let p = RefCell::new(palette_of(&facts));
        only(&p, 'w');
        width(&palette(&p, facts).hover(&row('w')), &long('w'))
    };
    let p = RefCell::new(palette_of(&facts));
    only(&p, 'i');
    let mut rows = palette(&p, facts);
    let first = rows.find(&row('i'));
    let narrow = width(&rows.hover(&row('i')), &long('i'));
    assert!(narrow < alone, "{narrow} is no narrower than {alone}");
    only(&p, 'w');
    let second = rows.find(&row('w'));
    assert!(
        (first.y - second.y).abs() < 0.5,
        "one place: {first:?} {second:?}"
    );
    assert_eq!(width(&rows.hover(&row('w')), &long('w')), alone);
}

/// A row whose whole name is `name` as it is each frame.
fn renamed(name: &RefCell<String>) -> Surface<'_> {
    Surface::new(move |ui| {
        let row = ui.button("row");
        whole_tooltip(&row, Uncut::Tab(TabId::from(1)), || {
            Some(Cow::Owned(name.borrow().clone()))
        });
    })
}

#[test]
fn a_name_that_grows_while_its_tooltip_shows_has_the_width_it_has_alone() {
    let longer = "make check ".repeat(8);
    let name = RefCell::new(longer.clone());
    let alone = width(&renamed(&name).hover("row"), &longer);
    let name = RefCell::new("make".to_owned());
    let mut row = renamed(&name);
    assert!(width(&row.hover("row"), "make") < alone);
    name.borrow_mut().clone_from(&longer);
    assert_eq!(width(&row.rest(Vec::new()), &longer), alone);
}

#[test]
fn the_whole_text_is_built_only_while_the_tooltip_shows() {
    let built = RefCell::new(0);
    let mut s = Surface::new(|ui| {
        let row = ui.button("row");
        whole_tooltip(&row, Uncut::Profile(0), || {
            *built.borrow_mut() += 1;
            Some(Cow::Borrowed("whole"))
        });
        // Not under the pointer: never built.
        let other = ui.button("other");
        whole_tooltip(&other, Uncut::Profile(1), || {
            panic!("built with no tooltip")
        });
    });
    let at = s.find("row");
    s.step(vec![Event::PointerMoved(at)]);
    s.step(Vec::new());
    assert_eq!(*built.borrow(), 0, "built before the tooltip shows");
    assert!(s.rest(Vec::new()).has_text("whole"));
    assert!(*built.borrow() > 0);
}
