//! Menu mode in the window: every input event passes through
//! [`menu_event`] before the shortcuts and the terminal see it (except while
//! the search bar or select mode is on: they take every event). Its on-state
//! is the window's keyboard mode; what it keeps while off (the Alt tap) is
//! `ClientApp::menu`. It records the surface it began over (the panes or the
//! Overview, `ClientApp::surface`), and ends when the window loses focus, a
//! dialog opens, or that surface changes: the Overview opened under it, by
//! any route, or closed under it (`ClientApp::end_stale_mode`).

use jetty_protocol::{TabId, TerminalId};

use super::ClientApp;
use crate::command::{Command, PanelItem, WindowFacts, alone_in_tab, only_terminal};
use crate::key_mode::KeyMode;
use crate::key_units::KeyUnit;
use crate::menus::mode::{MenuBarMode, MenuInput, MenuKey, MenuNav, MenuOn, menu_event};
use crate::menus::tree::TOP_MENUS;
use crate::menus::{menu_popup_id, path_entries};

impl ClientApp {
    /// Gives `unit` to menu mode first: `true` when it belongs to menu mode
    /// (every key, with its text, and `Text` while the mode is on), and the
    /// caller skips it. Runs the command an entry's letter picked.
    pub(super) fn menu_mode_event(&mut self, unit: &KeyUnit<'_>) -> bool {
        let on = self.mode.menu_mut().map(std::mem::take);
        let was_on = on.is_some();
        let mut nav = MenuNav::join(on, std::mem::take(&mut self.menu));
        let (commands, consumed) = {
            let cx = self.window_facts();
            let open = |path: &[usize]| path_entries(path, &cx);
            let depth = match &nav.mode {
                MenuBarMode::Open(path) => path.len(),
                _ => 0,
            };
            let ctx = &self.ctx;
            let inside = |pos| {
                ctx.layer_id_at(pos)
                    .is_some_and(|l| (0..depth).any(|d| l.id == menu_popup_id(d)))
            };
            let input = MenuInput {
                tops: TOP_MENUS,
                open_entries: &open,
                bindings: &self.bindings,
                alt_tap: self.settings.get().menus.alt_tap,
                alt_letters: self.settings.get().menus.alt_letters,
                inside_menu: &inside,
            };
            route_in_menu_mode(&mut nav, &input, std::slice::from_ref(unit))
        };
        let (on, keys) = nav.split();
        self.menu = keys;
        match (on, self.mode.menu_mut()) {
            (Some(on), Some(still)) => *still = on,
            (Some(on), None) => {
                // A menu opened with the mouse would sit under the keyboard's.
                egui::Popup::close_all(&self.ctx);
                // One mode at a time: this ends resize mode (the search bar
                // and select mode take every event before menu mode).
                self.enter_mode(KeyMode::Menu(on, self.surface()));
            }
            (None, _) if was_on => self.end_mode(),
            (None, _) => {}
        }
        for c in commands {
            self.run(c);
        }
        consumed > 0
    }

    /// Runs the `menu_mode` action: enters menu mode when it is off, leaves
    /// it when it is on. In practice it only enters: while the mode is on,
    /// [`menu_event`] takes the chord first, and an open dialog (the
    /// palette) has already ended it. Entering ends the other modes.
    pub(super) fn toggle_menu_mode(&mut self) {
        if self.mode.menu().is_some() {
            self.end_mode();
        } else {
            egui::Popup::close_all(&self.ctx);
            self.enter_mode(KeyMode::Menu(MenuOn::bar(), self.surface()));
        }
    }

