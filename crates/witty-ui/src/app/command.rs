//! Menu, tab-bar and palette commands: the dispatcher ([`ClientApp::run`]), Reopen, opening the
//! command palette, and the window's facts for them ([`WindowFacts`]). Closing panes and tabs is in `close`,
//! launching in `profiles`, copying in `requests`.

use witty_protocol::{ClientMsg, SessionId, TabId, TerminalId};

use super::dialog::quit_all_dialog;
use super::empty_window::attach_new_profile;
use super::{ClientApp, Dialog};
use crate::command::{Command, PanelItem, WindowFacts, alone_in_tab, only_terminal};
use crate::menus::mode::ChordKeys;
use crate::palette::{BuiltinSource, Palette, PaletteSource};
use crate::paste_check::PasteKind;
use crate::profiles::{ReopenError, launch_of, reopen_launch};
use crate::reopen::{Reopen, missing_profile_notice, reopen_request, rerun_choice, rerun_dialog};

// A loaded `[selection] word_chars` always fits a `Span` request.
const _: () = assert!(witty_config::MAX_WORD_CHARS_BYTES <= witty_protocol::MAX_WORD_CHARS);

impl ClientApp {
    fn open_repository(&mut self, term: Option<TerminalId>, browser: bool) {
        use witty_protocol::{GitOpen, TabContentView};
        let Some(ws) = self.mirror.workspace() else {
            return;
        };
        let target = if browser {
            match self.mirror.active_tab().map(|t| &t.content) {
                Some(TabContentView::Git {
                    folder: Some(path), ..
                }) if term.is_none() => GitOpen::BrowserFolder(path.clone()),
                _ => GitOpen::Browser(term),
            }
        } else {
            term.map_or(GitOpen::Picker, GitOpen::Terminal)
        };
        self.send(ClientMsg::OpenGit {
            workspace: ws.id,
            target,
            another: browser,
        });
    }

