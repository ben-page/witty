//! The overlay's keys: Ctrl+Tab cycles the keyboard (list, toolbar, and the
//! preview where the window has room for it)
//! and Ctrl+F goes to the search box from the list or toolbar. In the list
//! the arrows, page keys, Home and End select, Left and Right fold, Enter
//! opens (Shift: in a new window), Delete closes the row's terminal and Ctrl+Enter or the Menu
//! key opens the row menu. In the toolbar typing edits the search, Tab and
//! Shift+Tab move between its items, Left and Right change tabs, Space switches between terminal views, Left and Right pick the workspace view's filter, and Down or
//! Enter return to the list. Outside the preview Escape clears a search,
//! else closes. In the preview every key is typed into the previewed
//! terminal except the Overview shortcut and, while Witty mode is on, Manage and Paste; the window's menu chords, Ctrl+F included,
//! take theirs before this overlay sees them. The Witty mode toggle's chord toggles it
//! from every part, on or off, once per press.
//! No F-keys. The keys go in this order: the Overview's own close chord,
//! the search box's Paste chord, Ctrl+Tab, and the preview's routing come
//! first; then the open row menu (`menu_state`) takes the rest.
//!
//! Logic only, tested without a window: these are `OverviewState`'s
//! methods, which reach its parts through `overlay`'s.

use egui::{Event, Key, Modifiers};
use witty_config::Action;

use super::actions::RowAction;
use super::feedback::OverviewFacts;
use super::model::select_next;
use super::overlay::{Effect, KeyboardAt, OverviewState};
use super::overlay_types::{SHOW_FILTERS, ToolbarItem};
use super::row_types::{GroupBy, Place, Row};
use crate::key_tags::KeyTagger;
use crate::key_units::KeyUnit;
use crate::line_field::LineField;
use crate::menus::mode::is_kept;
use crate::shortcuts::match_action;

/// The chords the Overview keeps from the menu chords: Ctrl+F goes to its
/// search box (it would open File). Menu mode over the Overview's list and
/// toolbar is given these as `MenuInput::kept` (over its preview, as over a
/// pane, none); the handler below reads the same list.
pub(crate) const OVERVIEW_KEPT: &[(Key, Modifiers)] = &[(Key::F, Modifiers::CTRL)];

impl OverviewState {
    /// Handles one unit of input (a key press with its text, its
    /// tags: a keypad press typed into the preview goes as its keypad key);
    /// `tagger` gives the platform's modifiers and Keypad `*`. Call
    /// [`finish_keys`](Self::finish_keys) after the frame's last unit.
    pub(crate) fn key(&mut self, unit: &KeyUnit<'_>, tagger: &mut KeyTagger, facts: OverviewFacts) {
        let ev = unit.event;
        if matches!(
            ev,
            Event::Key { pressed: true, .. } | Event::Text(_) | Event::Paste(_)
        ) {
            // What a key changes shows at once: it ends a click sequence's
            // hold on the rows.
            self.release_rows();
        }
        // The key router's order: a release owed to the preview, whatever
        // the keyboard is at.
        self.owed_release(unit, tagger);
        if self.toggle_key(unit, tagger) {
            return;
        }
        if let Event::Paste(text) = ev
            && self.paste_is_for_search()
        {
            // Asked for in the box: it goes there, wherever the keyboard is
            // now, and never to a terminal.
            self.drop_paste();
            self.edit_query(|field| field.insert(text));
            return;
        }
        if let Event::Key {
            key: Key::Tab,
            pressed: true,
            modifiers,
            ..
        } = ev
            && modifiers.ctrl
            && !modifiers.alt
        {
            self.cycle_keyboard(modifiers.shift);
            self.close_menu();
            return;
        }
        if self.keyboard() == KeyboardAt::Preview {
            self.type_into_preview(unit, tagger);
            return;
        }
        if matches!(ev, Event::Paste(_)) {
            // Asked for in the preview, arrived after the keyboard left it.
            self.drop_paste();
            return;
        }
        if let Event::Text(_) = ev {
            self.type_in_box(unit);
            return;
        }
        let Event::Key {
            key,
            physical_key,
            pressed: true,
            modifiers,
            ..
        } = ev
        else {
            return;
        };
        let action = match_action(self.exempt(), *key, *physical_key, *modifiers);
        match action {
            Some(action @ Action::OpenOverview) => {
                self.push_effect(Effect::RunAction(action));
                return;
            }
            Some(action @ (Action::WorkspaceManager | Action::AgentMessages)) => {
                self.leave_for(action);
                return;
            }
            _ => {}
        }
        let pastes = action == Some(Action::Paste) && self.searching();
        if pastes {
            self.pin_paste_to_search();
            self.push_effect(Effect::RequestPaste);
        } else if self.menu().is_some() {
            self.menu_key(*key, facts);
        } else if is_kept(OVERVIEW_KEPT, *key, *modifiers) {
            self.keyboard_to_toolbar(ToolbarItem::Search);
        } else if *key == Key::Escape {
            self.escape();
        } else if self.keyboard() == KeyboardAt::Toolbar {
            self.toolbar_key(*key, *modifiers);
        } else {
            self.list_key(*key, *modifiers, facts);
        }
        // The press's text and Backspace, after the press (the Overview's
        // chord closes the overlay, and Paste's asks for the clipboard: no
        // text from either).
        if !pastes {
            self.type_in_box(unit);
        }
    }