    /// What the menus and the palette need to know about the window.
    pub(super) fn window_facts(&self) -> WindowFacts<'_> {
        let ws = self.mirror.workspace();
        WindowFacts {
            focused: self.mirror.focused(),
            key_target: self.key_target(),
            closed: self.mirror.closed(),
            tab_style: self.settings.tab_style(),
            tab_position: self.settings.tab_position(),
            has_selection: self.selection.is_some(),
            active_tab: self.active_tab_id(),
            tabs: ws.map_or(&[], |w| w.tabs.as_slice()),
            has_scratch: ws.is_some_and(|w| w.scratch.is_some()),
            bindings: &self.bindings,
            profiles: &self.settings.get().profiles,
            profile_bindings: &self.profiles.bindings,
            workspaces: &self.workspaces.switcher,
            focused_alone: ws
                .zip(self.mirror.focused())
                .is_some_and(|(w, t)| only_terminal(&w.tabs, t)),
            focused_alone_in_tab: ws
                .zip(self.mirror.focused())
                .is_some_and(|(w, t)| alone_in_tab(&w.tabs, t)),
            activity_panel: self
                .mirror
                .focused()
                .map_or_else(PanelItem::default, |t| self.activity_panel_item(t)),
            has_workspace: self.has_workspace(),
            window_mode: self.settings.get().workspaces.window_mode,
            workspace: ws.map(|w| w.id),
            scratch_has_keys: self.scratch_has_keys(),
        }
    }

    /// The window's facts aimed at the terminal `term`, for its context
    /// menu. The scratch terminal: it has the keyboard. A pane: it is the
    /// focused pane and has the keyboard, with its own place in the tabs
    /// (its workspace's only terminal, its tab's only terminal) and its
    /// activity panel.
    pub(super) fn window_facts_for_pane(&self, term: TerminalId) -> WindowFacts<'_> {
        let ws = self.mirror.workspace();
        let window = self.window_facts();
        if ws
            .and_then(|w| w.scratch.as_ref())
            .is_some_and(|s| s.term == term)
        {
            return WindowFacts {
                key_target: Some(term),
                scratch_has_keys: true,
                ..window
            };
        }
        WindowFacts {
            focused: Some(term),
            key_target: Some(term),
            scratch_has_keys: false,
            focused_alone: ws.is_some_and(|w| only_terminal(&w.tabs, term)),
            focused_alone_in_tab: ws.is_some_and(|w| alone_in_tab(&w.tabs, term)),
            activity_panel: self.activity_panel_item(term),
            ..window
        }
    }

    /// The window's facts aimed at `tab`, for its context menu: it is the
    /// active tab, and its focused terminal the focused pane (see
    /// [`Self::window_facts_for_pane`]). A tab that is gone has no target:
    /// its menu's rows are disabled.
    pub(super) fn window_facts_for_tab(&self, tab: TabId) -> WindowFacts<'_> {
        let view = self
            .mirror
            .workspace()
            .and_then(|w| w.tabs.iter().find(|t| t.id == tab));
        match view {
            Some(view) => WindowFacts {
                active_tab: Some(tab),
                ..self.window_facts_for_pane(view.focused)
            },
            None => WindowFacts {
                focused: None,
                key_target: None,
                active_tab: None,
                ..self.window_facts()
            },
        }
    }
}

