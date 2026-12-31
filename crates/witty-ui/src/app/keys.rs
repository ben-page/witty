//! Keyboard routing: resize mode, key events, tab cycling and scrolling.
//! `focus` holds pane focus: moving it, focusing a terminal, and resize
//! mode's nudge. Shortcuts are in `shortcuts`, pastes in `paste_check`.

mod focus;

use egui::Key;
use witty_config::Action;
use witty_protocol::{ClientMsg, KeyCode, KeyEvent, KeyKind, KeyName, TerminalId, WireText};

use super::{ClientApp, Dialog};
use crate::command::Command;
use crate::input::is_modifier;
use crate::input_router::{ResizeKey, Routed, resize_key};
use crate::key_mode::{InputOwner, KeyMode, Over};
use crate::key_units::{KeyUnit, covers, pair_keys, tag_bare_texts};

impl ClientApp {
    /// Routes this frame's keyboard events by who owns the input
    /// ([`Self::input_owner`]): nothing reaches a terminal while a dialog
    /// owns it, the Overview's routing takes them under the Overview (menu
    /// mode over it included, see [`Self::overview_keys`]), and a keyboard mode
    /// sees each unit (a key press with its text, see [`pair_keys`]) before
    /// the input method, shortcuts and the terminal the keyboard drives (the
    /// scratch terminal when it has the keyboard). Whoever takes a press takes its
    /// text. The search bar takes every unit after the input method (which
    /// types into it), select mode every unit; menu mode its keys; resize
    /// mode its arrows, Enter and Escape. While Witty mode is off, a unit
    /// they leave matches only the toggle's chord ([`Self::route_key`]):
    /// every other key goes to the program.
    pub(super) fn handle_keys(&mut self) {
        // Whoever has the keys, a paste the Overview asked for is answered
        // two drawn frames later or never (see `overview::paste_pin`).
        let frame = self.ctx.cumulative_frame_nr();
        if let Some(ov) = &mut self.overview {
            ov.begin_keys(frame);
        }
        self.events.clear();
        let events = &mut self.events;
        self.ctx.input(|i| events.extend(i.events.iter().cloned()));
        self.tag_keys();
        self.end_stale_mode();
        self.tick_select_mode();
        match self.input_owner() {
            InputOwner::Dialog => {
                self.keys.forget();
                self.forward_clipboard_keys_to_dialog();
                return;
            }
            InputOwner::Menu(Over::Overview) | InputOwner::Overview => {
                // The overlay routes its own keys: a release owed to a terminal
                // before it opened must not reach another after it closes.
                self.keys.forget();
                self.overview_keys();
                return;
            }
            InputOwner::Menu(Over::Panes)
            | InputOwner::Mode
            | InputOwner::Ime(_)
            | InputOwner::Terminal(_)
            | InputOwner::Nobody => {}
        }
        let events = self.take_events();
        let mut routed = Vec::new();
        let mut dismissed_popup = false;
        let mut hint_finished = false;
        debug_assert!(
            covers(&self.units, &events),
            "`tag_keys` pairs this frame's events"
        );
        for i in 0..self.units.len() {
            // `units` are `events`' (paired by `tag_keys`). A release build that broke that would skip the unit, not
            // panic.
            let Some(unit) = self.units[i].unit(&events) else {
                continue;
            };
            // A dialog opened by an earlier unit of this frame takes the rest
            // (its text field gets focus next frame); nothing reaches a terminal.
            // So does the Overview opened by an earlier unit.
            if matches!(
                self.input_owner(),
                InputOwner::Dialog | InputOwner::Menu(Over::Overview) | InputOwner::Overview
            ) {
                break;
            }
            // A release owed to the terminal is sent even when a mode takes
            // the event.
            self.keys.owed_release(&unit, &self.key_tags, &mut routed);
            self.dispatch(&mut routed);
            if self.hint_keys(&unit, &mut hint_finished)
                || self.popup_or_mode(&unit, &mut dismissed_popup)
            {
                continue;
            }
            // The input method's events, and key presses and text while a
            // preedit shows (releases go on to the key router).
            if self.ime_event(&unit) {
                continue;
            }
            // In resize mode the arrows, Enter and Escape are the mode's.
            let mut leaves = false;
            if self.mode.resize().is_some()
                && let egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } = unit.event
            {
                match resize_key(*key, *modifiers) {
                    ResizeKey::Nudge(dir, cells) => {
                        self.nudge_pane(dir, cells);
                        continue;
                    }
                    ResizeKey::Finish => {
                        self.end_mode();
                        continue;
                    }
                    ResizeKey::Other => leaves = true,
                }
            }
            // Only an armed card can focus its Open button with Tab.
            if !leaves && self.media_key(unit.event) {
                continue;
            }
            self.route_key(&unit, &mut routed);
            // The mode's own chord toggles it off (in `run`) instead.
            if leaves
                && !routed
                    .iter()
                    .any(|r| matches!(r, Routed::Action(Action::ResizeMode)))
            {
                self.end_mode();
            }
            // Holding the chord that just closed the palette must not reopen
            // it, and one press of the Witty mode chord flips it once.
            if unit.is_repeat(&self.key_tags) {
                routed.retain(|r| {
                    !matches!(
                        r,
                        Routed::Action(Action::CommandPalette | Action::ToggleWittyMode)
                    )
                });
            }
            self.dispatch(&mut routed);
        }
        self.keys.finish_frame(&mut self.key_tags, &mut routed);
        self.dispatch(&mut routed);
        self.put_back_events(events);
    }

    /// A hint consumes the rest of its frame (a commit can arrive after
    /// its press) and autorepeat up to the corresponding physical release.
    fn hint_keys(&mut self, unit: &KeyUnit<'_>, finished: &mut bool) -> bool {
        if !*finished && !matches!(self.mode, KeyMode::Quick(_)) {
            return false;
        }
        self.keys.hold_hint(unit);
        if !*finished {
            self.quick_event(unit);
            *finished = !matches!(self.mode, KeyMode::Quick(_));
        }
        true
    }

    /// Give an open popup the Escape that dismisses it, leaving the
    /// event for egui to close it when drawing. A second tap in this
    /// pass can already go to the mode or the panes underneath.
    fn popup_or_mode(&mut self, unit: &KeyUnit<'_>, dismissed_popup: &mut bool) -> bool {
        let egui::Event::Key {
            key: Key::Escape,
            pressed,
            repeat,
            ..
        } = unit.event
        else {
            return self.mode_event(unit);
        };
        if !pressed {
            self.dismissed_escape = false;
            return self.mode_event(unit);
        }
        if *repeat && self.dismissed_escape {
            return true;
        }
        if !*dismissed_popup && egui::Popup::is_any_open(&self.ctx) {
            *dismissed_popup = true;
            self.dismissed_escape = true;
        } else {
            self.dismissed_escape = self.mode_event(unit);
        }
        self.dismissed_escape
    }

    /// Gives `unit` to the key router: a shortcut (only the toggle's while
    /// Witty mode is off, see [`super::bindings::key_bindings`]), else the keyboard's
    /// terminal.
    fn route_key(&mut self, unit: &KeyUnit<'_>, routed: &mut Vec<Routed>) {
        let (bindings, profiles) = super::bindings::key_bindings(
            self.witty_mode,
            &self.bindings,
            &self.toggle_only,
            &self.profiles.bindings,
        );
        self.keys
            .route(unit, &mut self.key_tags, bindings, profiles, routed);
    }

    /// Lends out the frame's events (filled by [`Self::handle_keys`]) to a
    /// pass that also needs `&mut self`; moving the buffer allocates nothing.
    /// [`Self::put_back_events`] returns them.
    pub(super) fn take_events(&mut self) -> Vec<egui::Event> {
        std::mem::take(&mut self.events)
    }

    /// Returns the events [`Self::take_events`] lent out, for the frame's
    /// later readers and the buffer's reuse next frame.
    pub(super) fn put_back_events(&mut self, events: Vec<egui::Event>) {
        self.events = events;
    }

    /// Matches the key tap's new records to the frame's events (ADR-0033),
    /// then pairs the events into units ([`pair_keys`]): each event goes
    /// through the tagger once, here, before a dialog, the Overview, the
    /// search bar, select mode, menu mode, the input method or resize mode
    /// sees it, so a keypad press any of them takes still consumes its
    /// record. `tags[i]` is `events[i]`'s tag; a unit carries its press's
    /// or release's tag, and a bare `Text`'s Keypad `*` record ([`tag_bare_texts`]).
    ///
    /// What it drains while the window lacks the keyboard, and in the first
    /// frame after a pass that lacked it, is dropped: the tap keeps its queue
    /// across a focus change, and such a record may be from before it. (A
    /// keypad press in that first frame goes as its main-row twin.)
    pub(super) fn tag_keys(&mut self) {
        let focused = super::window_has_focus(&self.ctx);
        let tap = self.raise.key_tap(self.other_key_tap.as_mut());
        self.key_tags.begin_frame(tap);
        if std::mem::replace(&mut self.window_focus_lost, !focused) || !focused {
            self.key_tags.forget();
        }
        self.tags.clear();
        for ev in &self.events {
            self.tags.push(self.key_tags.tag(ev));
        }
        pair_keys(&self.events, &self.tags, &mut self.units);
        tag_bare_texts(&self.events, &mut self.units, &mut self.key_tags);
    }

    /// The window lacks the keyboard: no press can claim a keypad record
    /// now, and what the tagger drains next may be from before the change
    /// ([`Self::tag_keys`] drops it).
    pub(super) fn lose_window_focus(&mut self) {
        self.stop_broadcast();
        self.key_tags.forget();
        self.window_focus_lost = true;
        self.media.lose_focus();
        self.drop_link_hover();
    }

    /// Gives `unit` to the keyboard mode first: `true` when the mode took it
    /// and nothing else sees it. The open search bar and select mode take
    /// every unit (the bar after the input method, which types into it); the
    /// press that closed the bar or left select mode (its chord, say) types
    /// nothing, since its text is in its unit. Otherwise menu mode sees the
    /// unit (its keys while on, but for a Ctrl or Alt key, which leaves and
    /// goes on; the Alt tap and the menu chords that enter it while off).
    fn mode_event(&mut self, unit: &KeyUnit<'_>) -> bool {
        match self.mode {
            KeyMode::Search(_) => self.ime_event(unit) || self.search_event(unit),
            KeyMode::Select(_) => self.select_event(unit),
            KeyMode::Quick(_) => true, // Already consumed by hint_keys.
            KeyMode::Normal | KeyMode::Menu(..) | KeyMode::Resize(_) => self.menu_mode_event(unit),
        }
    }

    /// The app turns egui's clipboard shortcuts off (so Ctrl+C/V/X reach the
    /// shell); a dialog's text field still gets them through these requests.
    /// None while the settings dialog records a shortcut: the press is the
    /// recording's, and it reads this window's events, not egui's input,
    /// so the recorder's taking the press cannot stop it.
    fn forward_clipboard_keys_to_dialog(&self) {
        if matches!(self.dialog.as_ref(), Some(Dialog::Settings(d)) if d.is_recording()) {
            return;
        }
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
        if event.kind != KeyKind::Release && event.key == KeyCode::Named(KeyName::Escape) {
            self.activity_outputs.note_pane_escape();
        }
        let Some(term) = self.key_target() else {
            return;
        };
        if event.kind != KeyKind::Release && !is_modifier(&event) {
            self.start_typing(term);
        }
        if self.broadcast.is_some() {
            self.send_broadcast(term, witty_protocol::BroadcastInput::Key(event));
        } else {
            self.send(ClientMsg::Key { term, event });
        }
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
                if self.broadcast.is_some() {
                    self.send_broadcast(term, witty_protocol::BroadcastInput::Text(text));
                } else {
                    self.send(ClientMsg::Text { term, text });
                }
            }
            Err(e) => self.show_notice(format!("Not typed: {e}")),
        }
    }

    /// Typing returns a scrolled-back terminal to the live screen and drops
    /// the selection.
    fn start_typing(&mut self, term: TerminalId) {
        self.forget_shell();
        self.scroll_to_live(term);
        self.selection.clear();
    }

    /// Typing into the Overview's preview of `term` does what typing in its
    /// pane does ([`Self::start_typing`]) to the window's own view of it: a
    /// scrolled-back view returns to the live screen and a selection in it
    /// goes. A selection in another terminal stays (the keys are not its
    /// pane's).
    pub(super) fn start_typing_in_preview(&mut self, term: TerminalId) {
        self.scroll_to_live(term);
        if self.selection.current().is_some_and(|s| s.term == term) {
            self.selection.clear();
        }
    }

    /// Returns `term` to the live screen if the window's view of it is
    /// scrolled back. Only a terminal of this window's workspace: another
    /// window's is not this window's to scroll (the server refuses it), and
    /// a copy left from before it left the workspace is stale.
    pub(super) fn scroll_to_live(&mut self, term: TerminalId) {
        if Self::own_screen(&self.mirror, term).is_some_and(|v| v.viewport_offset > 0) {
            self.scroll(term, None);
        }
    }

    /// Goes to the next tab (`forward`) or the previous one, wrapping round;
    /// nothing with fewer than two tabs.
    pub(super) fn cycle_tab(&mut self, forward: bool) {
        let Some(ws) = self.mirror.workspace() else {
            return;
        };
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
        let Some(tab) = ws.tabs.get(next).map(|t| t.id) else {
            return;
        };
        self.run(Command::SelectTab(tab));
    }

    /// Scrolls `term` one page (its grid's rows) up or down.
    pub(super) fn scroll_page(&mut self, term: TerminalId, up: bool) {
        let rows = self
            .mirror
            .term(term)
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

#[cfg(test)]
mod tests {
    use super::super::shortcuts::Shortcut;
    use super::*;
    use witty_config::WindowMode;
    use witty_protocol::{AttachTo, SessionId, SessionView, SplitDir, WorkspaceView};

    use super::super::empty_window::EmptyWindow;
    use super::super::test_support::{split, tabs, term, term_view, with_scratch};
    use crate::command::ONLY_ONE_TAB;
    use crate::key_mode::{InputOwner, KeyMode, Over};
    use crate::selection::Selection;
    use witty_protocol::OverviewRequest;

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
            app.mirror.focus(term(1));
            app
        };
        let mut none_closed = no_workspace();
        none_closed.mirror.set_closed(vec![closed(5)]);
        let mut scratch = showing(with_scratch(
            split(SplitDir::Right, term(1), term(2)),
            term(99),
        ));
        scratch.scratch.has_keyboard = true;
        let mut single = showing(tabs(&[(1, 1), (2, 2)], 0));
        single.settings.get_mut().workspaces.window_mode = WindowMode::Single;
        let mut with_closed = showing(tabs(&[(1, 1)], 0));
        with_closed.mirror.set_closed(vec![closed(5)]);
        let mut selection = showing(tabs(&[(1, 1)], 0));
        selection.selection.set(Some(Selection::new(
            term(1),
            witty_protocol::Pos::default(),
        )));
        vec![
            ("none", no_workspace()),
            ("none+closed", none_closed),
            ("one", showing(tabs(&[(1, 1)], 0))),
            ("two", showing(tabs(&[(1, 1), (2, 2)], 0))),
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
            Shortcut::Notice(ONLY_ONE_TAB) => "Notice(ONLY_ONE_TAB)".to_owned(),
            Shortcut::Notice(text) => format!("Notice({})", text.replace(' ', "_")),
            Shortcut::Nothing => "-".to_owned(),
        };
        text.replace(' ', "")
            .replace("TerminalId(", "t(")
            .replace("SessionId(", "s(")
            .replace("WorkspaceId(", "w(")
            .replace("TabId(", "tab(")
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
    /// selection. `-` is nothing. The `#` lines say why a row differs from
    /// the table pinned before the command table.
    const OUTCOMES: &str = r"
action                 none                   none+closed            one                            two                            split                          scratch                         single                         closed                         selection
file_browser           -                      -                      FileBrowser(Some(t(1)))            FileBrowser(Some(t(1)))            FileBrowser(Some(t(1)))            FileBrowser(Some(t(99)))            FileBrowser(Some(t(1)))            FileBrowser(Some(t(1)))            FileBrowser(Some(t(1)))
open_git               -                      -                      OpenGit(Some(t(1)))            OpenGit(Some(t(1)))            OpenGit(Some(t(1)))            OpenGit(Some(t(99)))            OpenGit(Some(t(1)))            OpenGit(Some(t(1)))            OpenGit(Some(t(1)))
new_tab                NewTab                 NewTab                 NewTab                         NewTab                         NewTab                         NewTab                          NewTab                         NewTab                         NewTab
# In single window mode, NewWindow starts a workspace in this window.
new_window             NewWindow              NewWindow              NewWindow                      NewWindow                      NewWindow                      NewWindow                       NewWindow                      NewWindow                      NewWindow
close_pane             -                      -                      CloseTerminal(t(1))            CloseTerminal(t(1))            CloseTerminal(t(1))            CloseTerminal(t(99))            CloseTerminal(t(1))            CloseTerminal(t(1))            CloseTerminal(t(1))
split_right            -                      -                      Split(t(1),Right)              Split(t(1),Right)              Split(t(1),Right)              Split(t(1),Right)               Split(t(1),Right)              Split(t(1),Right)              Split(t(1),Right)
split_down             -                      -                      Split(t(1),Down)               Split(t(1),Down)               Split(t(1),Down)               Split(t(1),Down)                Split(t(1),Down)               Split(t(1),Down)               Split(t(1),Down)
# FocusPane and SwapPanes require a neighbor in the requested direction.
focus_left - - - - - - - - -
focus_right - - - - FocusPane(t(2)) - - - -
focus_up - - - - - - - - -
focus_down - - - - - - - - -
# CycleTab requires at least two tabs.
next_tab               -                      -                      -                              CycleTab{forward:true}         -                              -                               CycleTab{forward:true}         -                              -
prev_tab               -                      -                      -                              CycleTab{forward:false}        -                              -                               CycleTab{forward:false}        -                              -
# Last row: with no selection, nothing (copy did nothing).
copy                   -                      -                      -                              -                              -                              -                               -                              -                              Copy
paste                  -                      -                      Paste(t(1))                    Paste(t(1))                    Paste(t(1))                    Paste(t(99))                    Paste(t(1))                    Paste(t(1))                    Paste(t(1))
paste_raw              -                      -                      PasteRaw(t(1))                 PasteRaw(t(1))                 PasteRaw(t(1))                 PasteRaw(t(99))                 PasteRaw(t(1))                 PasteRaw(t(1))                 PasteRaw(t(1))
# ScrollPage targets the terminal with the keyboard. Without one it does nothing.
scroll_page_up         -                      -                      ScrollPage{term:t(1),up:true}  ScrollPage{term:t(1),up:true}  ScrollPage{term:t(1),up:true}  ScrollPage{term:t(99),up:true}  ScrollPage{term:t(1),up:true}  ScrollPage{term:t(1),up:true}  ScrollPage{term:t(1),up:true}
scroll_page_down       -                      -                      ScrollPage{term:t(1),up:false} ScrollPage{term:t(1),up:false} ScrollPage{term:t(1),up:false} ScrollPage{term:t(99),up:false} ScrollPage{term:t(1),up:false} ScrollPage{term:t(1),up:false} ScrollPage{term:t(1),up:false}
font_bigger            FontBigger             FontBigger             FontBigger                     FontBigger                     FontBigger                     FontBigger                      FontBigger                     FontBigger                     FontBigger
font_smaller           FontSmaller            FontSmaller            FontSmaller                    FontSmaller                    FontSmaller                    FontSmaller                     FontSmaller                    FontSmaller                    FontSmaller
font_reset             FontReset              FontReset              FontReset                      FontReset                      FontReset                      FontReset                       FontReset                      FontReset                      FontReset
# #377: the nine commands that had no action: each runs its command, unbound by default.
save_font_size         SaveFontSize           SaveFontSize           SaveFontSize                   SaveFontSize                   SaveFontSize                   SaveFontSize                    SaveFontSize                   SaveFontSize                   SaveFontSize
select_all             -                      -                      SelectAll(t(1))                SelectAll(t(1))                SelectAll(t(1))                SelectAll(t(99))                SelectAll(t(1))                SelectAll(t(1))                SelectAll(t(1))
command_palette        OpenPalette            OpenPalette            OpenPalette                    OpenPalette                    OpenPalette                    OpenPalette                     OpenPalette                    OpenPalette                    OpenPalette
open_settings          OpenSettings           OpenSettings           OpenSettings                   OpenSettings                   OpenSettings                   OpenSettings                    OpenSettings                   OpenSettings                   OpenSettings
# #130: with no workspace, nothing is sent (the server dropped it).
toggle_scratch         -                      -                      ToggleScratch                  ToggleScratch                  ToggleScratch                  ToggleScratch                   ToggleScratch                  ToggleScratch                  ToggleScratch
# Last row: with no scratch terminal, nothing (promote_scratch did nothing).
promote_scratch        -                      -                      -                              -                              -                              PromoteScratch                  -                              -                              -
# Promote Pane row: with the scratch terminal holding the keyboard, nothing (promote_pane refused t(99)).
# A pane alone in its tab: nothing (promote_pane refused it); the one predicate, not a listed row.
broadcast_input - - - - BroadcastInput - - - -
stack_with - - - - StackWith(t(1)) - - - -
float_pane - - - - ArrangePane(t(1),Float) - - - -
pin_pane - - - - - - - - -
dock_pane - - - - - - - - -
zoom_pane           -                      -                      -                              -                              ZoomPane(t(1))              -                               -                              -                              -
swap_left - - - - - - - - -
swap_right - - - - SwapPanes(tab(0),t(1),t(2)) - - - -
swap_up - - - - - - - - -
swap_down - - - - - - - - -
promote_pane           -                      -                      -                              -                              PromotePane(t(1))              -                               -                              -                              -
# Only-tab row: `refusal` shows the notice the executor showed.
move_tab_to_new_window -                      -                      Notice(ONLY_ONE_TAB)           MoveTabToNewWindow(tab(1))     Notice(ONLY_ONE_TAB)           Notice(ONLY_ONE_TAB)            -                              Notice(ONLY_ONE_TAB)           Notice(ONLY_ONE_TAB)
close_window           CloseWindow            CloseWindow            CloseWindow                    CloseWindow                    CloseWindow                    CloseWindow                     CloseWindow                    CloseWindow                    CloseWindow
quit_all               QuitAll                QuitAll                QuitAll                        QuitAll                        QuitAll                        QuitAll                         QuitAll                        QuitAll                        QuitAll
# #130: with no workspace (no focused pane), nothing (the mode and the nudge did nothing).
resize_mode            -                      -                      ResizeMode                     ResizeMode                     ResizeMode                     ResizeMode                      ResizeMode                     ResizeMode                     ResizeMode
resize_left            -                      -                      Resize(Left)                   Resize(Left)                   Resize(Left)                   Resize(Left)                    Resize(Left)                   Resize(Left)                   Resize(Left)
resize_right           -                      -                      Resize(Right)                  Resize(Right)                  Resize(Right)                  Resize(Right)                   Resize(Right)                  Resize(Right)                  Resize(Right)
resize_up              -                      -                      Resize(Up)                     Resize(Up)                     Resize(Up)                     Resize(Up)                      Resize(Up)                     Resize(Up)                     Resize(Up)
resize_down            -                      -                      Resize(Down)                   Resize(Down)                   Resize(Down)                   Resize(Down)                    Resize(Down)                   Resize(Down)                   Resize(Down)
# ToggleMenuMode works even without a workspace.
menu_mode              ToggleMenuMode         ToggleMenuMode         ToggleMenuMode                 ToggleMenuMode                 ToggleMenuMode                 ToggleMenuMode                  ToggleMenuMode                 ToggleMenuMode                 ToggleMenuMode
# #380: a tab command names its tab by id (tab(n)); `split` and `scratch` show tab 0.
close_tab              -                      -                      CloseTab(tab(1))               CloseTab(tab(1))               CloseTab(tab(0))               CloseTab(tab(0))                CloseTab(tab(1))               CloseTab(tab(1))               CloseTab(tab(1))
close_other_tabs       -                      -                      -                              CloseOtherTabs(tab(1))         -                              -                               CloseOtherTabs(tab(1))         -                              -
rename_tab             -                      -                      RenameTab(tab(1))              RenameTab(tab(1))              RenameTab(tab(0))              RenameTab(tab(0))               RenameTab(tab(1))              RenameTab(tab(1))              RenameTab(tab(1))
reopen_closed          -                      ReopenClosed(s(5))     -                              -                              -                              -                               -                              ReopenClosed(s(5))             -
go_to_tab_1            -                      -                      SelectTab(tab(1))              SelectTab(tab(1))              SelectTab(tab(0))              SelectTab(tab(0))               SelectTab(tab(1))              SelectTab(tab(1))              SelectTab(tab(1))
go_to_tab_2            -                      -                      -                              SelectTab(tab(2))              -                              -                               SelectTab(tab(2))              -                              -
go_to_tab_3            -                      -                      -                              -                              -                              -                               -                              -                              -
go_to_tab_4            -                      -                      -                              -                              -                              -                               -                              -                              -
go_to_tab_5            -                      -                      -                              -                              -                              -                               -                              -                              -
go_to_tab_6            -                      -                      -                              -                              -                              -                               -                              -                              -
go_to_tab_7            -                      -                      -                              -                              -                              -                               -                              -                              -
go_to_tab_8            -                      -                      -                              -                              -                              -                               -                              -                              -
go_to_last_tab         -                      -                      SelectTab(tab(1))              SelectTab(tab(2))              SelectTab(tab(0))              SelectTab(tab(0))               SelectTab(tab(2))              SelectTab(tab(1))              SelectTab(tab(1))
move_tab_left          -                      -                      -                              -                              -                              -                               -                              -                              -
move_tab_right         -                      -                      -                              MoveTab{tab:tab(1),to:1}       -                              -                               MoveTab{tab:tab(1),to:1}       -                              -
tab_style_wrap         SetTabStyle(Wrap)      SetTabStyle(Wrap)      SetTabStyle(Wrap)              SetTabStyle(Wrap)              SetTabStyle(Wrap)              SetTabStyle(Wrap)               SetTabStyle(Wrap)              SetTabStyle(Wrap)              SetTabStyle(Wrap)
tab_style_scroll       SetTabStyle(Scroll)    SetTabStyle(Scroll)    SetTabStyle(Scroll)            SetTabStyle(Scroll)            SetTabStyle(Scroll)            SetTabStyle(Scroll)             SetTabStyle(Scroll)            SetTabStyle(Scroll)            SetTabStyle(Scroll)
tab_position_top       SetTabPosition(Top)    SetTabPosition(Top)    SetTabPosition(Top)            SetTabPosition(Top)            SetTabPosition(Top)            SetTabPosition(Top)             SetTabPosition(Top)            SetTabPosition(Top)            SetTabPosition(Top)
tab_position_bottom    SetTabPosition(Bottom) SetTabPosition(Bottom) SetTabPosition(Bottom)         SetTabPosition(Bottom)         SetTabPosition(Bottom)         SetTabPosition(Bottom)          SetTabPosition(Bottom)         SetTabPosition(Bottom)         SetTabPosition(Bottom)
new_workspace          NewWorkspace           NewWorkspace           NewWorkspace                   NewWorkspace                   NewWorkspace                   NewWorkspace                    NewWorkspace                   NewWorkspace                   NewWorkspace
workspace_manager      WorkspaceManager       WorkspaceManager       WorkspaceManager               WorkspaceManager               WorkspaceManager               WorkspaceManager                WorkspaceManager               WorkspaceManager               WorkspaceManager
agent_messages         AgentMessages          AgentMessages          AgentMessages                  AgentMessages                  AgentMessages                  AgentMessages                   AgentMessages                  AgentMessages                  AgentMessages
# #130, last row: with no workspace, nothing (the executor did nothing).
save_layout - - SaveLayout SaveLayout SaveLayout SaveLayout SaveLayout SaveLayout SaveLayout
open_layout - - OpenLayout OpenLayout OpenLayout OpenLayout OpenLayout OpenLayout OpenLayout
rename_workspace       -                      -                      RenameWorkspace                RenameWorkspace                RenameWorkspace                RenameWorkspace                 RenameWorkspace                RenameWorkspace                RenameWorkspace
end_workspace          -                      -                      EndWorkspace(w(0))             EndWorkspace(w(0))             EndWorkspace(w(0))             EndWorkspace(w(0))              EndWorkspace(w(0))             EndWorkspace(w(0))             EndWorkspace(w(0))
toggle_activity_panel  -                      -                      ToggleActivityPanel(t(1))      ToggleActivityPanel(t(1))      ToggleActivityPanel(t(1))      ToggleActivityPanel(t(1))       ToggleActivityPanel(t(1))      ToggleActivityPanel(t(1))      ToggleActivityPanel(t(1))
open_overview          OpenOverview           OpenOverview           OpenOverview                   OpenOverview                   OpenOverview                   OpenOverview                    OpenOverview                   OpenOverview                   OpenOverview
find                   -                      -                      Find(t(1))                     Find(t(1))                     Find(t(1))                     Find(t(99))                     Find(t(1))                     Find(t(1))                     Find(t(1))
select_mode            -                      -                      SelectMode(t(1))               SelectMode(t(1))               SelectMode(t(1))               SelectMode(t(99))               SelectMode(t(1))               SelectMode(t(1))               SelectMode(t(1))
quick_select            -                      -                      QuickSelect(t(1))               QuickSelect(t(1))               QuickSelect(t(1))               QuickSelect(t(99))               QuickSelect(t(1))               QuickSelect(t(1))               QuickSelect(t(1))
previous_prompt            -                      -                      PreviousPrompt(t(1))               PreviousPrompt(t(1))               PreviousPrompt(t(1))               PreviousPrompt(t(99))               PreviousPrompt(t(1))               PreviousPrompt(t(1))               PreviousPrompt(t(1))
next_prompt            -                      -                      NextPrompt(t(1))               NextPrompt(t(1))               NextPrompt(t(1))               NextPrompt(t(99))               NextPrompt(t(1))               NextPrompt(t(1))               NextPrompt(t(1))
previous_failed_command            -                      -                      PreviousFailedCommand(t(1))               PreviousFailedCommand(t(1))               PreviousFailedCommand(t(1))               PreviousFailedCommand(t(99))               PreviousFailedCommand(t(1))               PreviousFailedCommand(t(1))               PreviousFailedCommand(t(1))
scroll_command_to_top            -                      -                      ScrollCommandToTop(t(1))               ScrollCommandToTop(t(1))               ScrollCommandToTop(t(1))               ScrollCommandToTop(t(99))               ScrollCommandToTop(t(1))               ScrollCommandToTop(t(1))               ScrollCommandToTop(t(1))
select_command_output            -                      -                      SelectCommandOutput(t(1))               SelectCommandOutput(t(1))               SelectCommandOutput(t(1))               SelectCommandOutput(t(99))               SelectCommandOutput(t(1))               SelectCommandOutput(t(1))               SelectCommandOutput(t(1))
copy_last_output            -                      -                      CopyLastOutput(t(1))               CopyLastOutput(t(1))               CopyLastOutput(t(1))               CopyLastOutput(t(99))               CopyLastOutput(t(1))               CopyLastOutput(t(1))               CopyLastOutput(t(1))
show_shortcuts         ShowShortcuts          ShowShortcuts          ShowShortcuts                  ShowShortcuts                  ShowShortcuts                  ShowShortcuts                   ShowShortcuts                  ShowShortcuts                  ShowShortcuts
open_user_guides       OpenUserGuides         OpenUserGuides         OpenUserGuides                 OpenUserGuides                 OpenUserGuides                 OpenUserGuides                  OpenUserGuides                 OpenUserGuides                 OpenUserGuides
toggle_witty_mode      ToggleWittyMode        ToggleWittyMode        ToggleWittyMode                ToggleWittyMode                ToggleWittyMode                ToggleWittyMode                 ToggleWittyMode                ToggleWittyMode                ToggleWittyMode
show_tab_markers       ShowTabMarkers         ShowTabMarkers         ShowTabMarkers                 ShowTabMarkers                 ShowTabMarkers                 ShowTabMarkers                  ShowTabMarkers                 ShowTabMarkers                 ShowTabMarkers
show_about             ShowAbout              ShowAbout              ShowAbout                      ShowAbout                      ShowAbout                      ShowAbout                       ShowAbout                      ShowAbout                      ShowAbout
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
    fn new_window_s_chord_in_single_window_mode_starts_a_workspace_here() {
        // The scratch terminal holds the keyboard, so the folder tells the
        // two paths apart: starting a workspace takes the focused pane's,
        // opening a window the keyboard's.
        let app = || {
            let mut app = ClientApp::for_test();
            app.settings.get_mut().workspaces.window_mode = WindowMode::Single;
            app.show(with_scratch(
                split(SplitDir::Right, term(1), term(2)),
                term(99),
            ));
            app.mirror.focus(term(1));
            app.scratch.has_keyboard = true;
            app
        };
        let mut chord = app();
        chord.run_action(Action::NewWindow);
        let mut started = app();
        started.start_new_workspace(None);
        let sent = chord.take_sent();
        assert_ne!(sent, []);
        assert_eq!(sent, started.take_sent());
    }

    /// A mouse selection in terminal 1.
    fn a_selection() -> Selection {
        Selection::new(term(1), witty_protocol::Pos::default())
    }

    #[test]
    fn entering_a_mode_ends_the_others() {
        let mut app = ClientApp::keyboard_on_1();
        app.toggle_menu_mode();
        app.toggle_resize_mode();
        assert!(
            matches!(app.mode, KeyMode::Resize(_)),
            "Resize Panes ends menu mode"
        );
        app.open_search(term(1));
        assert!(
            matches!(app.mode, KeyMode::Search(_)),
            "Find ends resize mode"
        );
        app.toggle_resize_mode();
        assert!(
            matches!(app.mode, KeyMode::Resize(_)),
            "Resize Panes closes the search bar"
        );
        app.enter_select_mode(term(1));
        // Select mode's own selection (Shift extended it).
        app.selection.set(Some(a_selection()));
        app.toggle_resize_mode();
        assert!(matches!(app.mode, KeyMode::Resize(_)), "and select mode");
        assert!(
            app.selection.current().is_none(),
            "leaving select mode drops its selection"
        );

        // With select mode off, a mouse selection stays (the bar's Copy chord
        // copies it).
        app.open_search(term(1));
        app.selection.set(Some(a_selection()));
        app.toggle_resize_mode();
        assert!(app.selection.is_some());
    }

    #[test]
    fn find_on_the_bar_s_own_terminal_keeps_the_bar() {
        // What the search slot did before the bar became the keyboard mode
        // (Find from a menu while the bar is open on that terminal).
        let mut app = ClientApp::keyboard_on_1();
        app.open_search(term(1));
        app.frame(Vec::new());
        app.frame(vec![egui::Event::Text("ab".to_owned())]);
        app.open_search(term(1));
        assert_eq!(
            app.mode.search().map(crate::search::SearchBar::query),
            Some("ab")
        );
        // On another terminal: a new bar.
        app.open_search(term(2));
        assert_eq!(
            app.mode.search().map(|b| (b.term, b.query())),
            Some((term(2), ""))
        );
    }

    #[test]
    fn under_the_overview_menu_mode_takes_the_keys_first() {
        use crate::menus::mode::MenuBarMode;
        let mut app = ClientApp::keyboard_on_1();
        app.open_overview(OverviewRequest::Show);
        app.toggle_menu_mode();
        // Menu mode owns the input over the Overview: it sees each event
        // before the overlay.
        assert_eq!(app.input_owner(), InputOwner::Menu(Over::Overview));
        let mut e = crate::test_events::tap(Key::E);
        e.insert(1, egui::Event::Text("e".to_owned()));
        app.frame(e);
        assert_eq!(
            app.mode.menu().map(|m| &m.mode),
            Some(&MenuBarMode::Open(vec![1])),
            "the letter opened Edit"
        );
        // Escape backs out of the menu, then leaves menu mode: the overlay
        // sees neither.
        app.frame(crate::test_events::tap(Key::Escape));
        app.frame(crate::test_events::tap(Key::Escape));
        assert!(app.mode.menu().is_none(), "menu mode left");
        assert!(app.overview.is_some(), "the overlay saw no Escape");
        // With menu mode off, Escape is the overlay's.
        app.frame(crate::test_events::tap(Key::Escape));
        assert!(app.overview.is_none(), "Escape closes the overlay");
    }

    #[test]
    fn menu_mode_over_the_overview_is_asked_per_key() {
        use crate::test_events::{press, press_with, release, tap, text};
        use egui::Modifiers;
        let alt_tap = || {
            vec![
                crate::test_events::key_event(Key::AltLeft, true, false, Modifiers::NONE),
                release(Key::AltLeft, Modifiers::ALT),
            ]
        };
        let overview = || {
            let mut app = ClientApp::keyboard_on_1();
            app.open_overview(OverviewRequest::Show);
            app
        };
        // The overlay's search text: what it typed.
        let query = |app: &ClientApp| app.overview.as_ref().map(|ov| ov.list_options().query);

        // An Alt tap then Escape: menu mode is entered and left; the overlay
        // saw no Escape.
        let mut app = overview();
        app.frame([alt_tap(), tap(Key::Escape)].concat());
        assert!(app.mode.menu().is_none(), "menu mode left");
        assert!(app.overview.is_some(), "the overlay saw no Escape");
        // One frame holding an Alt tap, Escape, Escape: menu mode is
        // entered, left, then the overlay closes.
        let mut app = overview();
        app.frame([alt_tap(), tap(Key::Escape), tap(Key::Escape)].concat());
        assert!(app.mode.menu().is_none(), "menu mode left");
        assert!(
            app.overview.is_none(),
            "the second Escape closes the overlay"
        );

        // With the default chords, Ctrl+F is the Overview's own (it goes to
        // the search box) while Ctrl+E and Alt+E open Edit; the overlay's
        // search box sees neither the press nor its text.
        let mut app = overview();
        app.frame(vec![
            press_with(Key::F, Modifiers::CTRL),
            release(Key::F, Modifiers::CTRL),
        ]);
        assert!(app.mode.menu().is_none(), "Ctrl+F opened no menu");
        app.frame(vec![press(Key::B), text("b")]);
        assert_eq!(query(&app).as_deref(), Some("b"), "the search box types");
        for chord in [Modifiers::ALT, Modifiers::CTRL] {
            app.frame(vec![
                press_with(Key::E, chord),
                text("e"),
                release(Key::E, chord),
            ]);
            assert_eq!(
                app.mode.menu().map(|m| &m.mode),
                Some(&crate::menus::mode::MenuBarMode::Open(vec![1])),
                "{chord:?}+E opened Edit"
            );
            assert_eq!(query(&app).as_deref(), Some("b"), "the overlay saw neither");
            app.frame(tap(Key::Escape));
            app.frame(tap(Key::Escape));
            assert!(app.mode.menu().is_none());
        }
        // Ctrl+F with a menu open, the keyboard in the list: menu mode ends
        // and the overlay has it.
        app.frame(vec![press(Key::ArrowDown)]);
        app.frame(vec![press(Key::C), text("c")]);
        assert_eq!(query(&app).as_deref(), Some("b"), "the list has the keys");
        app.frame(vec![
            press_with(Key::E, Modifiers::ALT),
            release(Key::E, Modifiers::ALT),
        ]);
        assert!(app.mode.menu().is_some(), "Alt+E opened Edit");
        app.frame(vec![press_with(Key::F, Modifiers::CTRL)]);
        assert!(app.mode.menu().is_none(), "Ctrl+F left menu mode");
        app.frame(vec![press(Key::C), text("c")]);
        assert_eq!(query(&app).as_deref(), Some("bc"), "back in the search box");

        // A menu letter that opens a dialog mid-frame (Help ▸ About): the
        // frame's later keys reach neither the overlay nor menu mode.
        let mut app = overview();
        app.frame(vec![press_with(Key::F, Modifiers::CTRL)]);
        app.frame(
            [
                alt_tap(),
                vec![press(Key::H), text("h"), press(Key::A), text("a")],
                vec![press(Key::X), text("x")],
                alt_tap(),
            ]
            .concat(),
        );
        assert!(
            matches!(app.dialog.as_ref(), Some(super::super::Dialog::About)),
            "Help ▸ About opened"
        );
        assert!(
            app.mode.menu().is_none(),
            "the later Alt tap entered nothing"
        );
        assert_eq!(
            query(&app).as_deref(),
            Some(""),
            "the overlay typed nothing"
        );

        // With an egui popup open, Escape is skipped, as today: the Alt tap
        // before it enters menu mode, which the Escape does not leave.
        let mut app = overview();
        egui::Popup::open_id(&app.ctx, egui::Id::unique("test-popup"));
        assert!(egui::Popup::is_any_open(&app.ctx));
        app.frame([alt_tap(), vec![press(Key::Escape)]].concat());
        assert!(app.mode.menu().is_some(), "the Escape was skipped");
        assert!(app.overview.is_some());
    }

    /// The request id of the first search in `sent`.
    fn first_search(sent: &[ClientMsg]) -> u32 {
        sent.iter()
            .find_map(|m| match m {
                ClientMsg::Search { request, .. } => Some(*request),
                _ => None,
            })
            .unwrap_or_else(|| panic!("a search in {sent:?}"))
    }

    #[test]
    fn a_bar_opened_on_another_terminal_carries_on_the_request_ids() {
        // Find on terminal 1, then on terminal 2 while the first bar is still
        // open (Find from a menu), then on terminal 1 again: each bar's first
        // search id is above the last bar's.
        let mut app = ClientApp::keyboard_on_1();
        let mut ids = Vec::new();
        for (n, typed) in [(1, "a"), (2, "b"), (1, "c")] {
            app.mirror.focus(term(n));
            app.open_search(term(n));
            app.frame(Vec::new());
            app.take_sent();
            app.frame(vec![egui::Event::Text(typed.to_owned())]);
            ids.push(first_search(&app.take_sent()));
        }
        assert!(ids[0] < ids[1] && ids[1] < ids[2], "{ids:?}");
    }

    /// Turns one input owner on.
    type TurnOn = fn(&mut ClientApp);

    #[test]
    fn a_release_owed_to_a_terminal_reaches_it_under_a_mode_but_not_a_dialog_or_the_overview() {
        // A mode lets the release of a press the terminal got through first;
        // a dialog or the Overview forgets it.
        let owners: [(&str, TurnOn, bool); 6] = [
            ("menu mode", ClientApp::toggle_menu_mode, true),
            ("resize mode", ClientApp::toggle_resize_mode, true),
            ("search bar", |a| a.open_search(term(1)), true),
            ("select mode", |a| a.enter_select_mode(term(1)), true),
            (
                "dialog",
                |a| assert!(a.open_dialog(super::super::Dialog::About)),
                false,
            ),
            (
                "Overview",
                |a| a.open_overview(OverviewRequest::Show),
                false,
            ),
        ];
        for (why, turn_on, reaches) in owners {
            let mut app = ClientApp::keyboard_on_1();
            app.frame(vec![
                crate::test_events::key_event(Key::A, true, false, egui::Modifiers::NONE),
                egui::Event::Text("a".to_owned()),
            ]);
            let pressed = app.take_sent();
            assert!(
                pressed.iter().any(|m| matches!(
                    m,
                    ClientMsg::Key { term: t, event } if *t == term(1) && event.kind == KeyKind::Press
                )),
                "{why}: {pressed:?}"
            );
            turn_on(&mut app);
            app.frame(vec![crate::test_events::key_event(
                Key::A,
                false,
                false,
                egui::Modifiers::NONE,
            )]);
            let released = app.take_sent().iter().any(|m| {
                matches!(
                    m,
                    ClientMsg::Key { term: t, event } if *t == term(1) && event.kind == KeyKind::Release
                )
            });
            assert_eq!(released, reaches, "{why}");
        }
    }

    // The order's table and the cases it cannot hold (menu mode over the
    // Overview, owners that change in a frame); split, the order would be
    // pinned in pieces.
    #[allow(clippy::too_many_lines)]
    #[test]
    fn the_higher_owner_wins() {
        // Highest first. The preedit is the lowest: it is turned on first,
        // while the input method may run.
        let owners: [(&str, TurnOn, InputOwner); 7] = [
            (
                "dialog",
                |a| assert!(a.open_dialog(super::super::Dialog::About)),
                InputOwner::Dialog,
            ),
            (
                "menu mode",
                ClientApp::toggle_menu_mode,
                InputOwner::Menu(Over::Panes),
            ),
            (
                "Overview",
                |a| a.open_overview(OverviewRequest::Show),
                InputOwner::Overview,
            ),
            (
                "resize mode",
                ClientApp::toggle_resize_mode,
                InputOwner::Mode,
            ),
            ("search bar", |a| a.open_search(term(1)), InputOwner::Mode),
            (
                "select mode",
                |a| a.enter_select_mode(term(1)),
                InputOwner::Mode,
            ),
            (
                "preedit",
                |a| {
                    a.frame(vec![crate::test_events::preedit("ni")]);
                    assert!(a.ime.showing());
                },
                InputOwner::Ime(term(1)),
            ),
        ];
        assert_eq!(
            ClientApp::keyboard_on_1().input_owner(),
            InputOwner::Terminal(term(1))
        );
        for (i, (high, on_high, want)) in owners.iter().enumerate() {
            let mut app = ClientApp::keyboard_on_1();
            on_high(&mut app);
            assert_eq!(app.input_owner(), *want, "{high} alone");
            for (low, on_low, _) in &owners[i + 1..] {
                if (*high, *low) == ("menu mode", "Overview") {
                    // Its own case, below.
                    continue;
                }
                let mut app = ClientApp::keyboard_on_1();
                on_low(&mut app);
                on_high(&mut app);
                assert_eq!(app.input_owner(), *want, "{high} over {low}");
            }
        }

        // Menu mode over the Overview: menu mode owns the keys, over what
        // the window shows.
        let mut app = ClientApp::keyboard_on_1();
        app.open_overview(OverviewRequest::Show);
        app.toggle_menu_mode();
        assert_eq!(app.input_owner(), InputOwner::Menu(Over::Overview));

        // A dialog the server opens during select mode: the dialog owns the
        // keys, and the next frame ends the mode and its selection.
        let mut app = ClientApp::keyboard_on_1();
        app.enter_select_mode(term(1));
        app.selection.set(Some(a_selection()));
        let mut consent = witty_protocol::ConsentView::default();
        consent.adapter = WireText::cut("claude-code");
        app.deliver(witty_protocol::ServerMsg::ConsentRequest(consent));
        assert_eq!(app.input_owner(), InputOwner::Dialog);
        app.frame(Vec::new());
        assert!(matches!(app.mode, KeyMode::Normal), "select mode ends");
        assert!(app.selection.current().is_none());

        // The Overview opened by mouse (the button runs the command) in
        // resize mode: the Overview owns the keys, and the mode ends.
        let mut app = ClientApp::keyboard_on_1();
        app.toggle_resize_mode();
        app.run(Command::OpenOverview);
        assert_eq!(app.input_owner(), InputOwner::Overview);
        app.frame(Vec::new());
        assert!(matches!(app.mode, KeyMode::Normal), "resize mode ends");

        // A preedit showing when a menu click begins a mode (Edit ▸ Find runs
        // the command): the mode owns the keys at once, and the frame's
        // input-method pass ends the preedit, which the bar does not take.
        let mut app = ClientApp::keyboard_on_1();
        app.frame(vec![crate::test_events::preedit("ni")]);
        app.run(Command::Find(term(1)));
        assert_eq!(app.input_owner(), InputOwner::Mode);
        let ime = app.frame(Vec::new()).platform_output.ime;
        assert_eq!(
            ime.map(|o| (o.purpose, o.should_interrupt_composition)),
            Some((egui::IMEPurpose::Normal, true)),
            "the terminal's composition is interrupted; the bar's input method"
        );
        assert!(!app.ime.showing(), "the preedit ended");
        assert_eq!(app.input_owner(), InputOwner::Mode);

        // The scratch terminal with the keyboard: it is the terminal, with
        // and without a preedit.
        let mut app = ClientApp::keyboard_on_1();
        app.show(with_scratch(
            split(SplitDir::Right, term(1), term(2)),
            term(99),
        ));
        app.add_term(term(99), term_view(80, 24, 0, 0));
        assert!(
            app.scratch_has_keyboard(),
            "a scratch terminal shown takes the keys"
        );
        assert_eq!(app.input_owner(), InputOwner::Terminal(term(99)));
        app.frame(vec![crate::test_events::preedit("ni")]);
        assert_eq!(app.input_owner(), InputOwner::Ime(term(99)));

        // No workspace: nobody, under a mode or a dialog.
        let mut app = ClientApp::for_test();
        assert_eq!(app.input_owner(), InputOwner::Nobody);
        app.toggle_menu_mode();
        assert_eq!(app.input_owner(), InputOwner::Menu(Over::Panes));
        assert!(app.open_dialog(super::super::Dialog::About));
        assert_eq!(app.input_owner(), InputOwner::Dialog);
    }

    /// Ctrl+Shift+L, `repeat` or not.
    fn toggle_chord(repeat: bool) -> egui::Event {
        crate::test_events::key_event(
            egui::Key::L,
            true,
            repeat,
            egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
        )
    }

    #[test]
    fn the_toggle_flips_and_tells_the_server_without_saving() {
        let mut app = ClientApp::keyboard_on_1();
        let saved = app.saves_to_channel();
        assert!(app.witty_mode);
        app.take_sent();
        app.frame(vec![toggle_chord(false)]);
        assert!(!app.witty_mode);
        assert!(
            app.take_sent()
                .contains(&witty_protocol::ClientMsg::SetWittyMode { on: false })
        );
        // The server's answer saves it (`ClientApp::server_witty_mode`).
        assert_eq!(app.saved_states(&saved), [], "the toggle saves nothing");
    }

    #[test]
    fn holding_the_toggle_flips_once() {
        let mut app = ClientApp::keyboard_on_1();
        app.take_sent();
        app.frame(vec![
            toggle_chord(false),
            toggle_chord(true),
            toggle_chord(true),
            toggle_chord(true),
        ]);
        app.frame(vec![toggle_chord(true), toggle_chord(true)]);
        assert!(!app.witty_mode, "flipped once, not back and forth");
        let sent = app.take_sent();
        let flips = sent
            .iter()
            .filter(|m| matches!(m, witty_protocol::ClientMsg::SetWittyMode { .. }))
            .count();
        assert_eq!(flips, 1, "{sent:?}");
    }

    /// The Ctrl bit of a key event's modifiers (the kitty keyboard protocol's).
    const CTRL_BIT: u8 = 4;

    /// Whether `m` is a key press sent to terminal 1 for the character `c`
    /// with Ctrl (`ctrl`) or not.
    fn key_to_1(m: &ClientMsg, c: char, ctrl: bool) -> bool {
        matches!(m, ClientMsg::Key { term: t, event }
            if *t == term(1)
                && event.kind == KeyKind::Press
                && event.key == witty_protocol::KeyCode::Char(c)
                && (event.mods & CTRL_BIT != 0) == ctrl)
    }

    #[test]
    fn alt_chord_text_never_reaches_the_terminal() {
        use crate::menus::mode::MenuBarMode;
        use crate::test_events::{press_with, release, text};
        use egui::Modifiers;
        let mut app = ClientApp::keyboard_on_1();
        app.take_sent();
        // Linux sends Alt+T as a press and the text it typed.
        app.frame(vec![
            press_with(Key::T, Modifiers::ALT),
            text("t"),
            release(Key::T, Modifiers::ALT),
        ]);
        assert_eq!(
            app.mode.menu().map(|m| &m.mode),
            Some(&MenuBarMode::Open(vec![3])),
            "Alt+T opened Tab"
        );
        let sent = app.take_sent();
        assert!(
            !sent
                .iter()
                .any(|m| matches!(m, ClientMsg::Key { .. } | ClientMsg::Text { .. })),
            "{sent:?}"
        );
        // The text alone in the next frame (a late `Text`) is menu mode's too.
        app.frame(vec![text("t")]);
        let sent = app.take_sent();
        assert!(
            !sent
                .iter()
                .any(|m| matches!(m, ClientMsg::Key { .. } | ClientMsg::Text { .. })),
            "{sent:?}"
        );
    }

    #[test]
    fn ctrl_alt_and_alt_shift_letters_are_not_menu_chords() {
        use crate::test_events::{press_with, release};
        use egui::Modifiers;
        for (mods, ctrl) in [
            (Modifiers::CTRL | Modifiers::ALT, true),
            (Modifiers::ALT | Modifiers::SHIFT, false),
        ] {
            let mut app = ClientApp::keyboard_on_1();
            app.take_sent();
            app.frame(vec![press_with(Key::T, mods), release(Key::T, mods)]);
            assert!(app.mode.menu().is_none(), "{mods:?} opened a menu");
            let sent = app.take_sent();
            assert!(
                sent.iter().any(|m| key_to_1(m, 't', ctrl)),
                "{mods:?}: {sent:?}"
            );
        }
    }

    #[test]
    fn ctrl_t_then_ctrl_c_sends_ctrl_c() {
        use crate::menus::mode::MenuBarMode;
        use crate::test_events::{press_with, release};
        use egui::Modifiers;
        let mut app = ClientApp::keyboard_on_1();
        app.take_sent();
        app.frame(vec![
            press_with(Key::T, Modifiers::CTRL),
            release(Key::T, Modifiers::CTRL),
        ]);
        assert_eq!(
            app.mode.menu().map(|m| &m.mode),
            Some(&MenuBarMode::Open(vec![3])),
            "Ctrl+T opened Tab"
        );
        assert!(app.take_sent().iter().all(|m| !key_to_1(m, 't', true)));
        app.frame(vec![press_with(Key::C, Modifiers::CTRL)]);
        assert!(app.mode.menu().is_none(), "the menu closed");
        let sent = app.take_sent();
        assert!(sent.iter().any(|m| key_to_1(m, 'c', true)), "{sent:?}");
        // Ctrl+C, Ctrl+D and Ctrl+Z with no menu open reach the program.
        for (key, c) in [(Key::C, 'c'), (Key::D, 'd'), (Key::Z, 'z')] {
            app.frame(vec![
                release(key, Modifiers::CTRL),
                press_with(key, Modifiers::CTRL),
            ]);
            assert!(app.mode.menu().is_none());
            let sent = app.take_sent();
            assert!(sent.iter().any(|m| key_to_1(m, c, true)), "{c}: {sent:?}");
        }
    }

    /// Whether `sent` holds a press of `key` for terminal 1 and nothing but
    /// key events (no shortcut ran: a shortcut sends something else, or
    /// nothing).
    fn only_keys_with_a_press(sent: &[ClientMsg], key: witty_protocol::KeyCode) -> bool {
        sent.iter().all(|m| matches!(m, ClientMsg::Key { .. }))
            && sent.iter().any(|m| {
                matches!(m, ClientMsg::Key { term: t, event }
                    if *t == term(1) && event.kind == KeyKind::Press && event.key == key)
            })
    }

    /// A frame with a press and release of `key` with `mods`.
    fn tap_with(key: Key, mods: egui::Modifiers) -> Vec<egui::Event> {
        vec![
            crate::test_events::press_with(key, mods),
            crate::test_events::release(key, mods),
        ]
    }

    /// Terminals 1 and 2 with the keyboard on 1, Witty mode off.
    fn off_on_1() -> ClientApp {
        let mut app = ClientApp::keyboard_on_1();
        app.deliver(witty_protocol::ServerMsg::WittyMode { on: false });
        app.take_sent();
        app
    }

    #[test]
    fn witty_mode_off_sends_shortcuts_to_the_terminal() {
        use egui::Modifiers;
        use witty_protocol::{KeyCode, KeyName};
        let mut app = off_on_1();
        let ctrl_shift = Modifiers::CTRL | Modifiers::SHIFT;
        for (key, mods, code) in [
            (Key::T, ctrl_shift, KeyCode::Char('t')),
            (Key::F12, Modifiers::NONE, KeyCode::Named(KeyName::F(12))),
            (
                Key::PageUp,
                Modifiers::SHIFT,
                KeyCode::Named(KeyName::PageUp),
            ),
            (Key::P, ctrl_shift, KeyCode::Char('p')),
            (Key::C, ctrl_shift, KeyCode::Char('c')),
            (Key::V, ctrl_shift, KeyCode::Char('v')),
        ] {
            app.frame(tap_with(key, mods));
            let sent = app.take_sent();
            assert!(only_keys_with_a_press(&sent, code), "{key:?}: {sent:?}");
            assert!(!app.dialog.is_open(), "{key:?} opened nothing");
            assert!(!app.scratch_has_keyboard(), "{key:?}");
        }
    }

    #[test]
    fn witty_mode_off_turns_off_menu_chords_and_the_alt_tap() {
        use crate::test_events::text;
        use egui::Modifiers;
        let mut app = off_on_1();
        app.frame(tap_with(Key::T, Modifiers::CTRL));
        assert!(app.mode.menu().is_none(), "Ctrl+T opened no menu");
        assert!(app.take_sent().iter().any(|m| key_to_1(m, 't', true)));
        app.frame(vec![
            crate::test_events::press_with(Key::T, Modifiers::ALT),
            text("t"),
            crate::test_events::release(Key::T, Modifiers::ALT),
        ]);
        assert!(app.mode.menu().is_none(), "Alt+T opened no menu");
        let sent = app.take_sent();
        assert!(sent.iter().any(|m| key_to_1(m, 't', false)), "{sent:?}");
        app.frame(vec![
            crate::test_events::key_event(Key::AltLeft, true, false, Modifiers::ALT),
            crate::test_events::key_event(Key::AltLeft, false, false, Modifiers::NONE),
        ]);
        assert!(app.mode.menu().is_none(), "an Alt tap entered no menu mode");
    }

    #[test]
    fn witty_mode_off_keeps_the_toggle() {
        let mut app = off_on_1();
        app.frame(vec![toggle_chord(false)]);
        assert!(app.witty_mode);
        let sent = app.take_sent();
        assert!(
            sent.contains(&ClientMsg::SetWittyMode { on: true }),
            "{sent:?}"
        );
        assert!(
            !sent.iter().any(|m| matches!(m, ClientMsg::Key { .. })),
            "{sent:?}"
        );
    }

    #[test]
    fn a_rebound_toggle_works_while_witty_mode_is_off() {
        use egui::Modifiers;
        use witty_protocol::{KeyCode, KeyName};
        let mut app = off_on_1();
        let mut new = app.settings.get().clone();
        new.keys
            .0
            .insert("toggle_witty_mode".to_owned(), "f9".to_owned());
        app.on_settings_loaded(new, &[]);
        app.take_sent();
        // The old chord is the program's now, and the other shortcuts stay off.
        app.frame(vec![toggle_chord(false)]);
        assert!(!app.witty_mode);
        let sent = app.take_sent();
        assert!(
            only_keys_with_a_press(&sent, KeyCode::Char('l')),
            "{sent:?}"
        );
        app.frame(tap_with(Key::F12, Modifiers::NONE));
        let sent = app.take_sent();
        assert!(
            only_keys_with_a_press(&sent, KeyCode::Named(KeyName::F(12))),
            "{sent:?}"
        );
        // F9 turns it on.
        app.frame(tap_with(Key::F9, Modifiers::NONE));
        assert!(app.witty_mode);
        let sent = app.take_sent();
        assert!(
            sent.contains(&ClientMsg::SetWittyMode { on: true }),
            "{sent:?}"
        );
    }

    #[test]
    fn witty_mode_off_leaves_the_search_bar_its_keys() {
        use egui::Modifiers;
        let ctrl_shift = Modifiers::CTRL | Modifiers::SHIFT;
        let mut app = off_on_1();
        app.open_search(term(1));
        // The bar's own Find chord closes it.
        app.frame(tap_with(Key::F, ctrl_shift));
        assert!(app.mode.search().is_none(), "Find closed the bar");
        // So does Escape.
        app.open_search(term(1));
        app.frame(tap_with(Key::Escape, Modifiers::NONE));
        assert!(app.mode.search().is_none(), "Escape closed the bar");
        let sent = app.take_sent();
        assert!(
            !sent.iter().any(|m| matches!(m, ClientMsg::Key { .. })),
            "{sent:?}"
        );
    }

    #[test]
    fn the_menu_mode_chord_ends_a_menu_witty_mode_turned_off_under() {
        use egui::Modifiers;
        let mut app = ClientApp::keyboard_on_1();
        app.bindings.push((
            witty_config::parse_chord("f10").expect("chord"),
            Action::MenuMode,
        ));
        app.frame(tap_with(Key::T, Modifiers::CTRL));
        assert!(app.mode.menu().is_some(), "Ctrl+T opened Tab");
        app.deliver(witty_protocol::ServerMsg::WittyMode { on: false });
        app.take_sent();
        app.frame(tap_with(Key::F10, Modifiers::NONE));
        assert!(app.mode.menu().is_none(), "F10 ended menu mode");
        let sent = app.take_sent();
        assert!(
            !sent.iter().any(|m| matches!(m, ClientMsg::Key { .. })),
            "{sent:?}"
        );
    }

    #[test]
    fn an_open_menu_survives_witty_mode_turning_off_elsewhere() {
        use crate::menus::mode::MenuBarMode;
        use egui::Modifiers;
        let mut app = ClientApp::keyboard_on_1();
        app.frame(tap_with(Key::T, Modifiers::CTRL));
        assert_eq!(
            app.mode.menu().map(|m| &m.mode),
            Some(&MenuBarMode::Open(vec![3])),
            "Ctrl+T opened Tab"
        );
        app.deliver(witty_protocol::ServerMsg::WittyMode { on: false });
        app.take_sent();
        app.frame(tap_with(Key::N, Modifiers::NONE));
        let sent = app.take_sent();
        assert!(
            sent.iter().any(|m| matches!(m, ClientMsg::Launch { .. })),
            "N ran New Tab: {sent:?}"
        );
        assert!(app.mode.menu().is_none(), "the menu ended as usual");
    }
}
