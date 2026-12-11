//! Keyboard routing and shortcut actions: resize mode, key events, paste,
//! pane focus, tab cycling and scrolling.

use egui::Key;
use jetty_config::Action;
use jetty_core::FocusDir;
use jetty_protocol::{
    ClientMsg, KeyEvent, KeyKind, SessionId, SplitDir, TabId, TerminalId, WireText,
};

use super::ClientApp;
use crate::command::Command;
use crate::input::{PasteError, check_paste, is_modifier};
use crate::input_router::{ResizeKey, Routed, resize_key};
use crate::menu_keys::MenuNav;
use crate::search::SearchSlot;
use crate::select_mode::MarkMode;
use crate::selection::Selection;

impl ClientApp {
    /// Routes this frame's keyboard events to the search bar, select mode,
    /// menu mode, shortcuts or the terminal the keyboard drives (the scratch
    /// terminal when it has focus); to the Overview overlay while it is open.
    /// Nothing goes to the terminal while a dialog is open, the search bar
    /// is open, or select mode or menu mode is on.
    pub(super) fn handle_keys(&mut self) {
        // An interrupt `ime_output` did not send (a frame that returned before it)
        // must not outlive that frame.
        self.ime.take_interrupt();
        self.events.clear();
        let events = &mut self.events;
        self.ctx.input(|i| events.extend(i.events.iter().cloned()));
        self.tag_keys();
        self.end_stale_resize_mode();
        self.end_stale_menu_mode();
        self.end_stale_search();
        self.end_stale_select_mode();
        self.tick_select_mode();
        if self.dialog.is_open() {
            self.keys.forget();
            self.forward_clipboard_keys_to_dialog();
            return;
        }
        if self.overview.is_some() {
            // The overlay routes its own keys: a release owed to a terminal
            // before it opened must not reach another after it closes.
            self.keys.forget();
            self.overview_keys();
            return;
        }
        let events = std::mem::take(&mut self.events);
        let tags = std::mem::take(&mut self.tags);
        let mut routed = Vec::new();
        debug_assert_eq!(tags.len(), events.len(), "`tag_keys` tags every event");
        for (i, ev) in events.iter().enumerate() {
            // `tags` is `events`' (filled by `tag_keys`). A release build that broke that would go untagged, not
            // panic.
            let tag = tags.get(i).copied().flatten();
            // A dialog opened by an earlier event of this frame takes the rest
            // (its text field gets focus next frame); nothing reaches a terminal.
            // So does the Overview opened by an earlier event.
            if self.dialog.is_open() || self.overview.is_some() {
                break;
            }
            // A release owed to the terminal is sent even when menu mode takes
            // the event.
            self.keys.flush_pending(ev, &mut routed);
            self.keys.owed_release(ev, &self.key_tags, &mut routed);
            self.dispatch(&mut routed);
            // The open search bar takes every event. The press that
            // closed it (its chord, say) types nothing: its `Text`, which
            // follows, reaches the router with the bar gone.
            if self.search_event(ev) {
                if self.search.bar().is_none() {
                    self.keys.swallow_text_of(ev);
                }
                continue;
            }
            // So does select mode, and so with the press that left it.
            if self.select_event(ev) {
                if self.select.is_none() {
                    self.keys.swallow_text_of(ev);
                }
                continue;
            }
            // Menu mode sees every event first; its keys reach nothing else.
            if self.menu_mode_event(ev) {
                continue;
            }
            // The input method's events, and key presses and text while a
            // preedit shows (releases go on to the key router).
            if self.ime_event(ev) {
                continue;
            }
            // In resize mode the arrows, Enter and Escape are the mode's.
            let mut leaves = false;
            if self.resize_mode.is_some()
                && let egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } = ev
            {
                match resize_key(*key, *modifiers) {
                    ResizeKey::Nudge(dir, cells) => {
                        self.nudge_pane(dir, cells);
                        continue;
                    }
                    ResizeKey::Finish => {
                        self.resize_mode = None;
                        continue;
                    }
                    ResizeKey::Other => leaves = true,
                }
            }
            self.keys.route(
                ev,
                tag,
                &mut self.key_tags,
                &self.bindings,
                &self.profiles.bindings,
                &mut routed,
            );
            // The mode's own chord toggles it off (in `run`) instead.
            if leaves
                && !routed
                    .iter()
                    .any(|r| matches!(r, Routed::Action(Action::ResizeMode)))
            {
                self.resize_mode = None;
            }
            // Holding the chord that just closed the palette must not reopen it.
            if matches!(ev, egui::Event::Key { repeat: true, .. }) {
                routed.retain(|r| !matches!(r, Routed::Action(Action::CommandPalette)));
            }
            self.dispatch(&mut routed);
        }
        self.keys.finish_frame(&mut self.key_tags, &mut routed);
        self.dispatch(&mut routed);
        self.finish_search_frame();
        self.events = events;
        self.tags = tags;
    }

    /// Matches the key tap's new records to the frame's events (ADR-0033):
    /// each event goes through the tagger once, here, before a dialog, the
    /// Overview, the search bar, select mode, menu mode, the input method or
    /// resize mode sees it, so a keypad press any of them takes still
    /// consumes its record. `tags[i]` is `events[i]`'s tag.
    ///
    /// What it drains while the window lacks the keyboard, and in the first
    /// frame after a pass that lacked it, is dropped: the tap keeps its queue
    /// across a focus change, and such a record may be from before it. (A
    /// keypad press in that first frame goes as its main-row twin.)
    pub(super) fn tag_keys(&mut self) {
        let focused = super::window_has_focus(&self.ctx);
        let tap = self.raise.key_tap(self.other_key_tap.as_mut());
        self.key_tags.begin_frame(tap);
        if std::mem::replace(&mut self.key_focus_lost, !focused) || !focused {
            self.key_tags.forget();
        }
        self.tags.clear();
        for ev in &self.events {
            self.tags.push(self.key_tags.tag(ev));
        }
    }

    /// Ends resize mode when a dialog (the palette included) opens, the
    /// scratch terminal takes the keyboard, the Overview opens (by any path:
    /// command, mouse, tray), the window loses focus, or the active tab is
    /// not the one the mode began in.
    fn end_stale_resize_mode(&mut self) {
        let Some(tab) = self.resize_mode else { return };
        let focused = self.ctx.input(|i| i.focused);
        if self.dialog.is_open()
            || self.overview.is_some()
            || self.scratch_has_keys()
            || !focused
            || self.active_tab_id() != Some(tab)
        {
            self.resize_mode = None;
        }
    }

    /// Ends every keyboard mode before another turns on (see [`end_modes`]).
    pub(super) fn end_modes(&mut self) {
        end_modes(
            &mut self.menu,
            &mut self.resize_mode,
            &mut self.search,
            &mut self.select,
            &mut self.selection,
        );
    }

    /// Moves the focused pane's edge `cells` cells towards `dir` (the
    /// innermost split across that axis), sending the new ratio.
    pub(super) fn nudge_pane(&mut self, dir: FocusDir, cells: u16) {
        if self.scratch_has_keys() {
            return;
        }
        let (Some(from), Some(ws)) = (self.focused, &self.ws) else {
            return;
        };
        let Some(tab) = usize::try_from(ws.active_tab)
            .ok()
            .and_then(|i| ws.tabs.get(i))
        else {
            return;
        };
        let a = self.geom.area;
        let area = jetty_core::Rect {
            x: a.left(),
            y: a.top(),
            w: a.width().max(1.0),
            h: a.height().max(1.0),
        };
        let cell_px = match dir {
            FocusDir::Left | FocusDir::Right => self.cell_px.0,
            FocusDir::Up | FocusDir::Down => self.cell_px.1,
        };
        let step = f32::from(cells) * cell_px / self.ppp;
        if let Some((sep, ratio)) = crate::panes::nudge(&tab.layout, area, from, dir, step) {
            self.commit_ratio(&sep, ratio);
        }
    }

    /// The app turns egui's clipboard shortcuts off (so Ctrl+C/V/X reach the
    /// shell); a dialog's text field still gets them through these requests.
    fn forward_clipboard_keys_to_dialog(&self) {
        for ev in &self.events {
            if let egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = ev
                && modifiers.command_only()
            {
                let cmd = match key {
                    Key::C => egui::ViewportCommand::RequestCopy,
                    Key::X => egui::ViewportCommand::RequestCut,
                    Key::V => egui::ViewportCommand::RequestPaste,
                    _ => continue,
                };
                self.ctx.send_viewport_cmd(cmd);
            }
        }
    }

    /// Carries out what the router made of the frame's events, in order.
    fn dispatch(&mut self, routed: &mut Vec<Routed>) {
        for item in routed.drain(..) {
            match item {
                Routed::Action(a) => self.run_action(a),
                Routed::Profile(i) => self.run(Command::NewTabWith(i)),
                Routed::Key(event) => self.send_key(event),
                Routed::Text(text) => self.send_text(text),
                Routed::Paste(text) => self.paste_text(&text),
            }
        }
    }

    /// Sends a key event to the keyboard's terminal. A press that types
    /// returns the terminal to the live screen first and clears the
    /// selection; releases and modifier keys are just sent.
    fn send_key(&mut self, event: KeyEvent) {
        let Some(term) = self.key_target() else {
            return;
        };
        if event.kind != KeyKind::Release && !is_modifier(&event) {
            self.start_typing(term);
        }
        self.send(ClientMsg::Key { term, event });
    }

    /// Sends text with no key behind it (a compose result, an input
    /// method's commit) to the keyboard's terminal.
    pub(super) fn send_text(&mut self, text: String) {
        let Some(term) = self.key_target() else {
            return;
        };
        match WireText::try_new(text) {
            Ok(text) => {
                self.start_typing(term);
                self.send(ClientMsg::Text { term, text });
            }
            Err(e) => self.show_notice(format!("Not typed: {e}")),
        }
    }

    /// Typing returns a scrolled-back terminal to the live screen and drops
    /// the selection.
    fn start_typing(&mut self, term: TerminalId) {
        self.scroll_to_live(term);
        self.selection = None;
    }

    /// Returns `term` to the live screen if it is scrolled back.
    pub(super) fn scroll_to_live(&mut self, term: TerminalId) {
        if self.terms.get(&term).is_some_and(|v| v.viewport_offset > 0) {
            self.scroll(term, None);
        }
    }

    /// Clipboard text arrived; it is pasted only if the paste action asked
    /// for it.
    fn paste_text(&mut self, text: &str) {
        let Some(term) = self.pending_paste.take() else {
            return;
        };
        self.paste_to(term, text);
    }

    /// Pastes `text` into `term`; the server frames it for the program.
    pub(super) fn paste_to(&mut self, term: TerminalId, text: &str) {
        match check_paste(text) {
            Ok(text) => {
                self.scroll_to_live(term);
                self.send(ClientMsg::Paste { term, text });
            }
            Err(e @ PasteError::TooLarge { .. }) => self.show_notice(format!("Not pasted: {e}")),
        }
    }

    /// Carries out a shortcut (see [`Self::shortcut_outcome`]).
    pub(super) fn run_action(&mut self, action: Action) {
        match self.shortcut_outcome(action) {
            Shortcut::Run(c) => self.run(c),
            Shortcut::NewWorkspaceHere => self.start_new_workspace(None),
            Shortcut::Focus(dir) => self.move_focus(dir),
            Shortcut::CycleTab(forward) => self.cycle_tab(forward),
            Shortcut::ScrollPage(up) => self.scroll_page(up),
            Shortcut::MenuMode => self.toggle_menu_mode(),
            Shortcut::Nothing => {}
        }
    }

    /// What a shortcut does. Splits act on the focused pane; closing,
    /// promoting a pane, pasting, selecting and scrolling act on the keyboard's terminal (the
    /// scratch terminal when it has focus).
    pub(super) fn shortcut_outcome(&self, action: Action) -> Shortcut {
        let focused = self.focused;
        let keys = self.key_target();
        let cmd = match action {
            Action::NewTab => Some(Command::NewTab),
            // Single window mode opens no second window (ADR-0031): New
            // Window's shortcut starts a new workspace here (with a
            // generated name: only New Workspace asks for one), Move Tab to
            // New Window's does nothing.
            Action::NewWindow if self.single_window() => {
                return Shortcut::NewWorkspaceHere;
            }
            Action::NewWindow => Some(Command::NewWindow),
            Action::ClosePane => keys.map(Command::CloseTerminal),
            Action::SplitRight => focused.map(|t| Command::Split(t, SplitDir::Right)),
            Action::SplitDown => focused.map(|t| Command::Split(t, SplitDir::Down)),
            Action::FocusLeft => return Shortcut::Focus(FocusDir::Left),
            Action::FocusRight => return Shortcut::Focus(FocusDir::Right),
            Action::FocusUp => return Shortcut::Focus(FocusDir::Up),
            Action::FocusDown => return Shortcut::Focus(FocusDir::Down),
            Action::NextTab => return Shortcut::CycleTab(true),
            Action::PrevTab => return Shortcut::CycleTab(false),
            Action::Copy => Some(Command::Copy),
            Action::Paste => keys.map(Command::Paste),
            Action::SelectAll => keys.map(Command::SelectAll),
            Action::ScrollPageUp => return Shortcut::ScrollPage(true),
            Action::ScrollPageDown => return Shortcut::ScrollPage(false),
            Action::FontBigger => Some(Command::FontBigger),
            Action::FontSmaller => Some(Command::FontSmaller),
            Action::FontReset => Some(Command::FontReset),
            Action::CommandPalette => Some(Command::OpenPalette),
            Action::OpenSettings => Some(Command::OpenSettings),
            Action::ToggleScratch => Some(Command::ToggleScratch),
            Action::PromoteScratch => Some(Command::PromoteScratch),
            Action::PromotePane => keys.map(Command::PromotePane),
            Action::CloseWindow => Some(Command::CloseWindow),
            Action::QuitAll => Some(Command::QuitAll),
            Action::MoveTabToNewWindow if self.single_window() => None,
            Action::MoveTabToNewWindow => self
                .ws
                .as_ref()
                .and_then(|w| usize::try_from(w.active_tab).ok())
                .map(Command::MoveTabToNewWindow),
            Action::ResizeMode => Some(Command::ResizeMode),
            Action::ResizeLeft => Some(Command::Resize(FocusDir::Left)),
            Action::ResizeRight => Some(Command::Resize(FocusDir::Right)),
            Action::ResizeUp => Some(Command::Resize(FocusDir::Up)),
            Action::ResizeDown => Some(Command::Resize(FocusDir::Down)),
            Action::ToggleActivityPanel => focused.map(Command::ToggleActivityPanel),
            Action::MenuMode => return Shortcut::MenuMode,
            Action::NewWorkspace => Some(Command::NewWorkspace),
            Action::RenameWorkspace => Some(Command::RenameWorkspace),
            Action::EndWorkspace => self.ws.as_ref().map(|w| Command::EndWorkspace(w.id)),
            Action::OpenOverview => Some(Command::OpenOverview),
            Action::Find => keys.map(Command::Find),
            Action::SelectMode => keys.map(Command::SelectMode),
            _ => {
                let ws = self.ws.as_ref();
                tab_action_command(
                    action,
                    ws.and_then(|w| usize::try_from(w.active_tab).ok()),
                    ws.map_or(0, |w| w.tabs.len()),
                    self.closed.first().map(|s| s.id),
                )
            }
        };
        cmd.map_or(Shortcut::Nothing, Shortcut::Run)
    }

    /// Moves pane focus; does nothing while the scratch terminal has the
    /// keyboard.
    fn move_focus(&mut self, dir: FocusDir) {
        if self.scratch_has_keys() {
            return;
        }
        let (Some(layout), Some(from)) = (&self.active_layout, self.focused) else {
            return;
        };
        let a = self.geom.area;
        let area = jetty_core::Rect {
            x: a.left(),
            y: a.top(),
            w: a.width().max(1.0),
            h: a.height().max(1.0),
        };
        if let Some(to) = layout.neighbor(from.into(), dir, area) {
            self.focus(to.into());
        }
    }

    /// Focuses `term` now and tells the server.
    pub(super) fn focus(&mut self, term: TerminalId) {
        if self.focused != Some(term) {
            self.focused = Some(term);
            self.send(ClientMsg::Focus { term });
        }
    }

    fn cycle_tab(&mut self, forward: bool) {
        let Some(ws) = &self.ws else { return };
        let n = ws.tabs.len();
        if n < 2 {
            return;
        }
        let cur = usize::try_from(ws.active_tab).unwrap_or(0) % n;
        let next = if forward {
            (cur + 1) % n
        } else {
            (cur + n - 1) % n
        };
        self.run(Command::SelectTab(next));
    }

    fn scroll_page(&mut self, up: bool) {
        let Some(term) = self.key_target() else {
            return;
        };
        let rows = self
            .terms
            .get(&term)
            .map_or(1, |v| i32::from(v.grid.rows().max(1)));
        self.scroll(term, Some(if up { rows } else { -rows }));
    }

    /// Scrolls `term`'s viewport by `delta` lines (positive is back into
    /// history), or back to the live screen for `None`.
    pub(super) fn scroll(&mut self, term: TerminalId, delta: Option<i32>) {
        self.send(match delta {
            Some(delta) => ClientMsg::Scroll { term, delta },
            None => ClientMsg::ScrollToBottom { term },
        });
    }
}

