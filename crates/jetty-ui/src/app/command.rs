//! Menu, tab-bar and palette commands: launching profiles, closing panes and
//! tabs (asking first when a program is running), Reopen, copying and
//! selecting all, opening the command palette, and the window's facts for them ([`WindowFacts`]).

use jetty_protocol::{
    ClientMsg, LaunchPlace, Pos, SessionId, SpanKind, SplitDir, TabId, TerminalId, WireText,
    WorkspaceView,
};

use super::dialogs::quit_all_dialog;
use super::empty_window::attach_new_profile;
use super::{ClientApp, Confirmed, Dialog};
use crate::command::{
    Command, CommandKind, LaunchCommand, PanelItem, WindowFacts, alone_in_tab, only_terminal,
    tab_terms,
};
use crate::palette::{BuiltinSource, Palette, PaletteSource};
use crate::paste_check::PasteKind;
use crate::profiles::{ReopenError, launch_spec, reopen_launch, split_launch};
use crate::reopen::{Reopen, missing_profile_notice, reopen_request, rerun_choice, rerun_dialog};
use crate::selection::{CopyTarget, SelKind, Selection};

// A loaded `[selection] word_chars` always fits a `Span` request.
const _: () = assert!(jetty_config::MAX_WORD_CHARS_BYTES <= jetty_protocol::MAX_WORD_CHARS);