/// Routes `units` through menu mode: the commands picked, and how many
/// events menu mode consumed (a press and its text are two; none of those
/// reach a terminal).
pub(super) fn route_in_menu_mode(
    nav: &mut MenuNav,
    input: &MenuInput<'_>,
    units: &[KeyUnit<'_>],
) -> (Vec<Command>, usize) {
    let mut commands = Vec::new();
    let mut consumed = 0;
    for unit in units {
        match menu_event(nav, input, unit) {
            None => {}
            Some(MenuKey::Run(c)) => {
                commands.push(c);
                consumed += unit.events();
            }
            Some(MenuKey::Consumed | MenuKey::Left) => consumed += unit.events(),
        }
    }
    (commands, consumed)
}

#[cfg(test)]
mod tests {
    use super::super::test_support::FrameIn;
    use super::*;
    use crate::menus::tree::Entry;
    use egui::{Event, Key, Modifiers, Pos2};
    use jetty_config::default_bindings;

    fn file_menu(path: &[usize]) -> Vec<Entry> {
        let mut v = match path {
            [0] => vec![Entry::command("New Window", Command::NewWindow)],
            _ => Vec::new(),
        };
        crate::menus::tree::assign_letters(&mut v);
        v
    }

    /// Routes `events`, paired into units as the window pairs a frame's.
    fn route(nav: &mut MenuNav, events: &[Event]) -> (Vec<Command>, usize) {
        let mut at = Vec::new();
        crate::key_units::pair_keys(events, &[], &mut at);
        let units: Vec<_> = at.iter().filter_map(|u| u.unit(events)).collect();
        let bindings = default_bindings();
        let outside = |_: Pos2| false;
        let input = MenuInput {
            tops: TOP_MENUS,
            open_entries: &file_menu,
            bindings: &bindings,
            alt_tap: true,
            alt_letters: false,
            inside_menu: &outside,
        };
        route_in_menu_mode(nav, &input, &units)
    }

    fn bar() -> MenuNav {
        let mut nav = MenuNav::default();
        nav.enter();
        nav
    }

    #[test]
    fn menu_mode_swallows_every_key_and_text() {
        let mut nav = bar();
        // (egui-winit sends no `Text` for Escape: its text is a control character.)
        let events = [
            crate::test_events::press(Key::X),
            crate::test_events::text("x"),
            crate::test_events::press(Key::Escape),
        ];
        assert_eq!(route(&mut nav, &events), (Vec::new(), events.len()));
        assert_eq!(nav.mode, MenuBarMode::Off);
    }

    #[test]
    fn the_text_of_the_key_that_runs_an_entry_is_swallowed() {
        let mut nav = bar();
        let events = [
            crate::test_events::press(Key::F),
            crate::test_events::text("f"),
            crate::test_events::press(Key::N),
            crate::test_events::text("n"),
        ];
        assert_eq!(
            route(&mut nav, &events),
            (vec![Command::NewWindow], events.len())
        );
        assert_eq!(nav.mode, MenuBarMode::Off);
        // The next fresh key is the terminal's again.
        assert_eq!(
            route(
                &mut nav,
                &[
                    crate::test_events::press(Key::N),
                    crate::test_events::text("n")
                ]
            ),
            (Vec::new(), 0)
        );
    }

    #[test]
    fn keys_pass_through_while_off() {
        let mut nav = MenuNav::default();
        let events = [
            crate::test_events::press(Key::X),
            crate::test_events::text("x"),
            crate::test_events::press(Key::Escape),
        ];
        assert_eq!(route(&mut nav, &events), (Vec::new(), 0));
    }

    #[test]
    fn a_dialog_or_lost_focus_ends_menu_mode_and_forgets_alt() {
        let alt = |pressed, modifiers| Event::Key {
            key: Key::AltLeft,
            physical_key: Some(Key::AltLeft),
            pressed,
            repeat: false,
            modifiers,
        };
        for (dialog_open, focused, stale) in [
            (false, true, false),
            (true, true, true),
            (false, false, true),
            (true, false, true),
        ] {
            // A frame with the dialog open, the window focused or not.
            let stale_frame = |app: &mut ClientApp| {
                if dialog_open {
                    assert!(app.open_dialog(super::super::Dialog::About));
                }
                app.frame(FrameIn::new(Vec::new()).focused(focused));
                app.close_dialog();
            };
            let mut app = two_tabs();
            app.toggle_menu_mode();
            stale_frame(&mut app);
            assert_eq!(app.mode.menu().is_some(), !stale, "{dialog_open} {focused}");

            // An Alt press before the dialog or the focus loss is forgotten:
            // its release is not a tap.
            let mut app = two_tabs();
            app.frame(vec![alt(true, Modifiers::NONE)]);
            stale_frame(&mut app);
            app.frame(vec![alt(false, Modifiers::ALT)]);
            assert_eq!(app.mode.menu().is_some(), !stale, "{dialog_open} {focused}");
        }
    }

    #[test]
    fn focus_loss_leaves_menu_mode() {
        for mut nav in [bar(), {
            let mut n = MenuNav::default();
            n.open(3);
            n
        }] {
            route(&mut nav, &[Event::WindowFocused(false)]);
            assert_eq!(nav.mode, MenuBarMode::Off);
            // Keys go to the terminal again.
            assert_eq!(
                route(
                    &mut nav,
                    &[
                        crate::test_events::press(Key::X),
                        crate::test_events::text("x")
                    ]
                ),
                (Vec::new(), 0)
            );
        }
    }

    /// A window with two tabs: tab 0 splits terminals 1 and 2 (1 focused),
    /// tab 1 holds terminal 3 alone; terminal 99 is the shown scratch
    /// terminal.
    fn two_tabs() -> ClientApp {
        use super::super::test_support::{split, term, with_scratch};
        use jetty_protocol::{LayoutNode, SplitDir, TabView};
        let mut ws = with_scratch(split(SplitDir::Right, term(1), term(2)), term(99));
        let mut tab = TabView::default();
        tab.id = TabId::from(1);
        tab.layout.nodes = [LayoutNode::Leaf(term(3))].into();
        tab.focused = term(3);
        ws.tabs.try_push(tab).expect("within the cap");
        let mut app = ClientApp::for_test();
        app.show(ws);
        app.mirror.focus(term(1));
        app
    }

    /// One window frame a second after the last, with `events`.
    fn menu_frame(app: &mut ClientApp, events: Vec<Event>) -> egui::FullOutput {
        app.frame(events)
    }

    /// The two-tab window with fonts installed and `path` open in menu
    /// mode, drawn until settled. Returns the last frame.
    fn opened_at(path: &[usize]) -> (ClientApp, egui::FullOutput) {
        let mut app = two_tabs();
        crate::chrome::install_fonts(&app.ctx);
        app.enter_mode(KeyMode::Menu(
            MenuOn {
                mode: MenuBarMode::Open(path.to_vec()),
                highlight: None,
            },
            app.surface(),
        ));
        let mut out = menu_frame(&mut app, Vec::new());
        for _ in 0..3 {
            out = menu_frame(&mut app, Vec::new());
        }
        (app, out)
    }

    /// Where menu mode drew the entry `label` (after its key badge).
    fn entry_at(out: &egui::FullOutput, label: &str) -> Pos2 {
        super::super::test_support::shapes(out)
            .into_iter()
            .find_map(|s| match s {
                egui::Shape::Text(t) if t.galley.text().ends_with(label) => {
                    Some(t.galley.rect.translate(t.pos.to_vec2()).center())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{label:?} is drawn"))
    }

    /// The index of `label` in the level `path` opens, in `app`'s window.
    fn index_of(app: &ClientApp, path: &[usize], label: &str) -> usize {
        path_entries(path, &app.window_facts())
            .iter()
            .position(|e| e.label == label)
            .unwrap_or_else(|| panic!("{label:?} in {path:?}"))
    }

    /// The pointer moves to `at` in one frame and clicks there in the next.
    fn click(app: &mut ClientApp, at: Pos2) {
        menu_frame(app, vec![Event::PointerMoved(at)]);
        menu_frame(app, crate::test_events::click_at(at));
    }

    const TAB: usize = 3;

    #[test]
    fn a_click_opens_a_submenu_in_menu_mode() {
        let (mut app, out) = opened_at(&[TAB]);
        let style = index_of(&app, &[TAB], "Tab Style");
        click(&mut app, entry_at(&out, "Tab Style"));
        assert_eq!(
            app.mode.menu().map(|m| &m.mode),
            Some(&MenuBarMode::Open(vec![TAB, style]))
        );
        assert_eq!(app.mode.menu().and_then(|m| m.highlight), None);
        // The submenu is drawn (a new drop-down's first frame only sizes
        // it), and nothing ran.
        menu_frame(&mut app, Vec::new());
        let out = menu_frame(&mut app, Vec::new());
        let _ = entry_at(&out, "Scroll");
        assert_eq!(app.take_saved(), vec![]);
    }

    #[test]
    fn a_click_runs_an_entry_inside_a_submenu() {
        let app = two_tabs();
        let style = index_of(&app, &[TAB], "Tab Style");
        let (other, label) = if app.settings.tab_style() == jetty_config::TabStyle::Wrap {
            (jetty_config::TabStyle::Scroll, "Scroll")
        } else {
            (jetty_config::TabStyle::Wrap, "Wrap")
        };
        // The click lands on the second level: inside the menus, though
        // the top menu's drop-down does not hold it.
        let (mut app, out) = opened_at(&[TAB, style]);
        click(&mut app, entry_at(&out, label));
        assert_eq!(app.settings.tab_style(), other);
        assert_eq!(app.mode.menu(), None);
    }

    #[test]
    fn a_click_on_a_disabled_entry_or_a_note_keeps_menu_mode() {
        // The first tab of two cannot move left.
        let (mut app, out) = opened_at(&[TAB]);
        let _ = (app.take_sent(), app.take_saved());
        click(&mut app, entry_at(&out, "Move Tab Left"));
        assert_eq!(
            app.mode.menu().map(|m| &m.mode),
            Some(&MenuBarMode::Open(vec![TAB]))
        );
        assert_eq!((app.take_sent(), app.take_saved()), (vec![], vec![]));
        // Nothing closed: Recently Closed holds a note.
        let app = two_tabs();
        let closed = index_of(&app, &[TAB], "Recently Closed");
        let (mut app, out) = opened_at(&[TAB, closed]);
        let _ = (app.take_sent(), app.take_saved());
        click(&mut app, entry_at(&out, "Nothing closed yet"));
        assert_eq!(
            app.mode.menu().map(|m| &m.mode),
            Some(&MenuBarMode::Open(vec![TAB, closed]))
        );
        assert_eq!((app.take_sent(), app.take_saved()), (vec![], vec![]));
    }

    #[test]
    fn a_click_on_the_open_submenu_s_parent_keeps_it_open() {
        let app = two_tabs();
        let style = index_of(&app, &[TAB], "Tab Style");
        let (mut app, out) = opened_at(&[TAB, style]);
        app.mode.menu_mut().expect("menu mode").highlight = Some(1);
        click(&mut app, entry_at(&out, "Tab Style"));
        assert_eq!(
            app.mode.menu().map(|m| &m.mode),
            Some(&MenuBarMode::Open(vec![TAB, style]))
        );
        assert_eq!(app.mode.menu().and_then(|m| m.highlight), None);
        let out = menu_frame(&mut app, Vec::new());
        let _ = entry_at(&out, "Scroll");
        assert_eq!(app.take_saved(), vec![]);
    }

    #[test]
    fn a_menu_click_that_begins_a_mode_over_a_preedit_takes_the_keys() {
        use super::super::test_support::{term, term_view};
        use crate::key_mode::InputOwner;
        // The keyboard is on the shown scratch terminal (99).
        let mut app = two_tabs();
        crate::chrome::install_fonts(&app.ctx);
        app.add_term(term(99), term_view(80, 24, 0, 0));
        app.frame(Vec::new());
        app.frame(vec![Event::Ime(egui::ImeEvent::Preedit {
            text: "ni".to_owned(),
            active_range_chars: None,
        })]);
        assert_eq!(app.input_owner(), InputOwner::Ime(term(99)));
        // Edit ▸ Find…, clicked.
        let mut out = menu_frame(&mut app, Vec::new());
        for _ in 0..3 {
            out = menu_frame(&mut app, Vec::new());
        }
        click(&mut app, entry_at(&out, "Edit"));
        for _ in 0..3 {
            out = menu_frame(&mut app, Vec::new());
        }
        click(&mut app, entry_at(&out, "Find…"));
        assert!(
            app.mode.search().is_some(),
            "the click opened the search bar"
        );
        // The click's frame ran its input-method pass after the menu bar:
        // the preedit ended there.
        assert!(!app.ime.showing(), "the click's frame ended the preedit");
        assert_eq!(
            app.input_owner(),
            InputOwner::Mode,
            "the mode owns the keys"
        );
        // The next frame: the mode stays, and the input method serves the
        // bar (a text field), not the terminal.
        assert_eq!(
            app.frame(Vec::new()).platform_output.ime.map(|o| o.purpose),
            Some(egui::IMEPurpose::Normal),
            "the bar's input method"
        );
        assert!(!app.ime.showing());
        assert_eq!(app.input_owner(), InputOwner::Mode);
    }

    #[test]
    fn a_context_menu_s_facts_aim_at_what_was_clicked() {
        use super::super::test_support::term;
        use crate::command::CommandId;
        let app = two_tabs();
        let runs = |id: CommandId, facts: &WindowFacts<'_>| id.offer(facts).and_then(|o| o.command);

        // A pane that is not the focused one: it is the target.
        let pane = app.window_facts_for_pane(term(2));
        assert_eq!(
            (pane.focused, pane.key_target),
            (Some(term(2)), Some(term(2)))
        );
        assert!(!pane.scratch_has_keys && !pane.focused_alone && !pane.focused_alone_in_tab);
        assert_eq!(
            runs(CommandId::PromotePane, &pane),
            Some(Command::PromotePane(term(2)))
        );
        assert_eq!(
            runs(CommandId::SplitRight, &pane),
            Some(Command::Split(term(2), jetty_protocol::SplitDir::Right))
        );
        let alone = app.window_facts_for_pane(term(3));
        assert!(alone.focused_alone_in_tab && !alone.focused_alone);
        assert_eq!(runs(CommandId::PromotePane, &alone), None);

        // The scratch terminal: it has the keyboard; the focused pane stays.
        let scratch = app.window_facts_for_pane(term(99));
        assert_eq!(scratch.key_target, Some(term(99)));
        assert!(scratch.scratch_has_keys);
        assert_eq!(scratch.focused, Some(term(1)));
        assert_eq!(
            runs(CommandId::Paste, &scratch),
            Some(Command::Paste(term(99)))
        );

        // A tab that is not the active one: it and its focused terminal.
        let second = TabId::from(1);
        let tab = app.window_facts_for_tab(second);
        assert_eq!((tab.active_tab, tab.focused), (Some(second), Some(term(3))));
        assert_eq!(
            runs(CommandId::CloseTab, &tab),
            Some(Command::CloseTab(second))
        );
        assert_eq!(
            runs(CommandId::ToggleActivityPanel, &tab),
            Some(Command::ToggleActivityPanel(term(3)))
        );
        // A tab that is gone: nothing to act on.
        let gone = app.window_facts_for_tab(TabId::from(5));
        assert_eq!((gone.active_tab, gone.focused), (None, None));
        assert_eq!(runs(CommandId::CloseTab, &gone), None);

        // The window's own facts are not moved.
        let window = app.window_facts();
        assert_eq!(
            (window.active_tab, window.focused),
            (Some(TabId::from(0)), Some(term(1)))
        );

        // The view's active index points past its tabs: no active tab, so
        // the tab commands have nothing to act on.
        let mut past = two_tabs();
        let mut view = past.mirror.workspace().cloned().expect("a workspace");
        view.active_tab = 2;
        past.show(view);
        let facts = past.window_facts();
        assert_eq!(facts.active_tab, None);
        assert_eq!(runs(CommandId::CloseTab, &facts), None);
    }
}