    /// The Witty mode toggle's chord, wherever the keyboard is (list, search
    /// box or preview) and whether Witty mode is on or off: `true` when `unit`
    /// is a press of it, which takes the unit (its text with it). One toggle
    /// per press: its repeats take the unit and do nothing
    /// ([`KeyUnit::is_repeat`]).
    fn toggle_key(&mut self, unit: &KeyUnit<'_>, tagger: &KeyTagger) -> bool {
        let Event::Key {
            key,
            physical_key,
            pressed: true,
            modifiers,
            ..
        } = unit.event
        else {
            return false;
        };
        if match_action(self.exempt(), *key, *physical_key, *modifiers)
            != Some(Action::ToggleWittyMode)
        {
            return false;
        }
        if !unit.is_repeat(tagger) {
            self.push_effect(Effect::RunAction(Action::ToggleWittyMode));
        }
        true
    }

    /// A unit of input outside the preview: the search box takes it while
    /// the keys are there (typed text and Backspace; a chord types nothing).
    fn type_in_box(&mut self, unit: &KeyUnit<'_>) {
        if self.searching() {
            self.edit_query(|field| field.key(unit));
        }
    }

    /// An input method's commit: typed into the search box while the keys
    /// are there, as a paste for it is.
    pub(crate) fn type_commit(&mut self, text: &str) {
        self.release_rows();
        if self.searching() {
            self.edit_query(|field| field.insert(text));
        }
    }

    /// Whether typing edits the search: the keys are in the search box
    /// (where the window's input method types too).
    pub(crate) fn searching(&self) -> bool {
        self.keyboard() == KeyboardAt::Toolbar
            && self.toolbar_item() == ToolbarItem::Search
            && self.menu().is_none()
    }

    /// Escape outside the preview: clears a search, else closes.
    fn escape(&mut self) {
        if !self.edit_query(LineField::clear) {
            self.push_effect(Effect::Close);
        }
    }

    /// A key on the toolbar's item. Printable keys do nothing here: their
    /// text (an `Event::Text`) is what the search box takes.
    fn toolbar_key(&mut self, key: Key, mods: Modifiers) {
        let group = self.list().options().group;
        // Show is not there in the status view (picked with the mouse
        // before the grouping changed): the keys act on the tabs.
        let item = match self.toolbar_item() {
            ToolbarItem::Show if group == GroupBy::Status => ToolbarItem::GroupBy,
            item => item,
        };
        match (item, key) {
            (_, Key::Tab) => {
                self.keyboard_to_toolbar(if mods.shift {
                    item.prev(group)
                } else {
                    item.next(group)
                });
            }
            (_, Key::ArrowDown | Key::Enter) => self.move_keyboard(KeyboardAt::List),
            (ToolbarItem::GroupBy, Key::ArrowRight) if group == GroupBy::Workspace => {
                self.push_effect(Effect::RunAction(Action::AgentMessages));
            }
            (ToolbarItem::GroupBy, Key::ArrowLeft | Key::ArrowRight | Key::Space) => {
                self.set_group(match group {
                    GroupBy::Status => GroupBy::Workspace,
                    GroupBy::Workspace => GroupBy::Status,
                });
            }
            (ToolbarItem::Show, _) => self.filter_key(key),
            _ => {}
        }
    }