/// What a shortcut does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Shortcut {
    /// Run this command.
    Run(Command),
    /// Start a new workspace here, with a generated name (New Window's
    /// shortcut in single window mode).
    NewWorkspaceHere,
    /// Move pane focus this way.
    Focus(FocusDir),
    /// Go to the next (`true`) or previous tab.
    CycleTab(bool),
    /// Scroll the keyboard's terminal a page up (`true`) or down.
    ScrollPage(bool),
    /// Enter or leave menu mode.
    MenuMode,
    /// Nothing.
    Nothing,
}

/// Ends every keyboard mode: menu mode, resize mode, the search bar and
/// select mode. Modes are mutually exclusive: each mode's entry point
/// calls this before turning itself on. Leaving select mode drops its
/// selection, as every other way out of it does (Windows Terminal's mark
/// mode); with select mode off, `selection` (the mouse's) is kept.
pub(super) fn end_modes(
    menu: &mut MenuNav,
    resize: &mut Option<TabId>,
    search: &mut SearchSlot,
    select: &mut Option<MarkMode>,
    selection: &mut Option<Selection>,
) {
    menu.leave();
    *resize = None;
    search.close();
    if select.take().is_some() {
        *selection = None;
    }
}

/// The command a tab action runs, given the active tab's index, how many
/// tabs there are and the newest recently closed session (the closed list
/// is newest first). `None` when there is nothing to act on: no such tab,
/// either end of the tab bar for a move, an empty closed list, or an action
/// that is not a tab action.
#[must_use]
pub(super) fn tab_action_command(
    action: Action,
    active: Option<usize>,
    tab_count: usize,
    newest_closed: Option<SessionId>,
) -> Option<Command> {
    let go_to = |n: usize| (n < tab_count).then_some(Command::SelectTab(n));
    match action {
        Action::CloseTab => active.map(Command::CloseTab),
        Action::RenameTab => active.map(Command::RenameTab),
        Action::ReopenClosed => newest_closed.map(Command::ReopenClosed),
        Action::GoToTab1 => go_to(0),
        Action::GoToTab2 => go_to(1),
        Action::GoToTab3 => go_to(2),
        Action::GoToTab4 => go_to(3),
        Action::GoToTab5 => go_to(4),
        Action::GoToTab6 => go_to(5),
        Action::GoToTab7 => go_to(6),
        Action::GoToTab8 => go_to(7),
        Action::GoToLastTab => go_to(tab_count.checked_sub(1)?),
        Action::MoveTabLeft => {
            let from = active?;
            Some(Command::MoveTab {
                from,
                to: from.checked_sub(1)?,
            })
        }
        Action::MoveTabRight => {
            let from = active?;
            (from + 1 < tab_count).then_some(Command::MoveTab { from, to: from + 1 })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jetty_config::WindowMode;
    use jetty_protocol::{AttachTo, LayoutNode, SessionView, TabView, WorkspaceView};

    use super::super::empty_window::EmptyWindow;
    use super::super::test_support::{split, term, with_scratch};

    /// A workspace whose tabs each hold one terminal, the first active.
    fn tabs(terms: &[u64]) -> WorkspaceView {
        let mut ws = WorkspaceView::default();
        for &n in terms {
            let mut tab = TabView::default();
            tab.layout.nodes = [LayoutNode::Leaf(term(n))].into();
            tab.focused = term(n);
            ws.tabs.try_push(tab).expect("within the cap");
        }
        ws
    }

    /// A recently closed session.
    fn closed(id: u64) -> SessionView {
        let mut s = SessionView::default();
        s.id = SessionId::from(id);
        s
    }

    /// The windows the outcome table has a column for, by name.
    fn windows() -> Vec<(&'static str, ClientApp)> {
        let no_workspace = || {
            let mut app = ClientApp::for_test();
            app.empty = EmptyWindow::new(&AttachTo::Overview);
            app
        };
        let showing = |ws: WorkspaceView| {
            let mut app = ClientApp::for_test();
            app.show(ws);
            app.focused = Some(term(1));
            app
        };
        let mut none_closed = no_workspace();
        none_closed.closed = vec![closed(5)];
        let mut scratch = showing(with_scratch(
            split(SplitDir::Right, term(1), term(2)),
            term(99),
        ));
        scratch.scratch.focus = true;
        let mut single = showing(tabs(&[1, 2]));
        single.settings.workspaces.window_mode = WindowMode::Single;
        let mut with_closed = showing(tabs(&[1]));
        with_closed.closed = vec![closed(5)];
        let mut selection = showing(tabs(&[1]));
        selection.selection = Some(Selection::new(term(1), jetty_protocol::Pos::default()));
        vec![
            ("none", no_workspace()),
            ("none+closed", none_closed),
            ("one", showing(tabs(&[1]))),
            ("two", showing(tabs(&[1, 2]))),
            ("split", showing(split(SplitDir::Right, term(1), term(2)))),
            ("scratch", scratch),
            ("single", single),
            ("closed", with_closed),
            ("selection", selection),
        ]
    }

    /// An outcome as one word of the table: the command run, `-` for
    /// nothing.
    fn cell(outcome: Shortcut) -> String {
        let text = match outcome {
            Shortcut::Run(c) => format!("{c:?}"),
            Shortcut::Nothing => "-".to_owned(),
            other => format!("{other:?}"),
        };
        text.replace(' ', "")
            .replace("TerminalId(", "t(")
            .replace("SessionId(", "s(")
            .replace("WorkspaceId(", "w(")
    }

    /// Every action's outcome in every window: the header row, then a row
    /// per action, the action's name first.
    fn outcome_rows() -> Vec<Vec<String>> {
        let windows = windows();
        let mut rows = vec![
            std::iter::once("action".to_owned())
                .chain(windows.iter().map(|(name, _)| (*name).to_owned()))
                .collect::<Vec<_>>(),
        ];
        for &action in Action::ALL {
            rows.push(
                std::iter::once(action.name().to_owned())
                    .chain(
                        windows
                            .iter()
                            .map(|(_, app)| cell(app.shortcut_outcome(action))),
                    )
                    .collect(),
            );
        }
        rows
    }

    /// `rows` as a table, its columns aligned.
    fn aligned(rows: &[Vec<String>]) -> String {
        let width = |c: usize| rows.iter().map(|r| r[c].len()).max().unwrap_or(0);
        let widths: Vec<usize> = (0..rows[0].len()).map(width).collect();
        let mut out = String::new();
        for row in rows {
            let line: Vec<String> = row
                .iter()
                .zip(&widths)
                .map(|(cell, w)| format!("{cell:<w$}"))
                .collect();
            out.push_str(line.join(" ").trim_end());
            out.push('\n');
        }
        out
    }

    /// The table's words, a row per line, with `#` comments and alignment
    /// dropped.
    fn words(table: &str) -> Vec<Vec<&str>> {
        table
            .lines()
            .map(|l| l.split('#').next().unwrap_or_default())
            .map(|l| l.split_whitespace().collect::<Vec<_>>())
            .filter(|w| !w.is_empty())
            .collect()
    }

    /// Every shortcut's outcome, in a window with no workspace (with and
    /// without recently closed sessions), one tab, two tabs (the first
    /// active), a split tab, the scratch terminal holding the keyboard over
    /// a split tab, single window mode (two tabs), a closed list, and a
    /// selection. `-` is nothing.
    const OUTCOMES: &str = r"
action                 none              none+closed        one                       two                       split                     scratch                   single                    closed                    selection
new_tab                NewTab            NewTab             NewTab                    NewTab                    NewTab                    NewTab                    NewTab                    NewTab                    NewTab
new_window             NewWindow         NewWindow          NewWindow                 NewWindow                 NewWindow                 NewWindow                 NewWorkspaceHere          NewWindow                 NewWindow
close_pane             -                 -                  CloseTerminal(t(1))       CloseTerminal(t(1))       CloseTerminal(t(1))       CloseTerminal(t(99))      CloseTerminal(t(1))       CloseTerminal(t(1))       CloseTerminal(t(1))
split_right            -                 -                  Split(t(1),Right)         Split(t(1),Right)         Split(t(1),Right)         Split(t(1),Right)         Split(t(1),Right)         Split(t(1),Right)         Split(t(1),Right)
split_down             -                 -                  Split(t(1),Down)          Split(t(1),Down)          Split(t(1),Down)          Split(t(1),Down)          Split(t(1),Down)          Split(t(1),Down)          Split(t(1),Down)
focus_left             Focus(Left)       Focus(Left)        Focus(Left)               Focus(Left)               Focus(Left)               Focus(Left)               Focus(Left)               Focus(Left)               Focus(Left)
focus_right            Focus(Right)      Focus(Right)       Focus(Right)              Focus(Right)              Focus(Right)              Focus(Right)              Focus(Right)              Focus(Right)              Focus(Right)
focus_up               Focus(Up)         Focus(Up)          Focus(Up)                 Focus(Up)                 Focus(Up)                 Focus(Up)                 Focus(Up)                 Focus(Up)                 Focus(Up)
focus_down             Focus(Down)       Focus(Down)        Focus(Down)               Focus(Down)               Focus(Down)               Focus(Down)               Focus(Down)               Focus(Down)               Focus(Down)
next_tab               CycleTab(true)    CycleTab(true)     CycleTab(true)            CycleTab(true)            CycleTab(true)            CycleTab(true)            CycleTab(true)            CycleTab(true)            CycleTab(true)
prev_tab               CycleTab(false)   CycleTab(false)    CycleTab(false)           CycleTab(false)           CycleTab(false)           CycleTab(false)           CycleTab(false)           CycleTab(false)           CycleTab(false)
copy                   Copy              Copy               Copy                      Copy                      Copy                      Copy                      Copy                      Copy                      Copy
paste                  -                 -                  Paste(t(1))               Paste(t(1))               Paste(t(1))               Paste(t(99))              Paste(t(1))               Paste(t(1))               Paste(t(1))
scroll_page_up         ScrollPage(true)  ScrollPage(true)   ScrollPage(true)          ScrollPage(true)          ScrollPage(true)          ScrollPage(true)          ScrollPage(true)          ScrollPage(true)          ScrollPage(true)
scroll_page_down       ScrollPage(false) ScrollPage(false)  ScrollPage(false)         ScrollPage(false)         ScrollPage(false)         ScrollPage(false)         ScrollPage(false)         ScrollPage(false)         ScrollPage(false)
font_bigger            FontBigger        FontBigger         FontBigger                FontBigger                FontBigger                FontBigger                FontBigger                FontBigger                FontBigger
font_smaller           FontSmaller       FontSmaller        FontSmaller               FontSmaller               FontSmaller               FontSmaller               FontSmaller               FontSmaller               FontSmaller
font_reset             FontReset         FontReset          FontReset                 FontReset                 FontReset                 FontReset                 FontReset                 FontReset                 FontReset
select_all             -                 -                  SelectAll(t(1))           SelectAll(t(1))           SelectAll(t(1))           SelectAll(t(99))          SelectAll(t(1))           SelectAll(t(1))           SelectAll(t(1))
command_palette        OpenPalette       OpenPalette        OpenPalette               OpenPalette               OpenPalette               OpenPalette               OpenPalette               OpenPalette               OpenPalette
open_settings          OpenSettings      OpenSettings       OpenSettings              OpenSettings              OpenSettings              OpenSettings              OpenSettings              OpenSettings              OpenSettings
toggle_scratch         ToggleScratch     ToggleScratch      ToggleScratch             ToggleScratch             ToggleScratch             ToggleScratch             ToggleScratch             ToggleScratch             ToggleScratch
promote_scratch        PromoteScratch    PromoteScratch     PromoteScratch            PromoteScratch            PromoteScratch            PromoteScratch            PromoteScratch            PromoteScratch            PromoteScratch
promote_pane           -                 -                  PromotePane(t(1))         PromotePane(t(1))         PromotePane(t(1))         PromotePane(t(99))        PromotePane(t(1))         PromotePane(t(1))         PromotePane(t(1))
move_tab_to_new_window -                 -                  MoveTabToNewWindow(0)     MoveTabToNewWindow(0)     MoveTabToNewWindow(0)     MoveTabToNewWindow(0)     -                         MoveTabToNewWindow(0)     MoveTabToNewWindow(0)
close_window           CloseWindow       CloseWindow        CloseWindow               CloseWindow               CloseWindow               CloseWindow               CloseWindow               CloseWindow               CloseWindow
quit_all               QuitAll           QuitAll            QuitAll                   QuitAll                   QuitAll                   QuitAll                   QuitAll                   QuitAll                   QuitAll
resize_mode            ResizeMode        ResizeMode         ResizeMode                ResizeMode                ResizeMode                ResizeMode                ResizeMode                ResizeMode                ResizeMode
resize_left            Resize(Left)      Resize(Left)       Resize(Left)              Resize(Left)              Resize(Left)              Resize(Left)              Resize(Left)              Resize(Left)              Resize(Left)
resize_right           Resize(Right)     Resize(Right)      Resize(Right)             Resize(Right)             Resize(Right)             Resize(Right)             Resize(Right)             Resize(Right)             Resize(Right)
resize_up              Resize(Up)        Resize(Up)         Resize(Up)                Resize(Up)                Resize(Up)                Resize(Up)                Resize(Up)                Resize(Up)                Resize(Up)
resize_down            Resize(Down)      Resize(Down)       Resize(Down)              Resize(Down)              Resize(Down)              Resize(Down)              Resize(Down)              Resize(Down)              Resize(Down)
menu_mode              MenuMode          MenuMode           MenuMode                  MenuMode                  MenuMode                  MenuMode                  MenuMode                  MenuMode                  MenuMode
close_tab              -                 -                  CloseTab(0)               CloseTab(0)               CloseTab(0)               CloseTab(0)               CloseTab(0)               CloseTab(0)               CloseTab(0)
rename_tab             -                 -                  RenameTab(0)              RenameTab(0)              RenameTab(0)              RenameTab(0)              RenameTab(0)              RenameTab(0)              RenameTab(0)
reopen_closed          -                 ReopenClosed(s(5)) -                         -                         -                         -                         -                         ReopenClosed(s(5))        -
go_to_tab_1            -                 -                  SelectTab(0)              SelectTab(0)              SelectTab(0)              SelectTab(0)              SelectTab(0)              SelectTab(0)              SelectTab(0)
go_to_tab_2            -                 -                  -                         SelectTab(1)              -                         -                         SelectTab(1)              -                         -
go_to_tab_3            -                 -                  -                         -                         -                         -                         -                         -                         -
go_to_tab_4            -                 -                  -                         -                         -                         -                         -                         -                         -
go_to_tab_5            -                 -                  -                         -                         -                         -                         -                         -                         -
go_to_tab_6            -                 -                  -                         -                         -                         -                         -                         -                         -
go_to_tab_7            -                 -                  -                         -                         -                         -                         -                         -                         -
go_to_tab_8            -                 -                  -                         -                         -                         -                         -                         -                         -
go_to_last_tab         -                 -                  SelectTab(0)              SelectTab(1)              SelectTab(0)              SelectTab(0)              SelectTab(1)              SelectTab(0)              SelectTab(0)
move_tab_left          -                 -                  -                         -                         -                         -                         -                         -                         -
move_tab_right         -                 -                  -                         MoveTab{from:0,to:1}      -                         -                         MoveTab{from:0,to:1}      -                         -
new_workspace          NewWorkspace      NewWorkspace       NewWorkspace              NewWorkspace              NewWorkspace              NewWorkspace              NewWorkspace              NewWorkspace              NewWorkspace
rename_workspace       RenameWorkspace   RenameWorkspace    RenameWorkspace           RenameWorkspace           RenameWorkspace           RenameWorkspace           RenameWorkspace           RenameWorkspace           RenameWorkspace
end_workspace          -                 -                  EndWorkspace(w(0))        EndWorkspace(w(0))        EndWorkspace(w(0))        EndWorkspace(w(0))        EndWorkspace(w(0))        EndWorkspace(w(0))        EndWorkspace(w(0))
toggle_activity_panel  -                 -                  ToggleActivityPanel(t(1)) ToggleActivityPanel(t(1)) ToggleActivityPanel(t(1)) ToggleActivityPanel(t(1)) ToggleActivityPanel(t(1)) ToggleActivityPanel(t(1)) ToggleActivityPanel(t(1))
open_overview          OpenOverview      OpenOverview       OpenOverview              OpenOverview              OpenOverview              OpenOverview              OpenOverview              OpenOverview              OpenOverview
find                   -                 -                  Find(t(1))                Find(t(1))                Find(t(1))                Find(t(99))               Find(t(1))                Find(t(1))                Find(t(1))
select_mode            -                 -                  SelectMode(t(1))          SelectMode(t(1))          SelectMode(t(1))          SelectMode(t(99))         SelectMode(t(1))          SelectMode(t(1))          SelectMode(t(1))
";

    #[test]
    fn today_s_shortcut_outcomes() {
        let rows = outcome_rows();
        let expected = words(OUTCOMES);
        let header = &rows[0];
        let mut changed = Vec::new();
        for row in &rows[1..] {
            let Some(want) = expected.iter().find(|w| w[0] == row[0]) else {
                changed.push(format!("{}: no expected row", row[0]));
                continue;
            };
            for (i, now) in row.iter().enumerate().skip(1) {
                let before = want.get(i).copied().unwrap_or("(none)");
                if before != now {
                    changed.push(format!(
                        "cell: {} in {}: before {before}, after {now}",
                        row[0], header[i]
                    ));
                }
            }
        }
        assert!(
            changed.is_empty(),
            "{}\n\nthe outcome table, now:\n{}",
            changed.join("\n"),
            aligned(&rows)
        );
        assert_eq!(
            expected.len(),
            rows.len(),
            "a row per action, and the header"
        );
    }

    #[test]
    fn entering_a_mode_ends_the_others() {
        let mut menu = MenuNav::default();
        menu.enter();
        let mut resize = Some(TabId::from(3));
        let mut search = SearchSlot::default();
        search.open(TerminalId::from(1));
        let mut select = Some(MarkMode::new(
            TerminalId::from(1),
            jetty_protocol::Pos::default(),
        ));
        let mut selection = Some(Selection::new(
            TerminalId::from(1),
            jetty_protocol::Pos::default(),
        ));
        end_modes(
            &mut menu,
            &mut resize,
            &mut search,
            &mut select,
            &mut selection,
        );
        assert!(!menu.is_on());
        assert_eq!(resize, None);
        assert!(search.bar().is_none(), "Resize Panes closes the search bar");
        assert_eq!(select, None, "and select mode");
        assert_eq!(selection, None, "leaving select mode drops its selection");

        // With select mode off, a mouse selection stays (the bar's Copy chord
        // copies it).
        let mut selection = Some(Selection::new(
            TerminalId::from(1),
            jetty_protocol::Pos::default(),
        ));
        search.open(TerminalId::from(1));
        end_modes(
            &mut menu,
            &mut resize,
            &mut search,
            &mut select,
            &mut selection,
        );
        assert!(selection.is_some());
    }

    #[test]
    fn tab_action_command_maps_and_clamps() {
        let sid = SessionId::from(9);
        // GoToTab3 with 2 tabs: no such tab.
        assert_eq!(tab_action_command(Action::GoToTab3, Some(0), 2, None), None);
        assert_eq!(
            tab_action_command(Action::GoToTab2, Some(0), 2, None),
            Some(Command::SelectTab(1))
        );
        assert_eq!(
            tab_action_command(Action::GoToLastTab, Some(0), 4, None),
            Some(Command::SelectTab(3))
        );
        assert_eq!(tab_action_command(Action::GoToLastTab, None, 0, None), None);
        assert_eq!(
            tab_action_command(Action::MoveTabLeft, Some(0), 3, None),
            None
        );
        assert_eq!(
            tab_action_command(Action::MoveTabLeft, Some(2), 3, None),
            Some(Command::MoveTab { from: 2, to: 1 })
        );
        assert_eq!(
            tab_action_command(Action::MoveTabRight, Some(1), 3, None),
            Some(Command::MoveTab { from: 1, to: 2 })
        );
        assert_eq!(
            tab_action_command(Action::MoveTabRight, Some(2), 3, None),
            None
        );
        assert_eq!(
            tab_action_command(Action::ReopenClosed, Some(0), 1, None),
            None
        );
        assert_eq!(
            tab_action_command(Action::ReopenClosed, None, 0, Some(sid)),
            Some(Command::ReopenClosed(sid))
        );
        assert_eq!(tab_action_command(Action::CloseTab, None, 0, None), None);
        assert_eq!(
            tab_action_command(Action::CloseTab, Some(1), 2, None),
            Some(Command::CloseTab(1))
        );
        assert_eq!(
            tab_action_command(Action::RenameTab, Some(1), 2, None),
            Some(Command::RenameTab(1))
        );
        assert_eq!(tab_action_command(Action::NewTab, Some(0), 1, None), None);
    }
}