impl ClientApp {
    /// Carries out a command from a menu, the tab bar or a shortcut.
    pub(super) fn run(&mut self, cmd: Command) {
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
            Command::CloseTerminal(term) => self.close_terminal(term),
            Command::OpenOverview => self.toggle_overview(),
            Command::CloseWindow => {
                self.life.mark_detached();
                self.send(ClientMsg::Detach);
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            // Always asks: it sits next to Close Window in the File menu and
            // ends detached workspaces too.
            Command::QuitAll => {
                self.open_dialog(quit_all_dialog());
            }
            Command::OpenPalette => self.open_palette(),
            Command::OpenSettings => self.open_settings(),
            Command::ToggleScratch => self.send(ClientMsg::ToggleScratch),
            Command::PromoteScratch => self.promote_scratch(),
            Command::PromotePane(term) => self.promote_pane(term),
            Command::MoveTabToNewWindow(tab) => self.move_tab_to_new_window(tab),
            Command::ResizeMode => self.toggle_resize_mode(),
            Command::Resize(dir) => self.nudge_pane(dir, 1),
            Command::ShowShortcuts => self.show_shortcuts(),
            Command::OpenUserGuides => self.open_user_guides(),
            Command::ShowAbout => {
                self.open_dialog(Dialog::About);
            }
            Command::Copy => self.copy(),
            Command::Paste(term) => self.request_paste(term, PasteKind::Plain),
            Command::PasteRaw(term) => self.request_paste(term, PasteKind::Raw),
            Command::SelectAll(term) => self.select_all(term),
            Command::Find(term) => self.open_search(term),
            Command::SelectMode(term) => self.enter_select_mode(term),
            Command::FontBigger => self.set_font_px(self.settings.font_px() + 1.0),
            Command::FontSmaller => self.set_font_px(self.settings.font_px() - 1.0),
            Command::FontReset => self.reset_font_px(),
            Command::SaveFontSize => self.save_font_size(),
            Command::SetTabStyle(style) => self.set_tab_style(style),
            Command::SetTabPosition(position) => self.set_tab_position(position),
            Command::ReopenClosed(session) => self.reopen(session),
            // A tab command whose tab is gone (closed since the command
            // was built) does nothing.
            Command::SelectTab(tab) => {
                if self.has_tab(tab) {
                    self.send(ClientMsg::SelectTab { tab });
                }
            }
            Command::MoveTab { tab, to } => {
                if self.has_tab(tab) {
                    self.send(ClientMsg::MoveTab {
                        tab,
                        to: wire_index(to),
                    });
                }
            }
            Command::CloseTab(tab) => self.close_tabs(
                tab,
                |t| t == tab,
                "A program is still running in this tab. Close it?",
            ),
            Command::CloseOtherTabs(tab) => self.close_tabs(
                tab,
                |t| t != tab,
                "A program is still running in another tab. Close the other tabs?",
            ),
            Command::NewWorkspace
            | Command::RenameWorkspace
            | Command::EndWorkspace(_)
            | Command::OpenWorkspace(_)
            | Command::MoveTabToWorkspace(..)
            | Command::MovePaneToWorkspace(..) => self.run_workspace_command(cmd),
            Command::ToggleActivityPanel(term) => self.toggle_activity_panel(term),
            Command::FocusPane(dir) => self.move_focus(dir),
            Command::CycleTab { forward } => self.cycle_tab(forward),
            Command::ScrollPage { term, up } => self.scroll_page(term, up),
            Command::ToggleMenuMode => self.toggle_menu_mode(),
            Command::RenameTab(tab) => self.ask_rename_tab(tab),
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

    /// Starts what a launch command asked for.
    fn start(&mut self, l: Launch) {
        match l {
            Launch::Terminal {
                profile,
                place,
                cwd_from,
            } => {
                let index = profile.unwrap_or_else(|| self.settings.get().default_profile_index());
                self.launch(index, cwd_from, place);
            }
            Launch::Split {
                term,
                dir,
                cwd_from,
            } => {
                let spec = split_launch(
                    &self.settings.get().profiles,
                    profile_of(self.mirror.workspace(), term),
                    self.settings.get().default_profile_index(),
                    cwd_from,
                    self.profiles.home.as_deref(),
                    self.settings.get().shell_integration.enabled,
                );
                let place = LaunchPlace::Split { term, dir };
                match spec {
                    Ok(spec) => self.send(ClientMsg::Launch { spec, place }),
                    Err(e) => self.show_notice(format!("Not launched: {e}")),
                }
            }
            // Commands run in `ui`, after this frame's `logic`: the next
            // frame asks for the activation token.
            Launch::Window { cwd_from } => self.new_window(cwd_from, None),
        }
    }

    /// Starts the profile at `index` at `place`; a `Current` folder is
    /// `cwd_from`'s. An index the settings no longer have does nothing.
    fn launch(&mut self, index: usize, cwd_from: Option<TerminalId>, place: LaunchPlace) {
        let Some(profile) = self.settings.get().profiles.get(index) else {
            return;
        };
        match launch_spec(
            profile,
            cwd_from,
            self.profiles.home.as_deref(),
            self.settings.get().shell_integration.enabled,
        ) {
            Ok(spec) => self.send(ClientMsg::Launch { spec, place }),
            Err(e) => self.show_notice(format!("Not launched: {e}")),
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
                self.open_dialog(rerun_dialog(&s, &command, launch, missing).into());
            }
            Reopen::Send { msg, missing } => {
                self.send(msg);
                if let Some(name) = missing {
                    self.show_notice(missing_profile_notice(&name));
                }
            }
        }
    }

    /// Closes the pane showing `term`, asking first if a terminal the close
    /// ends is busy.
    fn close_terminal(&mut self, term: TerminalId) {
        let ended = self.mirror.workspace().map_or_else(
            || Ended {
                terms: vec![term],
                scratch: None,
            },
            |ws| pane_close_ends(ws, term),
        );
        let msg = ClientMsg::CloseTerminal { term };
        match close_question(
            &ended,
            |t| self.is_busy(t),
            "A program is still running in this pane. Close it?",
        ) {
            Some(q) => self.confirm(q, vec![msg]),
            None => self.send(msg),
        }
    }

    /// Closes the tabs whose id passes `which`, asking first if a terminal
    /// the close ends is busy (the server reports every terminal of the
    /// workspace, the scratch terminal included). Nothing when the
    /// workspace no longer has `tab`, the tab the command named.
    fn close_tabs(&mut self, tab: TabId, which: impl Fn(TabId) -> bool, question: &str) {
        if !self.has_tab(tab) {
            return;
        }
        let Some(ws) = self.mirror.workspace() else {
            return;
        };
        let ended = tabs_close_ends(ws, &which);
        let msgs: Vec<_> = ws
            .tabs
            .iter()
            .filter(|tab| which(tab.id))
            .map(|tab| ClientMsg::CloseTab { tab: tab.id })
            .collect();
        match close_question(&ended, |t| self.is_busy(t), question) {
            Some(q) => self.confirm(q, msgs),
            None => {
                for m in msgs {
                    self.send(m);
                }
            }
        }
    }

    /// Whether the server last reported a program running in `term`.
    pub(super) fn is_busy(&self, term: TerminalId) -> bool {
        self.mirror.is_busy(term)
    }

    fn confirm(&mut self, text: &str, then: Vec<ClientMsg>) {
        self.open_dialog(Dialog::Confirm {
            text: text.to_owned(),
            ok: "Close",
            then: Confirmed::Send(then),
        });
    }

    /// Asks the server for the selected text; it is copied when it arrives.
    /// The selection names positions, so output arriving meanwhile cannot
    /// shift it.
    pub(super) fn copy(&mut self) {
        let Some(sel) = self.selection.current().cloned() else {
            return;
        };
        self.request_text(&sel, CopyTarget::Clipboard);
    }

    /// Queues `target` for the answer and asks the server for the text of
    /// `sel`. Every `SelectRange` goes through here: answers arrive once
    /// each, in order, and `SelectedText` pops the queue.
    pub(super) fn request_text(&mut self, sel: &Selection, target: CopyTarget) {
        if self.mirror.term(sel.term).is_none() {
            return;
        }
        let Some(v) = self.mirror.term(sel.term) else {
            return;
        };
        // No range starts before what the engine still holds: it answers
        // such a start with nothing.
        let range = sel.range_within(v.oldest);
        self.selection.copy_requested(target);
        self.send(ClientMsg::SelectRange {
            term: sel.term,
            range,
            block: sel.is_block(),
        });
    }

    /// The id for the next `Span` or `LinkAt` request: each request this
    /// window makes carries its own.
    pub(super) fn next_request_id(&mut self) -> u32 {
        let request = self.next_request;
        self.next_request = request.wrapping_add(1);
        request
    }

    /// Asks the server for the word around `at` with the configured word
    /// characters (the loader caps them to fit the request);
    /// the selection state remembers which answer is wanted
    /// ([`SelectionState::span_requested`](crate::selection::SelectionState::span_requested)).
    pub(super) fn request_span(&mut self, term: TerminalId, at: Pos) {
        // The config keeps `word_chars` within the wire's cap.
        let word_chars = match WireText::try_new(self.settings.get().selection.word_chars.as_str())
        {
            Ok(word_chars) => word_chars,
            Err(e) => {
                self.show_notice(format!("Not selected: {e}"));
                return;
            }
        };
        let request = self.next_request_id();
        self.selection.span_requested(term, request);
        self.send(ClientMsg::Span {
            term,
            request,
            at,
            kind: SpanKind::Word,
            word_chars,
        });
    }

    fn select_all(&mut self, term: TerminalId) {
        let Some(v) = self.mirror.term(term) else {
            return;
        };
        let Some(last) = v.row_starts.last() else {
            return;
        };
        let sel = Selection {
            term,
            anchor: v.oldest,
            head: Pos::new(last.screen, last.line, u32::MAX),
            kind: SelKind::Line,
            word: None,
        };
        self.selection.forget_span();
        self.selection.set(Some(sel.clone()));
        self.request_text(&sel, CopyTarget::Primary);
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

/// What a close ends on the server: the closed tabs' (or the pane's)
/// terminals, and the scratch terminal when the close leaves the workspace
/// with no tab (the server then ends the window and its scratch terminal).
#[derive(Debug, PartialEq)]
pub(super) struct Ended {
    /// The closed tabs' terminals, or the closed pane.
    pub terms: Vec<TerminalId>,
    /// The scratch terminal, if the close ends it too.
    pub scratch: Option<TerminalId>,
}

/// What closing the tabs whose id passes `which` ends.
pub(super) fn tabs_close_ends(ws: &WorkspaceView, which: &dyn Fn(TabId) -> bool) -> Ended {
    let mut terms = Vec::new();
    let mut closed = 0;
    for tab in ws.tabs.iter().filter(|tab| which(tab.id)) {
        terms.extend(tab_terms(tab));
        closed += 1;
    }
    Ended {
        terms,
        scratch: scratch_if(ws, closed > 0 && closed == ws.tabs.len()),
    }
}

/// What closing the pane (or scratch terminal) `term` ends.
pub(super) fn pane_close_ends(ws: &WorkspaceView, term: TerminalId) -> Ended {
    let last_pane = match ws.tabs.as_slice() {
        [only] => tab_terms(only).eq([term]),
        _ => false,
    };
    Ended {
        terms: vec![term],
        scratch: scratch_if(ws, last_pane),
    }
}

/// The workspace's scratch terminal when `empties` (the close leaves no tab).
fn scratch_if(ws: &WorkspaceView, empties: bool) -> Option<TerminalId> {
    ws.scratch.as_ref().filter(|_| empties).map(|s| s.term)
}

/// Asked when a close would end a busy scratch terminal.
const SCRATCH_BUSY: &str =
    "A program is still running in the Scratch Terminal. Close the window's last tab and end it?";
/// Asked when both the closed terminals and the scratch terminal are busy.
const BOTH_BUSY: &str = "Programs are still running in this tab and in the Scratch Terminal. \
     Close the window's last tab and end them?";

/// The question a close asks before it runs, or `None` to close at once.
/// `own` asks about a busy terminal among `ended.terms`.
pub(super) fn close_question<'q>(
    ended: &Ended,
    busy: impl Fn(TerminalId) -> bool,
    own: &'q str,
) -> Option<&'q str> {
    let own_busy = ended.terms.iter().any(|&t| busy(t));
    match (own_busy, ended.scratch.is_some_and(&busy)) {
        (_, false) => own_busy.then_some(own),
        (false, true) => Some(SCRATCH_BUSY),
        (true, true) => Some(BOTH_BUSY),
    }
}

/// What a launch command starts.
#[derive(Clone, Debug, PartialEq)]
enum Launch {
    /// The profile at `profile` (`None`: the default) at `place`; a
    /// `Current` folder is `cwd_from`'s.
    Terminal {
        profile: Option<usize>,
        place: LaunchPlace,
        cwd_from: Option<TerminalId>,
    },
    /// A split of `term` that starts what [`split_launch`] picks for its
    /// profile, in `cwd_from`'s folder.
    Split {
        term: TerminalId,
        dir: SplitDir,
        cwd_from: Option<TerminalId>,
    },
    /// A window on a new workspace whose tab starts in `cwd_from`'s folder.
    Window { cwd_from: Option<TerminalId> },
}

/// The name of the profile terminal `t` of `ws` was launched from, if any.
fn profile_of(ws: Option<&WorkspaceView>, t: TerminalId) -> Option<&str> {
    ws?.terminals
        .iter()
        .find(|v| v.id == t)
        .and_then(|v| v.profile.as_deref())
}

/// The launch `cmd` starts (`None` for a command that launches nothing).
/// Its folder is the keyboard's terminal's, `keys`: the scratch terminal's
/// while it has the keyboard. A split still goes beside the pane the
/// command names.
fn launch_of(cmd: Command, keys: Option<TerminalId>) -> Option<Launch> {
    let terminal = |profile, place| Launch::Terminal {
        profile,
        place,
        cwd_from: keys,
    };
    Some(match cmd.kind() {
        CommandKind::Launch(LaunchCommand::NewTab) => terminal(None, LaunchPlace::NewTab),
        CommandKind::Launch(LaunchCommand::NewTabWith(i)) => terminal(Some(i), LaunchPlace::NewTab),
        CommandKind::Launch(LaunchCommand::Split(term, dir)) => Launch::Split {
            term,
            dir,
            cwd_from: keys,
        },
        CommandKind::Launch(LaunchCommand::SplitWith(term, dir, i)) => {
            terminal(Some(i), LaunchPlace::Split { term, dir })
        }
        CommandKind::Launch(LaunchCommand::NewWindow) => Launch::Window { cwd_from: keys },
        CommandKind::Workspace(_) | CommandKind::Other => return None,
    })
}

impl ClientApp {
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
            scratch_has_keyboard: self.scratch_has_keyboard(),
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
                scratch_has_keyboard: true,
                ..window
            };
        }
        WindowFacts {
            focused: Some(term),
            key_target: Some(term),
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

#[cfg(test)]
mod tests {
    use super::*;
    use jetty_config::Action;
    use jetty_protocol::{LayoutNode, Pos, PosRange, ScratchView, ScreenView, TabView};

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
                tab.layout
                    .nodes
                    .try_push(LayoutNode::Split {
                        dir: SplitDir::Right,
                        ratio: 0.5,
                    })
                    .expect("within the cap");
                tab.layout
                    .nodes
                    .try_push(LayoutNode::Leaf(t(*a)))
                    .expect("within the cap");
                tab.layout
                    .nodes
                    .try_push(LayoutNode::Leaf(t(*b)))
                    .expect("within the cap");
            } else {
                tab.layout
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
    fn closing_the_last_tab_ends_the_scratch_terminal() {
        let w = ws(&[&[1, 2]]);
        assert_eq!(
            tabs_close_ends(&w, &|id| id == tab(1)),
            Ended {
                terms: vec![t(1), t(2)],
                scratch: Some(t(99)),
            }
        );
        let w = ws(&[&[1], &[2]]);
        assert_eq!(tabs_close_ends(&w, &|id| id == tab(1)).scratch, None);
        assert_eq!(tabs_close_ends(&w, &|id| id != tab(2)).scratch, None);
    }

    #[test]
    fn closing_the_last_pane_ends_the_scratch_terminal() {
        assert_eq!(
            pane_close_ends(&ws(&[&[1]]), t(1)),
            Ended {
                terms: vec![t(1)],
                scratch: Some(t(99)),
            }
        );
        assert_eq!(pane_close_ends(&ws(&[&[1, 2]]), t(1)).scratch, None);
        assert_eq!(pane_close_ends(&ws(&[&[1], &[2]]), t(1)).scratch, None);
        // Closing the scratch terminal itself ends only it.
        assert_eq!(
            pane_close_ends(&ws(&[&[1]]), t(99)),
            Ended {
                terms: vec![t(99)],
                scratch: None,
            }
        );
    }

    #[test]
    fn a_busy_scratch_terminal_the_close_ends_is_asked_about() {
        let own = "A program is still running in this tab. Close it?";
        let ended = tabs_close_ends(&ws(&[&[1]]), &|_| true);
        assert_eq!(close_question(&ended, |_| false, own), None);
        assert_eq!(close_question(&ended, |x| x == t(1), own), Some(own));
        assert_eq!(
            close_question(&ended, |x| x == t(99), own),
            Some(SCRATCH_BUSY)
        );
        assert_eq!(close_question(&ended, |_| true, own), Some(BOTH_BUSY));
        // A busy scratch terminal the close leaves running asks nothing.
        let ended = tabs_close_ends(&ws(&[&[1], &[2]]), &|id| id == tab(1));
        assert_eq!(close_question(&ended, |x| x == t(99), own), None);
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
        assert_eq!(d.category, jetty_config::Category::Appearance);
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
        app.run_action(jetty_config::Action::OpenSettings);
        assert!(matches!(app.dialog.as_ref(), Some(Dialog::Settings(_))));
    }

    #[test]
    fn a_split_reads_the_profile_of_the_pane_it_splits() {
        let mut w = ws(&[&[1, 2]]);
        let mut named = jetty_protocol::TerminalView::default();
        named.id = t(2);
        named.profile = Some(jetty_protocol::WireName::cut("Notes"));
        let mut plain = jetty_protocol::TerminalView::default();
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