    fn list_key(&mut self, key: Key, mods: Modifiers, facts: OverviewFacts) {
        match key {
            Key::ArrowUp => self.move_selection(-1),
            Key::ArrowDown => self.move_selection(1),
            Key::PageUp => self.page_selection(false),
            Key::PageDown => self.page_selection(true),
            Key::Home => {
                if let Some(i) = select_next(self.list().rows(), None, 1) {
                    self.select(i);
                }
            }
            Key::End => {
                if let Some(i) = select_next(self.list().rows(), None, -1) {
                    self.select(i);
                }
            }
            Key::ArrowLeft | Key::ArrowRight => self.fold_selected(key == Key::ArrowLeft),
            Key::Enter if mods.ctrl => self.open_menu(None, facts),
            Key::Menu => self.open_menu(None, facts),
            // Single window mode offers no Move to New Window: nothing.
            Key::Enter if mods.shift => {
                if facts.opens_windows() {
                    self.choose(RowAction::MoveToNewWindow, facts);
                }
            }
            Key::Enter if self.closed_header_selected() => self.toggle_closed(),
            Key::Enter if self.quiet_header_selected() => self.toggle_quiet(),
            Key::Enter => {
                if let Some(a) = self.primary_action() {
                    self.choose(a, facts);
                }
            }
            Key::Delete => self.choose(RowAction::End, facts),
            _ => {}
        }
    }

    /// Left folds the selected workspace section (or Recently closed, or
    /// Quiet), Right opens it.
    fn fold_selected(&mut self, fold: bool) {
        match self.selected_row() {
            Some(&Row::Workspace { id, collapsed, .. }) if collapsed != fold => {
                self.toggle_workspace(id);
            }
            Some(&Row::ClosedHeader { collapsed, .. }) if collapsed != fold => {
                self.toggle_closed();
            }
            Some(&Row::QuietHeader { collapsed, .. }) if collapsed != fold => {
                self.toggle_quiet();
            }
            _ => {}
        }
    }

    fn closed_header_selected(&self) -> bool {
        matches!(self.selected_row(), Some(Row::ClosedHeader { .. }))
    }

    fn quiet_header_selected(&self) -> bool {
        matches!(self.selected_row(), Some(Row::QuietHeader { .. }))
    }

    /// What Enter (or a double click) does on the selected row.
    pub(super) fn primary_action(&self) -> Option<RowAction> {
        match self.selected_row()? {
            Row::Terminal { .. }
            | Row::Workspace {
                place: Place::Window(_),
                ..
            } => Some(RowAction::Open),
            Row::Workspace {
                place: Place::Detached,
                ..
            } => Some(RowAction::OpenWorkspace),
            Row::Closed { .. } => Some(RowAction::Restore),
            _ => None,
        }
    }

    /// Show's keys: Left and Right pick the previous or next filter, Home
    /// and End the first or last.
    fn filter_key(&mut self, key: Key) {
        let at = SHOW_FILTERS
            .iter()
            .position(|f| *f == self.list().options().filter)
            .unwrap_or(0);
        let n = SHOW_FILTERS.len();
        let to = match key {
            Key::ArrowLeft => (at + n - 1) % n,
            Key::ArrowRight => (at + 1) % n,
            Key::Home => 0,
            Key::End => n - 1,
            _ => return,
        };
        self.set_filter(SHOW_FILTERS[to]);
    }
}