    /// Carries out a command from a menu, the tab bar or a shortcut.
    pub(super) fn run(&mut self, cmd: Command) {
        use witty_protocol::SpanKind;
        // Under an upgrade's overlay nothing runs (a menu clicked in its first frame, before it takes clicks).
        if self.upgrade.holds_input() || self.after_abort(&cmd) {
            return;
        }
        if !self.has_workspace()
            && let Some(index) =
                attach_new_profile(&cmd, self.settings.get().default_profile_index())
        {
            // No workspace here: a new one attaches in place.
            self.attach_new_here(index, None);
            return;
        }
        // With `new_terminal = "window"` this opens a window instead.
        if matches!(cmd, Command::NewTab | Command::NewTabWith(_)) && self.new_terminal(&cmd) {
            return;
        }
        match cmd {
            // Single window mode opens no second window (ADR-0031): New
            // Window's shortcut starts a new workspace here, with a
            // generated name (only New Workspace asks for one).
            Command::NewWindow if self.single_window() => self.start_new_workspace(None),
            Command::NewTab
            | Command::NewTabWith(_)
            | Command::NewWindow
            | Command::Split(..)
            | Command::SplitWith(..) => {
                if let Some(l) = launch_of(cmd, self.key_target()) {
                    self.start(l);
                }
            }
            Command::OpenGit(term) => self.open_repository(term, false),
            Command::FileBrowser(term) => self.open_repository(term, true),
            Command::CloseTerminal(term) => self.close_terminal(term),
            Command::WorkspaceManager => self.open_workspace_manager(self.on_overview_tabs()),
            Command::AgentMessages => self.open_messages(self.on_overview_tabs()),
            Command::SaveLayout => self.layout_picker(true),
            Command::OpenLayout => self.layout_picker(false),
            Command::OpenOverview => self.toggle_overview(),
            Command::CloseWindow => self.close_window_or_ask(),
            // Always asks: it sits next to Close Window in the File menu and
            // ends detached workspaces too.
            Command::QuitAll => {
                self.open_dialog(quit_all_dialog());
            }
            Command::OpenPalette => self.open_palette(),
            Command::OpenSettings => self.open_settings(),
            Command::ToggleScratch => self.send(ClientMsg::ToggleScratch),
            Command::PromoteScratch => self.promote_scratch(),
            Command::StackWith(term) => self.pick_stack(term),
            Command::ArrangePane(term, action) => self.arrange_pane(term, action),
            Command::ZoomPane(term) => self.zoom_pane(term),
            Command::PromotePane(term) => self.promote_pane(term),
            Command::MoveTabToNewWindow(tab) => self.move_tab_to_new_window(tab),
            Command::ResizeMode => self.toggle_resize_mode(),
            Command::Resize(dir) => self.nudge_pane(dir, 1),
            Command::ShowShortcuts => self.show_shortcuts(),
            Command::OpenUserGuides => self.open_user_guides(),
            Command::ShowTabMarkers => {
                self.open_dialog(Dialog::TabMarkers);
            }
            Command::ShowAbout => {
                self.open_dialog(Dialog::About);
            }
            Command::Copy => self.copy(),
            Command::Paste(term) => self.request_paste(term, PasteKind::Plain),
            Command::PasteRaw(term) => self.request_paste(term, PasteKind::Raw),
            Command::SelectAll(term) => self.select_all(term),
            Command::Find(term) => self.open_search(term),
            Command::SelectMode(term) => self.enter_select_mode(term),
            Command::QuickSelect(term) => self.begin_quick_select(term),
            Command::PreviousPrompt(t) => self.shell_request(t, SpanKind::PreviousPrompt),
            Command::PreviousFailedCommand(t) => self.shell_request(t, SpanKind::PreviousFailed),
            Command::NextPrompt(t) => self.shell_request(t, SpanKind::NextPrompt),
            Command::ScrollCommandToTop(t) => self.shell_request(t, SpanKind::CommandPrompt),
            Command::SelectCommandOutput(t) => self.shell_request(t, SpanKind::CommandOutput),
            Command::CopyLastOutput(t) => self.shell_request(t, SpanKind::LastCommandOutput),
            Command::FontBigger => self.set_font_px(self.settings.font_px() + 1.0),
            Command::FontSmaller => self.set_font_px(self.settings.font_px() - 1.0),
            Command::FontReset => self.reset_font_px(),
            Command::SaveFontSize => self.save_font_size(),
            Command::SetTabStyle(style) => self.set_tab_style(style),
            Command::SetTabPosition(position) => self.set_tab_position(position),
            Command::ReopenClosed(session) => self.reopen(session),
            Command::SelectTab(tab) => self.select_tab(tab),
            Command::MoveTab { tab, to } => self.move_tab(tab, to),
            Command::CloseTab(tab) => self.close_tab(tab),
            Command::CloseOtherTabs(tab) => self.close_other_tabs(tab),
            Command::NewWorkspace
            | Command::RenameWorkspace
            | Command::EndWorkspace(_)
            | Command::MoveWorkspace(..)
            | Command::OpenWorkspace(_)
            | Command::MoveTabToWorkspace(..)
            | Command::MovePaneToWorkspace(..) => self.run_workspace_command(cmd),
            Command::ToggleActivityPanel(term) => self.toggle_activity_panel(term),
            Command::FocusPane(term) => self.focus_pane(term),
            Command::SwapPanes(tab, first, second) => self.swap_panes(tab, first, second),
            Command::BroadcastInput => self.toggle_broadcast(),
            Command::CycleTab { forward } => self.cycle_tab(forward),
            Command::ScrollPage { term, up } => self.scroll_page(term, up),
            Command::ToggleMenuMode => self.toggle_menu_mode(),
            Command::ToggleWittyMode => self.toggle_witty_mode(),
            Command::RenameTab(tab) => self.ask_rename_tab(tab),
        }
    }

    fn close_window_or_ask(&mut self) {
        if !self.guard_window_close() {
            self.close_window_now();
        }
    }

    fn move_tab(&mut self, tab: TabId, to: usize) {
        if self.has_tab(tab) {
            self.send(ClientMsg::MoveTab {
                tab,
                to: wire_index(to),
            });
        }
    }

    fn focus_pane(&mut self, term: TerminalId) {
        if self
            .mirror
            .active_tab()
            .is_some_and(|tab| crate::command::tab_terms(tab).any(|t| t == term))
        {
            self.focus(term);
        }
    }

    fn swap_panes(&mut self, tab: TabId, first: TerminalId, second: TerminalId) {
        if self.mirror.active_tab_id() == Some(tab) {
            self.stop_broadcast();
            self.mirror.restore_panes();
            self.send(ClientMsg::SwapPanes { tab, first, second });
        }
    }

    /// Selects `tab`; a tab gone since the command was built does nothing.
    /// The one place the window sends `SelectTab`: each one actually sent is
    /// followed by a `Sync`, and is the tab bar wheel's pick until the
    /// server's `Synced` (a pick whose `Sync` was not sent is none).
    fn select_tab(&mut self, tab: TabId) {
        if self.has_tab(tab) && self.try_send(ClientMsg::SelectTab { tab }) {
            let id = self.windows.next_sync();
            if self.try_send(ClientMsg::Sync { id }) {
                self.windows.select_tab_sent(tab, id);
            } else {
                self.windows.forget_tab_pick();
            }
        }
    }

    /// Opens the Rename dialog on `tab`, if the workspace still has it.
    fn ask_rename_tab(&mut self, tab: TabId) {
        if let Some(tab) = self
            .mirror
            .workspace()
            .and_then(|w| w.tabs.iter().find(|t| t.id == tab))
        {
            let d = Dialog::Rename {
                tab: tab.id,
                text: tab.title.to_string(),
            };
            self.open_dialog(d);
        }
    }

    /// Reopens a recently closed session, asking first when it has a last
    /// command to run again.
    fn reopen(&mut self, session: SessionId) {
        let Some(s) = self
            .mirror
            .closed()
            .iter()
            .find(|s| s.id == session)
            .cloned()
        else {
            // Gone from the list since the menu was drawn: the server says
            // so if it no longer has it.
            self.send(rerun_choice(session, false, None));
            return;
        };
        let (launch, missing) = match reopen_launch(
            &s,
            &self.settings.get().profiles,
            self.profiles.home.as_deref(),
            self.settings.get().shell_integration.enabled,
        ) {
            Ok(launch) => (launch, None),
            Err(ReopenError::Missing(name)) => (None, Some(name)),
            Err(ReopenError::Refused(e)) => {
                self.show_notice(format!("Not reopened: {e}"));
                return;
            }
        };
        match reopen_request(&s, launch, missing) {
            Reopen::Ask {
                command,
                launch,
                missing,
            } => {
                self.open_dialog(
                    rerun_dialog(&s, &command, launch, missing, self.profiles.home.as_deref())
                        .into(),
                );
            }
            Reopen::Send { msg, missing } => {
                self.send(msg);
                if let Some(name) = missing {
                    self.show_notice(missing_profile_notice(&name));
                }
            }
        }
    }

    /// Whether the server last reported a program running in `term`.
    pub(super) fn is_busy(&self, term: TerminalId) -> bool {
        self.mirror.is_busy(term)
    }

    /// Opens the command palette, listing the built-in commands then each
    /// registered source's entries. Built once per opening, and not while
    /// a dialog is open. A row resolves when it is picked.
    fn open_palette(&mut self) {
        if self.dialog.is_open() {
            return;
        }
        let facts = self.window_facts();
        let mut entries = Vec::new();
        BuiltinSource.entries(&facts, &mut entries);
        for source in &self.palette_sources {
            source.entries(&facts, &mut entries);
        }
        self.open_dialog(Dialog::Palette(Palette::new(entries)));
    }
}

/// A tab index as the protocol carries it.
pub(super) fn wire_index(i: usize) -> u32 {
    u32::try_from(i).unwrap_or(u32::MAX)
}

impl ClientApp {
    /// What the menus and the palette need to know about the window.
    pub(super) fn window_facts(&self) -> WindowFacts<'_> {
        let ws = self.mirror.workspace();
        let key_target = self.key_target();
        WindowFacts {
            focused: self.mirror.focused(),
            key_target,
            mouse_reporting: key_target.is_some_and(|term| self.reports_mouse(term)),
            home: self.profiles.home.as_deref(),
            closed: self.mirror.closed(),
            tab_position: self.settings.tab_position(),
            has_selection: self.selection.is_some()
                || self
                    .activity_outputs
                    .selected_text(self.mirror.activity_panels(), self.messages.feed())
                    .is_some(),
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
            split_rects: self.mirror.split_rects(),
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
            scratch_has_keyboard: self.scratch_has_keyboard(),
            witty_mode: self.witty_mode,
            chords: ChordKeys::of(&self.settings.get().menus),
        }
    }

    /// The window's facts aimed at the terminal `term`, for its context
    /// menu. The scratch terminal: it has the keyboard. A pane: it is the
    /// focused pane and has the keyboard, with its own place in the tabs
    /// (its workspace's only terminal, its tab's only terminal) and its
    /// activity panel.
    pub(super) fn window_facts_for_pane(&self, term: TerminalId) -> WindowFacts<'_> {
        let ws = self.mirror.workspace();
        let window = WindowFacts {
            key_target: Some(term),
            mouse_reporting: self.reports_mouse(term),
            ..self.window_facts()
        };
        if ws
            .and_then(|w| w.scratch.as_ref())
            .is_some_and(|s| s.term == term)
        {
            return WindowFacts {
                scratch_has_keyboard: true,
                ..window
            };
        }
        WindowFacts {
            focused: Some(term),
            scratch_has_keyboard: false,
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
        match view.and_then(witty_protocol::TabView::focused) {
            Some(focused) => WindowFacts {
                active_tab: Some(tab),
                ..self.window_facts_for_pane(focused)
            },
            None => WindowFacts {
                focused: None,
                key_target: None,
                mouse_reporting: false,
                active_tab: view.map(|t| t.id),
                scratch_has_keyboard: false,
                ..self.window_facts()
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::{Launch, profile_of};
    use witty_config::Action;
    use witty_protocol::{
        LaunchPlace, LayoutNode, Pos, PosRange, ScratchView, ScreenView, SplitDir, TabView,
        WorkspaceView,
    };

    use super::super::test_support::{split, with_scratch};

    fn t(n: u64) -> TerminalId {
        TerminalId::from(n)
    }

    /// Tab `n`.
    fn tab(n: u64) -> TabId {
        TabId::from(n)
    }

    /// A workspace whose tabs hold these terminals (two terminals split),
    /// each named by its first terminal's number ([`tab`]), with scratch
    /// terminal 99.
    fn ws(tabs: &[&[u64]]) -> WorkspaceView {
        let mut ws = WorkspaceView::default();
        for terms in tabs {
            let mut tab = TabView::default();
            tab.id = self::tab(terms[0]);
            if let [a, b] = terms {
                tab.layout_mut()
                    .expect("terminal tab")
                    .nodes
                    .try_push(LayoutNode::Split {
                        dir: SplitDir::Right,
                        ratio: 0.5,
                    })
                    .expect("within the cap");
                tab.layout_mut()
                    .expect("terminal tab")
                    .nodes
                    .try_push(LayoutNode::Leaf(t(*a)))
                    .expect("within the cap");
                tab.layout_mut()
                    .expect("terminal tab")
                    .nodes
                    .try_push(LayoutNode::Leaf(t(*b)))
                    .expect("within the cap");
            } else {
                tab.layout_mut()
                    .expect("terminal tab")
                    .nodes
                    .try_push(LayoutNode::Leaf(t(terms[0])))
                    .expect("within the cap");
            }
            ws.tabs.try_push(tab).expect("within the cap");
        }
        let mut scratch = ScratchView::default();
        scratch.term = t(99);
        ws.scratch = Some(scratch);
        ws
    }

    /// The `SelectRange` ranges among `sent`.
    fn ranges(sent: Vec<ClientMsg>) -> Vec<PosRange> {
        sent.into_iter()
            .filter_map(|m| match m {
                ClientMsg::SelectRange { range, .. } => Some(range),
                _ => None,
            })
            .collect()
    }

    /// Terminal 1 whose oldest held row is the middle of a wrapped line:
    /// line 0 from offset 40.
    fn partly_evicted(screen: ScreenView) -> ClientApp {
        let mut app = ClientApp::for_test();
        let mut v = super::super::test_support::term_view(80, 24, 100, 0);
        for (i, s) in v.row_starts.iter_mut().enumerate() {
            *s = Pos::new(screen, i as u64, 0);
        }
        v.row_starts[0] = Pos::new(screen, 0, 40);
        v.oldest = v.row_starts[0];
        app.add_term(t(1), v);
        app
    }

    #[test]
    fn select_all_starts_at_a_partly_evicted_oldest_line() {
        let mut app = partly_evicted(ScreenView::Primary);
        app.take_sent();
        app.run(Command::SelectAll(t(1)));
        let r = ranges(app.take_sent());
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].start, Pos::new(ScreenView::Primary, 0, 40));
        assert_eq!(r[0].end, Pos::new(ScreenView::Primary, 23, u32::MAX));
    }

    #[test]
    fn select_all_with_nothing_evicted_starts_at_offset_0() {
        let mut app = partly_evicted(ScreenView::Primary);
        let v = app.mirror.term_mut(t(1)).unwrap();
        v.row_starts[0] = Pos::new(ScreenView::Primary, 0, 0);
        v.oldest = v.row_starts[0];
        app.take_sent();
        app.run(Command::SelectAll(t(1)));
        let r = ranges(app.take_sent());
        assert_eq!(r[0].start, Pos::new(ScreenView::Primary, 0, 0));
    }

    #[test]
    fn select_all_on_the_alternate_screen_starts_at_its_oldest() {
        let mut app = partly_evicted(ScreenView::Alternate);
        app.take_sent();
        app.run(Command::SelectAll(t(1)));
        let r = ranges(app.take_sent());
        assert_eq!(r[0].start, Pos::new(ScreenView::Alternate, 0, 40));
    }

    #[test]
    fn zoom_pane_preserves_the_tree_and_restores_both_rectangles() {
        let mut app = ClientApp::keyboard_on_1();
        app.relayout();
        let initial = app.mirror.panes().copied().collect::<Vec<_>>();
        let layout = app.mirror.active_layout().cloned();
        app.run_action(Action::ZoomPane);
        app.relayout();
        assert_eq!(app.mirror.panes().count(), 1);
        assert_eq!(app.mirror.panes().next().unwrap().outer, app.mirror.area());
        assert_eq!(app.mirror.separators().len(), 0);
        assert_eq!(app.mirror.active_layout(), layout.as_ref());
        let view = app.mirror.workspace().unwrap().clone();
        app.show(view);
        assert_eq!(app.mirror.panes().count(), 1);
        app.run(Command::ZoomPane(t(1)));
        app.relayout();
        assert_eq!(app.mirror.panes().copied().collect::<Vec<_>>(), initial);
        assert_eq!(app.mirror.separators().len(), 1);
    }

    #[test]
    fn zoom_pane_targets_an_existing_pane_and_ends_on_directional_focus() {
        let mut app = ClientApp::keyboard_on_1();
        app.zoom_pane(t(99));
        app.relayout();
        assert_eq!(app.mirror.panes().count(), 2);
        app.zoom_pane(t(2));
        app.relayout();
        assert_eq!(app.mirror.focused(), Some(t(2)));
        assert_eq!(app.mirror.panes().next().unwrap().term, t(2));
        app.run_action(Action::FocusLeft);
        app.relayout();
        assert_eq!(app.mirror.focused(), Some(t(1)));
        assert_eq!(app.mirror.panes().count(), 2);
    }

    #[test]
    fn zoom_pane_ends_on_membership_and_tab_changes() {
        let mut app = ClientApp::keyboard_on_1();
        app.zoom_pane(t(1));
        app.relayout();
        assert_eq!(app.mirror.panes().count(), 1);
        app.show(split(SplitDir::Right, t(1), t(3)));
        assert_eq!(app.mirror.panes().count(), 2);
        app.zoom_pane(t(1));
        let original = app.mirror.workspace().unwrap().clone();
        app.show(ws(&[&[4, 5]]));
        app.show(original);
        assert_eq!(app.mirror.panes().count(), 2);
    }

    #[test]
    fn zoom_pane_restores_from_the_visible_button() {
        use super::super::test_support::{FrameIn, text};
        let mut app = ClientApp::keyboard_on_1();
        app.run_action(Action::ZoomPane);
        app.frame(FrameIn::idle());
        let out = app.frame(FrameIn::idle());
        let at = text(&out, "Restore Panes").1.center();
        app.frame(vec![egui::Event::PointerMoved(at)]);
        for pressed in [true, false] {
            app.frame(FrameIn::new(vec![crate::test_events::primary(at, pressed)]).after(0.1));
        }
        assert_eq!(app.mirror.zoomed(), None);
        assert_eq!(app.mirror.panes().count(), 2);
    }

    #[test]
    fn swap_pane_checks_the_edge_and_restores_the_split_without_changing_focus() {
        let mut app = ClientApp::keyboard_on_1();
        app.take_sent();
        app.run_action(Action::SwapLeft);
        assert_eq!(app.take_sent(), []);
        app.run_action(Action::ZoomPane);
        app.run_action(Action::SwapRight);
        assert_eq!(app.mirror.zoomed(), None);
        assert_eq!(app.mirror.focused(), Some(t(1)));
        assert_eq!(
            app.take_sent(),
            [ClientMsg::SwapPanes {
                tab: app.mirror.active_tab_id().unwrap(),
                first: t(1),
                second: t(2),
            }]
        );
    }

    #[test]
    fn promote_pane_sends_for_a_split_pane() {
        let mut app = ClientApp::for_test();
        app.show(split(SplitDir::Right, t(1), t(2)));
        app.run(Command::PromotePane(t(2)));
        assert_eq!(app.take_sent(), [ClientMsg::PromotePane { term: t(2) }]);
    }

    #[test]
    fn promote_pane_key_sends_nothing_while_the_scratch_terminal_holds_the_keyboard() {
        let mut app = ClientApp::for_test();
        app.show(with_scratch(split(SplitDir::Right, t(1), t(2)), t(99)));
        app.mirror.focus(t(1));
        app.scratch.has_keyboard = true;
        app.run_action(Action::PromotePane);
        assert_eq!(app.take_sent(), Vec::new());
    }

    #[test]
    fn promote_pane_key_sends_for_the_focused_split_pane() {
        let mut app = ClientApp::for_test();
        app.show(split(SplitDir::Right, t(1), t(2)));
        app.mirror.focus(t(2));
        app.run_action(Action::PromotePane);
        assert_eq!(app.take_sent(), [ClientMsg::PromotePane { term: t(2) }]);
    }

    #[test]
    fn promote_pane_sends_nothing_for_scratch_or_a_lone_pane() {
        let mut app = ClientApp::for_test();
        app.show(with_scratch(split(SplitDir::Right, t(1), t(2)), t(99)));
        app.run(Command::PromotePane(t(99)));
        assert_eq!(app.take_sent(), Vec::new());
        app.show(ws(&[&[1]]));
        app.run(Command::PromotePane(t(1)));
        assert_eq!(app.take_sent(), Vec::new());
        let mut bare = ClientApp::for_test();
        bare.run(Command::PromotePane(t(1)));
        assert_eq!(bare.take_sent(), Vec::new());
    }

    #[test]
    fn open_settings_opens_the_dialog_once() {
        let mut app = ClientApp::for_test();
        app.set_font_px(20.0);
        app.run(Command::OpenSettings);
        let Some(Dialog::Settings(d)) = app.dialog.as_mut() else {
            panic!("the settings dialog opens");
        };
        assert_eq!(d.draft.base(), app.settings.get());
        assert!(!d.draft.is_dirty());
        assert_eq!(d.opened_font_px.to_bits(), 20.0f32.to_bits());
        assert_eq!(d.category, witty_config::Category::Appearance);
        assert!(d.fonts.all.is_empty(), "the renderer fills it");
        assert!(app.render_changes.font_list, "the font list is wanted");
        // Opening again leaves the open dialog as it is.
        d.query = "font".into();
        assert!(app.notice.is_none());
        assert_eq!(app.take_sent(), Vec::new());
        app.run(Command::OpenSettings);
        let Some(Dialog::Settings(d)) = app.dialog.as_ref() else {
            panic!("still open");
        };
        assert_eq!(d.query, "font");
    }

    #[test]
    fn the_open_settings_action_runs_the_open_settings_command() {
        let mut app = ClientApp::for_test();
        app.run_action(witty_config::Action::OpenSettings);
        assert!(matches!(app.dialog.as_ref(), Some(Dialog::Settings(_))));
    }

    #[test]
    fn a_split_reads_the_profile_of_the_pane_it_splits() {
        let mut w = ws(&[&[1, 2]]);
        let mut named = witty_protocol::TerminalView::default();
        named.id = t(2);
        named.profile = Some(witty_protocol::WireName::cut("Notes"));
        let mut plain = witty_protocol::TerminalView::default();
        plain.id = t(1);
        w.terminals = [plain, named].into();
        assert_eq!(profile_of(Some(&w), t(2)), Some("Notes"));
        assert_eq!(profile_of(Some(&w), t(1)), None);
        assert_eq!(profile_of(Some(&w), t(7)), None);
        assert_eq!(profile_of(None, t(2)), None);
    }

    #[test]
    fn new_tab_takes_the_keyboards_folder() {
        // Pane 1 is focused; the scratch terminal 99 has the keyboard.
        let keys = Some(t(99));
        assert_eq!(
            launch_of(Command::NewTab, keys),
            Some(Launch::Terminal {
                profile: None,
                place: LaunchPlace::NewTab,
                cwd_from: keys,
            })
        );
        assert_eq!(
            launch_of(Command::NewTabWith(2), keys),
            Some(Launch::Terminal {
                profile: Some(2),
                place: LaunchPlace::NewTab,
                cwd_from: keys,
            })
        );
        assert_eq!(
            launch_of(Command::NewWindow, keys),
            Some(Launch::Window { cwd_from: keys })
        );
        // The split goes beside the focused pane, in the keyboard's folder;
        // what it starts depends on the pane's profile.
        assert_eq!(
            launch_of(Command::Split(t(1), SplitDir::Down), keys),
            Some(Launch::Split {
                term: t(1),
                dir: SplitDir::Down,
                cwd_from: keys,
            })
        );
        // Split with Profile starts the profile chosen.
        assert_eq!(
            launch_of(Command::SplitWith(t(1), SplitDir::Right, 3), keys),
            Some(Launch::Terminal {
                profile: Some(3),
                place: LaunchPlace::Split {
                    term: t(1),
                    dir: SplitDir::Right,
                },
                cwd_from: keys,
            })
        );
        assert_eq!(launch_of(Command::Copy, keys), None);
    }
}
