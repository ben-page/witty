//! Workspaces as a window sees them: the switcher's entries (which workspace
//! is here, which another window shows), what opening, starting and renaming
//! a workspace does in each window mode, the window's preferences for the
//! server, the workspace picker on the tab bar, and the palette's workspace
//! entries.
//!
//! The rules are pure and tested without a window; [`workspace_switcher`] is
//! egui glue. The app carries out a [`WorkspaceOutcome`].

use std::borrow::Cow;

use egui::{
    Align2, Atom, Button, CornerRadius, Id, Popup, PopupCloseBehavior, Rect, RectAlign, Response,
    Role, ScrollArea, Sense, Stroke, StrokeKind, TextStyle, TextWrapMode, Ui, Vec2, WidgetInfo,
    pos2,
};
use witty_config::{Settings, WindowMode};
use witty_protocol::{
    AttachTo, ClientMsg, ClientPrefs, LaunchSpec, StatusView, TerminalId, WindowModeView, WireName,
    WorkspaceId, WorkspaceSummary,
};

use crate::chrome::ChromeColors;
use crate::command::{Command, CommandId, SwitcherEntry, WindowFacts, WorkspaceChoice};
use crate::elide::{Short, short_name};
use crate::kept_text::{self, CutText};
use crate::menus::{opens_upward, popup_wanted};
use crate::palette::{PaletteEntry, PaletteRow, PaletteSource, PaletteTarget};
use crate::status::marker;
use crate::tabs::draw_marker;
use crate::uncut::{Uncut, whole_tooltip};

/// The entries for the server's workspace list, in the server's order;
/// `current` is the workspace this window shows (`None` before it is known).
#[must_use]
pub fn switcher_entries(
    list: &[WorkspaceSummary],
    current: Option<WorkspaceId>,
) -> Vec<SwitcherEntry> {
    let owner = list
        .iter()
        .find(|w| Some(w.id) == current)
        .and_then(|w| w.owner);
    list.iter()
        .map(|w| {
            let here = current == Some(w.id);
            SwitcherEntry {
                id: w.id,
                name: w.name.to_string(),
                here,
                elsewhere: !here && (w.shown || (w.owner.is_some() && owner != w.owner)),
                needs_you: w.needs_you,
            }
        })
        .collect()
}

/// An entry's text: its name cut to
/// `NAME_COLUMNS`, marked when another window
/// shows it (the mark is no cut).
#[must_use]
pub(crate) fn entry_label(e: &SwitcherEntry) -> Short<'_> {
    let mut label = short_name(&e.name);
    if e.elsewhere {
        label.text = Cow::Owned(format!("{} (in another window)", label.text));
    }
    label
}

/// The preferences the server needs from this window's settings.
#[must_use]
pub fn prefs_of(s: &Settings) -> ClientPrefs {
    ClientPrefs {
        window_mode: match s.workspaces.window_mode {
            WindowMode::Switcher => WindowModeView::Switcher,
            WindowMode::Single => WindowModeView::Single,
            // `WindowMode` is non-exhaustive: a value this build does not know is
            // sent as the default.
            WindowMode::Window | _ => WindowModeView::Window,
        },
        auto_workspace_per_repo: s.workspaces.auto_per_repo,
    }
}

/// What the app does for a workspace command.
#[derive(Debug, PartialEq)]
pub enum WorkspaceOutcome {
    /// Send this to the server.
    Send(ClientMsg),
    /// Open a window on this workspace.
    OpenWindow(WorkspaceId),
    /// Open a window on a new workspace (as New Window does), named this
    /// (`None`: a generated name).
    NewWindow(Option<WireName>),
    /// Activate the window holding the workspace.
    Raise(WorkspaceId),
    /// Nothing to do.
    Nothing,
}

/// Pick an assigned workspace in its own window. An unassigned workspace opens
/// here in freeform or single window mode, and separately in window per workspace mode.
#[must_use]
pub fn open_workspace(
    mode: WindowMode,
    id: WorkspaceId,
    entries: &[SwitcherEntry],
) -> WorkspaceOutcome {
    let Some(entry) = entries.iter().find(|e| e.id == id) else {
        return WorkspaceOutcome::Nothing;
    };
    if entry.here {
        return WorkspaceOutcome::Nothing;
    }
    if entry.elsewhere {
        WorkspaceOutcome::Raise(id)
    } else if mode.switches() {
        WorkspaceOutcome::Send(ClientMsg::SwitchWorkspace {
            to: AttachTo::Workspace(id),
            launch: None,
        })
    } else {
        WorkspaceOutcome::OpenWindow(id)
    }
}

/// What New Workspace does: switcher and single window mode show a new
/// workspace named `name` here (`None`: a generated name), its tab running
/// `launch` in `cwd_from`'s folder; window mode opens a new window on it (as
/// New Window does).
#[must_use]
pub fn new_workspace(
    mode: WindowMode,
    cwd_from: Option<TerminalId>,
    launch: Option<LaunchSpec>,
    name: Option<WireName>,
) -> WorkspaceOutcome {
    if mode.switches() {
        WorkspaceOutcome::Send(ClientMsg::SwitchWorkspace {
            to: AttachTo::NewWorkspace { cwd_from, name },
            launch,
        })
    } else {
        WorkspaceOutcome::NewWindow(name)
    }
}

/// A name typed for a tab or a workspace: trimmed and cut to what the server
/// accepts ([`MAX_TITLE`](witty_protocol::MAX_TITLE) chars). Empty means "no name".
#[must_use]
pub fn cut_name(text: &str) -> WireName {
    WireName::cut(text.trim())
}

/// The name the New Workspace dialog's `text` gives (see [`cut_name`]);
/// `None` when it is blank: the server then generates one.
#[must_use]
pub fn new_workspace_name(text: &str) -> Option<WireName> {
    let name = cut_name(text);
    (!name.is_empty()).then_some(name)
}

/// The rename for the dialog's `text` (see [`cut_name`]). Empty text, or
/// the workspace's `current` name, renames nothing: an unchanged name must
/// not mark the workspace renamed (it would then never be named after its
/// repo).
#[must_use]
pub fn rename_message(workspace: WorkspaceId, current: &str, text: &str) -> Option<ClientMsg> {
    let name = cut_name(text);
    (!name.is_empty() && name != current).then_some(ClientMsg::RenameWorkspace { workspace, name })
}

/// The workspace picker's widest, in points: past it, its name is cut
/// with "…".
pub const PICKER_MAX_W: f32 = 220.0;
/// The picker's corner radius, in points: squarer than a tab's.
pub const PICKER_RADIUS: f32 = 4.0;
/// The arrow after the picker's name.
const PICKER_ARROW: char = '\u{25BE}';
/// The room inside each end of the picker, in points.
const PICKER_PAD: f32 = 10.0;
/// The room between the picker's name and arrow, in points.
const PICKER_GAP: f32 = 7.0;

/// The name the picker shows: this window's workspace's in `entries`, or
/// `name` while it is not listed (the list has not arrived yet).
#[must_use]
pub fn picker_name<'a>(entries: &'a [SwitcherEntry], name: &'a str) -> &'a str {
    entries
        .iter()
        .find(|e| e.here)
        .map_or(name, |e| e.name.as_str())
}

/// The picker's font: the interface's medium weight at the `Button`
/// size (the arrow comes from its fallbacks).
fn picker_font(ui: &Ui) -> egui::FontId {
    crate::chrome::medium(TextStyle::Button.resolve(ui.style()).size)
}

/// The picker's width less its name's: the padding, the arrow and the gap
/// before it, in `font`.
fn picker_frame_w(ui: &Ui, font: &egui::FontId) -> f32 {
    let arrow = crate::tabs::char_width(ui, PICKER_ARROW, font);
    2.0 * PICKER_PAD + PICKER_GAP + arrow
}

/// The picker's name `name`, cut with "…" to the room the widest picker
/// has for it: measured, cut and laid out once, then kept.
fn picker_text(ui: &Ui, name: &str) -> CutText {
    let font = picker_font(ui);
    // Half a point more, so a name that just fills the widest picker is not
    // cut by its sum's rounding.
    let room = PICKER_MAX_W - picker_frame_w(ui, &font) + 0.5;
    kept_text::cut(ui.ctx(), name, &font, room, |c| {
        crate::tabs::char_width(ui, c, &font)
    })
}

/// The workspace picker's width for the shown name `name` (see
/// [`picker_name`]): the name and the arrow with their padding,
/// at most [`PICKER_MAX_W`]. It follows the name only, so hovering or
/// opening the picker never changes it.
#[must_use]
pub fn workspace_switcher_width(ui: &Ui, name: &str) -> f32 {
    let text = picker_text(ui, name);
    if text.cut {
        return PICKER_MAX_W;
    }
    (picker_frame_w(ui, &picker_font(ui)) + text.width).min(PICKER_MAX_W)
}

/// Moves offered by the picker in this window.
#[derive(Clone, Copy, Default)]
pub struct PickerMoves {
    /// Another window can give this window a workspace.
    pub here: bool,
    /// This window has a sibling workspace to keep when the active one moves.
    pub new_window: bool,
}

/// The workspace picker, drawn into `rect` (as wide as
/// [`workspace_switcher_width`] and a tab high, at the start of the tab
/// bar's first row): this window's workspace, listing `facts`' workspaces
/// and what opens, starts, moves and ends one. `name` is shown while this window's
/// workspace is not among them (see [`picker_name`]). Returns the command picked this frame,
/// if any.
///
/// A raised button: filled in `picker` and bordered in `picker_edge`, with
/// squarer corners than a tab's ([`PICKER_RADIUS`]); `picker_hover` under
/// the pointer and while its list is open, a change of colour only. The
/// name in the chrome's semibold (cut with "…", see [`picker_text`]) and the
/// arrow are drawn in `strong`, the text the colour roles keep readable on
/// both fills.
///
/// Its list opens directly under the picker, or above it from a tab bar
/// in the window's lower half (`bar`, the tab bar's rect, its frame
/// included, says which): see [`ListOpening`].
pub fn workspace_switcher(
    ui: &mut Ui,
    rect: Rect,
    bar: Rect,
    facts: &WindowFacts<'_>,
    name: &str,
    colors: &ChromeColors,
    moves: PickerMoves,
) -> Option<Command> {
    let entries = facts.workspaces;
    let current = picker_name(entries, name);
    // One picker per window: an id that does not follow where the bar puts
    // it (inside Wrap style's rows, beside Scroll style's), so a change of
    // tab style keeps its list.
    let id = Id::unique("witty-workspace-switcher");
    let list_id = id.with("popup");
    let open = Popup::is_id_open(ui.ctx(), list_id);
    let button = ui.interact(rect, id, Sense::click());
    paint_picker(ui, rect, current, button.hovered() || open, colors);
    button.widget_info(|| {
        let mut info = WidgetInfo::labeled(Role::ComboBox, true, "Workspace");
        info.enabled = ui.is_enabled();
        info.current_text_value = Some(current.to_owned());
        info
    });
    if !popup_wanted(&button, list_id) {
        return None;
    }
    let popup = crate::chrome::menu_styles(ui.ctx(), colors).popup;
    let opening = ListOpening::of(rect, bar, ui.ctx().content_rect());
    let mut picked = None;
    let shown = Popup::menu(&button)
        .id(list_id)
        .anchor(button.rect)
        .align(opening.align())
        .gap(LIST_GAP)
        // Only where `opening` puts it: egui's alternatives would put a
        // list that does not fit over the bar.
        .align_alternatives(&[])
        .width(button.rect.width())
        .close_behavior(PopupCloseBehavior::CloseOnClick)
        .style(popup)
        .show(|ui| {
            ui.set_min_width(ui.available_width());
            let frame = egui::Frame::popup(ui.style()).total_margin().sum().y;
            let height = opening.max_height(frame, crate::menus::menu_row_height(ui));
            // Let a previously short popup grow as the window or workspace list grows.
            ui.set_max_height(height);
            let list = ScrollArea::vertical()
                .max_height(height)
                // egui would otherwise keep a scrolled list at least 64
                // points tall, past the room beside the picker.
                .min_scrolled_height(height);
            let here = entries.iter().position(|e| e.here).unwrap_or(0);
            crate::menus::opens_at_row(ui, list, height, here).show(ui, |ui| {
                // A row is as wide as its text, as in egui's
                // ComboBox, so the list may be wider than the button.
                ui.style_mut().wrap_mode = Some(TextWrapMode::Extend);
                switcher_rows(ui, facts, &mut picked, moves);
            });
        });
    if shown.is_some() {
        ui.ctx().accesskit_node_builder(list_id, |node| {
            node.set_role(Role::ListBox);
            node.set_label("Workspaces");
        });
    }
    picked
}

/// Paints the picker at `rect` showing `name`, `hot` (hovered or open) or
/// at rest; see [`workspace_switcher`]. The painting is clipped to `rect`.
fn paint_picker(ui: &Ui, rect: Rect, name: &str, hot: bool, colors: &ChromeColors) {
    let fill = if hot {
        colors.picker_hover
    } else {
        colors.picker
    };
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    painter.rect(
        rect,
        CornerRadius::from(PICKER_RADIUS),
        fill,
        Stroke::new(crate::chrome::EDGE_W, colors.picker_edge),
        StrokeKind::Inside,
    );
    let (left, y) = (rect.left() + PICKER_PAD, rect.center().y);
    let ink = colors.strong;
    let name = picker_text(ui, name).galley;
    kept_text::paint_galley(&painter, pos2(left, y), Align2::LEFT_CENTER, name, ink);
    kept_text::paint(
        &painter,
        pos2(rect.right() - PICKER_PAD, y),
        Align2::RIGHT_CENTER,
        PICKER_ARROW.encode_utf8(&mut [0; 4]),
        &picker_font(ui),
        ink,
    );
}

/// The switcher list's rows: every workspace (this window's selected, one that needs the user
/// marked), then what opens beside them (Workspace Manager…, Git Client, File Browser), then what
/// starts, moves and ends one (New Workspace… and, when this window's workspace is listed, End
/// Workspace…); the one clicked sets `picked`. A hovered workspace says how many of its terminals
/// need the user, and its whole name when that was cut.
fn switcher_rows(
    ui: &mut Ui,
    facts: &WindowFacts<'_>,
    picked: &mut Option<Command>,
    moves: PickerMoves,
) {
    let entries = facts.workspaces;
    for e in entries {
        let label = entry_label(e);
        let row = if moves.here && e.elsewhere {
            ui.horizontal(|ui| {
                let row = list_row(ui, false, &label.text, e.needs_you);
                if ui.small_button("Move here").clicked() {
                    *picked = Some(Command::MoveWorkspace(e.id, false));
                }
                row
            })
            .inner
        } else {
            list_row(ui, e.here, &label.text, e.needs_you)
        };
        if label.cut || e.needs_you > 0 {
            whole_tooltip(&row, Uncut::Workspace(e.id), || {
                match (label.cut, needs_you_words(e.needs_you)) {
                    (true, Some(words)) => Some(Cow::Owned(format!("{}\n{words}", e.name))),
                    (true, None) => Some(Cow::Borrowed(e.name.as_str())),
                    (false, words) => words.map(Cow::Owned),
                }
            });
        }
        if row.clicked() {
            *picked = Some(Command::OpenWorkspace(e.id));
        }
    }
    let mut command = |ui: &mut Ui, label: &str, command: Command| {
        if list_row(ui, false, label, 0).clicked() {
            *picked = Some(command);
        }
    };
    ui.separator();
    for id in [
        CommandId::WorkspaceManager,
        CommandId::OpenGit,
        CommandId::FileBrowser,
    ] {
        if let Some(run) = id.offer(facts).and_then(|o| o.command) {
            command(ui, id.spec().label, run);
        }
    }
    ui.separator();
    command(ui, "New Workspace…", Command::NewWorkspace);
    if let Some(here) = entries.iter().find(|e| e.here) {
        if moves.new_window {
            let to_new = Command::MoveWorkspace(here.id, true);
            command(ui, "Move Workspace to New Window", to_new);
        }
        command(ui, "End Workspace…", Command::EndWorkspace(here.id));
    }
}

/// The width kept before every row's text for its Needs you dot, so a dot appearing moves nothing.
const ROW_MARK_W: f32 = 8.0;

/// A row of the switcher's list: `text` after the room for a dot, which is drawn when `needs_you`
/// of the row's terminals need the user.
fn list_row(ui: &mut Ui, selected: bool, text: &str, needs_you: u32) -> Response {
    let mark = (needs_you > 0)
        .then(|| marker(StatusView::NeedsYou))
        .flatten();
    let slot = Atom::paint(Vec2::splat(ROW_MARK_W), move |ui, args| {
        if let Some(mark) = &mark {
            draw_marker(ui.painter(), args.rect, mark);
        }
    });
    let row = ui.add(Button::selectable(selected, (slot, text)));
    row.widget_info(|| {
        let label = match needs_you_words(needs_you) {
            Some(words) => format!("{text}, {words}"),
            None => text.to_owned(),
        };
        WidgetInfo::labeled(Role::ListBoxOption, ui.is_enabled(), label)
    });
    ui.ctx().accesskit_node_builder(row.id, |node| {
        node.clear_toggled();
        node.set_selected(selected);
    });
    row
}

/// What a row says of `count` terminals that need the user; `None` for none.
fn needs_you_words(count: u32) -> Option<String> {
    match count {
        0 => None,
        1 => Some("1 terminal needs you".to_owned()),
        n => Some(format!("{n} terminals need you")),
    }
}

/// The room between the workspace picker and its list, in points.
const LIST_GAP: f32 = 3.0;

/// Where the picker's list opens: directly under the picker, its top
/// [`LIST_GAP`] below the picker's bottom, over the tab rows wrapped under
/// it; from a tab bar in the window's lower half ([`opens_upward`]),
/// directly above it, its bottom that gap above the picker's top, over no
/// menu bar under the bar. Its left edge is the picker's either way.
#[derive(Clone, Copy, Debug)]
struct ListOpening {
    /// Whether the list opens upward.
    upward: bool,
    /// The room between the list's edge by the picker and the window's
    /// edge on the list's side.
    room: f32,
}

impl ListOpening {
    /// The opening from the picker at `picker` on the tab bar `bar` in
    /// `window`, its room running to the window's edge on the list's side,
    /// so even a long list scrolls inside the window.
    fn of(picker: Rect, bar: Rect, window: Rect) -> Self {
        let upward = opens_upward(bar, window);
        let room = if upward {
            picker.min.y - LIST_GAP - window.min.y
        } else {
            window.max.y - picker.max.y - LIST_GAP
        };
        Self { upward, room }
    }

    /// How the list is aligned to the picker: above its top edge or below
    /// its bottom edge, left edges together.
    fn align(self) -> RectAlign {
        if self.upward {
            RectAlign::TOP_START
        } else {
            RectAlign::BOTTOM_START
        }
    }

    /// Leave a menu row at the far edge like other long menus. In a small
    /// window keep the last two visible rows if they fit.
    fn max_height(self, frame: f32, row: f32) -> f32 {
        let room = (self.room - frame).max(0.0);
        (room - row).max(2.0 * row).min(room)
    }
}

/// Palette entries: "Switch to Workspace: *name*" for every workspace but
/// this window's, then "Move Tab to Workspace: *name*" for each of them when
/// there is an active tab, and "Move Pane to Workspace: *name*" when the
/// focused pane can move. (New Workspace and Rename Workspace are built-in
/// rows.) A name is cut to `NAME_COLUMNS`;
/// a cut one is in the row's keywords whole, so a search still finds it.
pub struct WorkspaceSource;

impl PaletteSource for WorkspaceSource {
    fn entries(&self, facts: &WindowFacts<'_>, out: &mut Vec<PaletteEntry>) {
        let others = || facts.workspaces.iter().filter(|e| !e.here);
        out.extend(others().map(|e| {
            let target = PaletteTarget::Command(Command::OpenWorkspace(e.id));
            palette_row("Switch to Workspace", "workspace", e, target)
        }));
        if facts.has_workspace && facts.window_mode == WindowMode::Switcher {
            out.extend(others().filter(|e| e.elsewhere).map(|e| {
                let target = PaletteTarget::Command(Command::MoveWorkspace(e.id, false));
                palette_row("Move Workspace Here", "workspace window", e, target)
            }));
        }
        if facts.movable_tab().is_some() {
            out.extend(others().map(|e| {
                let row = PaletteRow::MoveTab(WorkspaceChoice::Existing(e.id));
                let target = PaletteTarget::Deferred(row);
                palette_row("Move Tab to Workspace", "workspace", e, target)
            }));
        }
        if facts.movable_pane().is_some() {
            out.extend(others().map(|e| {
                let row = PaletteRow::MovePane(WorkspaceChoice::Existing(e.id));
                let target = PaletteTarget::Deferred(row);
                palette_row("Move Pane to Workspace", "workspace terminal", e, target)
            }));
        }
    }
}

/// The palette row "`what`: *name*" for the workspace `e`, found by `words`
/// too, and by the whole name when its label shows it cut.
fn palette_row(what: &str, words: &str, e: &SwitcherEntry, target: PaletteTarget) -> PaletteEntry {
    let name = short_name(&e.name);
    PaletteEntry {
        label: format!("{what}: {}", name.text),
        keywords: if name.cut {
            format!("{words} {}", e.name)
        } else {
            words.to_owned()
        },
        shortcut: None,
        target,
        uncut: name.cut.then_some(Uncut::Workspace(e.id)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_frame::HeadlessUi;
    use witty_config::default_bindings;
    use witty_protocol::{LaunchCwd, MAX_TITLE, TabId, TabView};

    /// A tab named `n`.
    fn tab(n: u64) -> TabView {
        let mut tab = TabView::default();
        tab.id = TabId::from(n);
        tab
    }

    fn id(n: u64) -> WorkspaceId {
        WorkspaceId::from(n)
    }

    fn summary(n: u64, name: &str, shown: bool) -> WorkspaceSummary {
        let mut s = WorkspaceSummary::default();
        s.id = id(n);
        s.name = witty_protocol::WireChars::cut(name);
        s.shown = shown;
        s
    }

    fn entry(n: u64, name: &str, here: bool, elsewhere: bool) -> SwitcherEntry {
        SwitcherEntry {
            id: id(n),
            name: name.to_owned(),
            here,
            elsewhere,
            needs_you: 0,
        }
    }

    /// Workspace 1 is here, 2 is in another window, 3 is detached.
    fn three() -> Vec<SwitcherEntry> {
        vec![
            entry(1, "witty", true, false),
            entry(2, "notes", false, true),
            entry(3, "scratch", false, false),
        ]
    }

    #[test]
    fn switcher_marks_here_and_elsewhere() {
        let list = vec![
            summary(3, "scratch", false),
            summary(1, "witty", true),
            summary(2, "notes", true),
        ];
        assert_eq!(
            switcher_entries(&list, Some(id(1))),
            vec![
                entry(3, "scratch", false, false),
                entry(1, "witty", true, false),
                entry(2, "notes", false, true),
            ]
        );
        // Before this window's workspace is known, nothing is here.
        let none = switcher_entries(&list, None);
        assert!(none.iter().all(|e| !e.here));
        assert_eq!(none.iter().filter(|e| e.elsewhere).count(), 2);
        let label = |i: usize| entry_label(&three()[i]).text.into_owned();
        assert_eq!(label(1), "notes (in another window)");
        assert_eq!(label(2), "scratch");
    }

    #[test]
    fn a_long_name_is_cut_in_lists_and_palette_rows_but_still_found() {
        let long = format!("{}tail", "w".repeat(60));
        let cut = format!("{}…", "w".repeat(47));
        let entries = vec![entry(1, "witty", true, false), entry(2, &long, false, true)];
        assert_eq!(
            entry_label(&entries[1]).text,
            format!("{cut} (in another window)")
        );
        let b = default_bindings();
        let cx = WindowFacts {
            bindings: &b,
            workspaces: &entries,
            workspace: Some(id(1)),
            has_workspace: true,
            ..WindowFacts::empty()
        };
        let mut out = Vec::new();
        WorkspaceSource.entries(&cx, &mut out);
        assert_eq!(out[0].label, format!("Switch to Workspace: {cut}"));
        let mut p = crate::palette::Palette::new(out);
        p.set_query("tail", |_| true);
        assert!(p.chosen().is_some(), "the whole name is searched");
    }

    #[test]
    fn open_in_switcher_mode_sends_switch_for_an_unassigned_workspace() {
        assert_eq!(
            open_workspace(WindowMode::Switcher, id(3), &three()),
            WorkspaceOutcome::Send(ClientMsg::SwitchWorkspace {
                to: AttachTo::Workspace(id(3)),
                launch: None
            })
        );
    }

    #[test]
    fn open_current_does_nothing() {
        for mode in [WindowMode::Switcher, WindowMode::Window] {
            assert_eq!(
                open_workspace(mode, id(1), &three()),
                WorkspaceOutcome::Nothing
            );
            // Gone from the list since the menu was drawn.
            assert_eq!(
                open_workspace(mode, id(9), &three()),
                WorkspaceOutcome::Nothing
            );
        }
    }

    #[test]
    fn open_in_window_mode_opens_a_window_for_detached() {
        assert_eq!(
            open_workspace(WindowMode::Window, id(3), &three()),
            WorkspaceOutcome::OpenWindow(id(3))
        );
    }

    #[test]
    fn opening_a_workspace_elsewhere_raises_its_window() {
        for mode in [WindowMode::Window, WindowMode::Switcher, WindowMode::Single] {
            assert_eq!(
                open_workspace(mode, id(2), &three()),
                WorkspaceOutcome::Raise(id(2))
            );
        }
    }

    #[test]
    fn new_workspace_by_mode() {
        let t = TerminalId::from(4);
        let mut launch = LaunchSpec::default();
        launch.cwd = LaunchCwd::FromTerminal(t);
        assert_eq!(
            new_workspace(WindowMode::Switcher, Some(t), Some(launch.clone()), None),
            WorkspaceOutcome::Send(ClientMsg::SwitchWorkspace {
                to: AttachTo::NewWorkspace {
                    cwd_from: Some(t),
                    name: None
                },
                launch: Some(launch.clone()),
            })
        );
        assert_eq!(
            new_workspace(
                WindowMode::Switcher,
                None,
                None,
                Some(WireName::cut("release prep"))
            ),
            WorkspaceOutcome::Send(ClientMsg::SwitchWorkspace {
                to: AttachTo::NewWorkspace {
                    cwd_from: None,
                    name: Some(WireName::cut("release prep"))
                },
                launch: None,
            })
        );
        assert_eq!(
            new_workspace(
                WindowMode::Window,
                Some(t),
                Some(launch),
                Some(WireName::cut("docs"))
            ),
            WorkspaceOutcome::NewWindow(Some(WireName::cut("docs")))
        );
    }

    #[test]
    fn a_blank_new_workspace_name_is_none() {
        assert_eq!(new_workspace_name("  docs  "), Some(WireName::cut("docs")));
        assert_eq!(new_workspace_name("   "), None);
        assert_eq!(new_workspace_name(""), None);
        assert_eq!(
            new_workspace_name(&"é".repeat(300)).map(|n| n.chars().count()),
            Some(MAX_TITLE)
        );
    }

    #[test]
    fn single_mode_opens_and_creates_here_as_switcher_mode_does() {
        for n in [2, 3] {
            assert_eq!(
                open_workspace(WindowMode::Single, id(n), &three()),
                open_workspace(WindowMode::Switcher, id(n), &three())
            );
        }
        assert_eq!(
            new_workspace(WindowMode::Single, None, None, None),
            new_workspace(WindowMode::Switcher, None, None, None)
        );
    }

    #[test]
    fn rename_message_trims_and_skips_empty() {
        assert_eq!(
            rename_message(id(2), "witty", "  notes \n"),
            Some(ClientMsg::RenameWorkspace {
                workspace: id(2),
                name: witty_protocol::WireName::try_new("notes".to_owned())
                    .expect("within the cap"),
            })
        );
        assert_eq!(rename_message(id(2), "witty", ""), None);
        assert_eq!(rename_message(id(2), "witty", " \t "), None);
        // Cut to what the server accepts.
        let long = "é".repeat(MAX_TITLE + 10);
        let Some(ClientMsg::RenameWorkspace { name, .. }) = rename_message(id(2), "witty", &long)
        else {
            panic!("a long name is still a rename");
        };
        assert_eq!(name.chars().count(), MAX_TITLE);
    }

    #[test]
    fn rename_message_skips_an_unchanged_name() {
        // Confirming the dialog as opened must not mark the workspace
        // renamed (the server would then never name it after its repo).
        assert_eq!(rename_message(id(2), "witty", "witty"), None);
        assert_eq!(rename_message(id(2), "witty", "  witty "), None);
        assert!(rename_message(id(2), "witty", "Witty").is_some());
    }

    #[test]
    fn prefs_follow_settings() {
        let mut s = Settings::default();
        assert_eq!(prefs_of(&s).window_mode, WindowModeView::Switcher);
        s.workspaces.window_mode = WindowMode::Switcher;
        s.workspaces.auto_per_repo = true;
        let p = prefs_of(&s);
        assert_eq!(p.window_mode, WindowModeView::Switcher);
        assert!(p.auto_workspace_per_repo);
        s.workspaces.window_mode = WindowMode::Single;
        assert_eq!(prefs_of(&s).window_mode, WindowModeView::Single);
        s.workspaces.window_mode = WindowMode::Window;
        s.workspaces.auto_per_repo = false;
        assert_eq!(prefs_of(&s).window_mode, WindowModeView::Window);
        assert!(!prefs_of(&s).auto_workspace_per_repo);
    }

    fn palette_rows(active_tab: Option<TabId>) -> Vec<(String, PaletteTarget)> {
        palette_rows_with(active_tab, None)
    }

    /// The palette's workspace rows in a window with tabs 1 and 2.
    fn palette_rows_with(
        active_tab: Option<TabId>,
        movable_pane: Option<TerminalId>,
    ) -> Vec<(String, PaletteTarget)> {
        let b = default_bindings();
        let entries = three();
        let tabs = [tab(1), tab(2)];
        let cx = WindowFacts {
            bindings: &b,
            workspaces: &entries,
            tabs: &tabs,
            active_tab,
            focused: movable_pane,
            workspace: Some(id(1)),
            has_workspace: true,
            ..WindowFacts::empty()
        };
        let mut out = Vec::new();
        WorkspaceSource.entries(&cx, &mut out);
        out.into_iter().map(|e| (e.label, e.target)).collect()
    }

    #[test]
    fn the_palette_moves_the_focused_pane_to_a_workspace() {
        let pane = TerminalId::from(7);
        let rows = palette_rows_with(Some(TabId::from(1)), Some(pane));
        let moves: Vec<&(String, PaletteTarget)> = rows
            .iter()
            .filter(|(l, _)| l.starts_with("Move Pane"))
            .collect();
        let row =
            |n| PaletteTarget::Deferred(PaletteRow::MovePane(WorkspaceChoice::Existing(id(n))));
        assert_eq!(
            moves,
            vec![
                &("Move Pane to Workspace: notes".to_owned(), row(2)),
                &("Move Pane to Workspace: scratch".to_owned(), row(3)),
            ]
        );
        // A workspace's only terminal (no movable pane) cannot move.
        assert!(
            palette_rows_with(Some(TabId::from(1)), None)
                .iter()
                .all(|(l, _)| !l.starts_with("Move Pane"))
        );
    }

    #[test]
    fn workspace_palette_entries() {
        let cmd = PaletteTarget::Command;
        let mv = |n| PaletteTarget::Deferred(PaletteRow::MoveTab(WorkspaceChoice::Existing(id(n))));
        assert_eq!(
            palette_rows(Some(TabId::from(2))),
            vec![
                (
                    "Switch to Workspace: notes".to_owned(),
                    cmd(Command::OpenWorkspace(id(2)))
                ),
                (
                    "Switch to Workspace: scratch".to_owned(),
                    cmd(Command::OpenWorkspace(id(3)))
                ),
                (
                    "Move Workspace Here: notes".to_owned(),
                    cmd(Command::MoveWorkspace(id(2), false))
                ),
                ("Move Tab to Workspace: notes".to_owned(), mv(2)),
                ("Move Tab to Workspace: scratch".to_owned(), mv(3)),
            ]
        );
        // No tab, nothing to move.
        assert_eq!(palette_rows(None).len(), 3);
    }

    /// Facts at pick time: `tabs` tabs, the last active, `pane` focused
    /// (not alone in its workspace).
    fn facts_at_pick(tabs: &[TabView], pane: Option<TerminalId>) -> WindowFacts<'_> {
        WindowFacts {
            tabs,
            active_tab: tabs.last().map(|t| t.id),
            focused: pane,
            workspace: Some(id(1)),
            has_workspace: true,
            ..WindowFacts::empty()
        }
    }

    #[test]
    fn move_rows_resolve_against_the_window_when_picked() {
        let to = WorkspaceChoice::Existing(id(2));
        let two = [tab(1), tab(2)];
        let pane = TerminalId::from(7);
        let at_pick = facts_at_pick(&two, Some(pane));
        assert_eq!(
            PaletteTarget::Deferred(PaletteRow::MoveTab(to)).resolve(&at_pick),
            Some(Command::MoveTabToWorkspace(TabId::from(2), to))
        );
        assert_eq!(
            PaletteTarget::Deferred(PaletteRow::MovePane(to)).resolve(&at_pick),
            Some(Command::MovePaneToWorkspace(pane, to))
        );
        // The pane went away while the palette was open: nothing to move.
        let gone = facts_at_pick(&two, None);
        assert_eq!(
            PaletteTarget::Deferred(PaletteRow::MovePane(to)).resolve(&gone),
            None
        );
        // A workspace can give up its final tab.
        let one = [tab(1)];
        let alone = facts_at_pick(&one, Some(pane));
        assert_eq!(
            PaletteTarget::Deferred(PaletteRow::MoveTab(to)).resolve(&alone),
            Some(Command::MoveTabToWorkspace(TabId::from(1), to))
        );
    }

    #[test]
    fn a_window_with_one_tab_lists_move_tab_rows() {
        let b = default_bindings();
        let entries = three();
        let one = [tab(1)];
        let cx = WindowFacts {
            bindings: &b,
            workspaces: &entries,
            tabs: &one,
            active_tab: Some(TabId::from(1)),
            has_workspace: true,
            ..WindowFacts::empty()
        };
        let mut out = Vec::new();
        WorkspaceSource.entries(&cx, &mut out);
        assert_eq!(
            out.iter()
                .filter(|e| e.label.starts_with("Move Tab"))
                .count(),
            2
        );
    }

    #[test]
    fn palette_has_end_workspace_action() {
        let b = default_bindings();
        let cx = WindowFacts {
            bindings: &b,
            has_workspace: true,
            ..WindowFacts::empty()
        };
        let mut out = Vec::new();
        crate::palette::BuiltinSource.entries(&cx, &mut out);
        let row = out
            .iter()
            .find(|e| e.target == PaletteTarget::Builtin(crate::command::CommandId::EndWorkspace))
            .expect("listed");
        assert_eq!(row.label, "End Workspace");
    }

    /// Runs `draw` in a 40-point bar across the top of `ui`, clipped to it
    /// as the tab bar's panel clips the picker.
    fn in_top_bar(ui: &mut Ui, draw: impl FnOnce(&mut Ui)) {
        let bar =
            egui::Rect::from_min_size(ui.max_rect().min, egui::vec2(ui.max_rect().width(), 40.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(bar), |ui| {
            ui.set_clip_rect(bar);
            draw(ui);
        });
    }

    /// Draws the picker for `entries` (this window's workspace named
    /// `name` until listed) at the start of a bar across the top of `ui`,
    /// as wide as [`workspace_switcher_width`] and a tab high, as the tab
    /// bar places it. Returns the command it gave.
    fn picker_in_bar(
        ui: &mut Ui,
        entries: &[SwitcherEntry],
        name: &str,
        colors: &ChromeColors,
    ) -> Option<Command> {
        let bindings = default_bindings();
        let facts = WindowFacts {
            bindings: &bindings,
            workspaces: entries,
            workspace: Some(id(1)),
            key_target: Some(TerminalId::from(7)),
            has_workspace: true,
            ..WindowFacts::empty()
        };
        let mut picked = None;
        in_top_bar(ui, |ui| {
            let bar = ui.clip_rect();
            let width = workspace_switcher_width(ui, picker_name(entries, name));
            let rect = Rect::from_min_size(
                bar.min + egui::vec2(8.0, 4.0),
                egui::vec2(width, crate::tabs::TAB_H),
            );
            picked = workspace_switcher(
                ui,
                rect,
                bar,
                &facts,
                name,
                colors,
                super::PickerMoves::default(),
            );
        });
        picked
    }

    /// What the picker painted in one frame.
    #[derive(Debug, Default)]
    struct Painted {
        /// Each filled rect: its rect, fill, border and corner radius.
        fills: Vec<(Rect, egui::Color32, egui::Stroke, egui::CornerRadius)>,
        /// Each text: what it says and its colour.
        texts: Vec<(String, egui::Color32)>,
    }

    /// The colour a text shape is painted in.
    fn painted_color(t: &egui::epaint::TextShape) -> egui::Color32 {
        t.override_text_color.unwrap_or_else(|| {
            let own = t.galley.job.sections[0].format.color;
            if own == egui::Color32::PLACEHOLDER {
                t.fallback_color
            } else {
                own
            }
        })
    }

    /// What the picker (here, named `name`, with two other workspaces)
    /// paints at rest, under the pointer, and open (clicked, then the
    /// pointer moved off it along the bar): the shapes inside its rect.
    fn picker_states(name: &str) -> [Painted; 3] {
        let colors = crate::chrome::chrome_colors(&witty_config::ColorScheme::default());
        let mut entries = three();
        entries[0].name = name.to_owned();
        let mut h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
        let mut frame = |events: Vec<egui::Event>| {
            h.frame(events, |ui| {
                crate::chrome::apply_style_to(ui.style_mut(), &colors);
                let _ = picker_in_bar(ui, &entries, "main", &colors);
            })
        };
        for _ in 0..2 {
            frame(Vec::new());
        }
        let first = frame(Vec::new());
        let picker = first
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.fill == colors.picker => Some(r.rect),
                _ => None,
            })
            .expect("the picker is filled at rest");
        let inside = |drawn: &crate::test_frame::Drawn| {
            let mut p = Painted::default();
            for s in &drawn.shapes {
                if !picker
                    .expand(1.0)
                    .contains_rect(s.shape.visual_bounding_rect())
                {
                    continue;
                }
                match &s.shape {
                    egui::Shape::Rect(r) if r.fill != egui::Color32::TRANSPARENT => {
                        p.fills.push((r.rect, r.fill, r.stroke, r.corner_radius));
                    }
                    egui::Shape::Text(t) => {
                        p.texts.push((t.galley.text().to_owned(), painted_color(t)));
                    }
                    _ => {}
                }
            }
            p
        };
        let rest = inside(&first);
        let at = picker.center();
        frame(vec![egui::Event::PointerMoved(at)]);
        let hovered = inside(&frame(Vec::new()));
        frame(crate::test_events::click_at(at));
        frame(vec![egui::Event::PointerMoved(
            picker.right_center() + egui::vec2(300.0, 0.0),
        )]);
        for _ in 0..2 {
            frame(Vec::new());
        }
        let open = inside(&frame(Vec::new()));
        assert!(
            egui::Popup::is_any_open(&h.ctx),
            "the click opened the picker's list"
        );
        [rest, hovered, open]
    }

    #[test]
    fn a_long_list_opens_at_this_windows_workspace_wherever_it_was_scrolled_to() {
        let colors = crate::chrome::chrome_colors(&witty_config::ColorScheme::default());
        for (here, other_end) in [(1, -4000.0), (30, 4000.0)] {
            let entries: Vec<_> = (1..=40)
                .map(|n| entry(n, &format!("place {n}"), n == here, false))
                .collect();
            let name = format!("place {here}");
            let mut h = HeadlessUi::new(egui::vec2(800.0, 300.0));
            let mut frames = |events: Vec<egui::Event>| {
                let mut events = Some(events);
                let mut drawn = None;
                for _ in 0..30 {
                    drawn = Some(h.frame(events.take().unwrap_or_default(), |ui| {
                        crate::chrome::apply_style_to(ui.style_mut(), &colors);
                        let _ = picker_in_bar(ui, &entries, "main", &colors);
                    }));
                }
                drawn.expect("a frame")
            };
            let in_list = |drawn: &crate::test_frame::Drawn| {
                drawn.shapes.iter().any(|s| {
                    matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == name
                        && t.pos.y > 40.0
                        && s.clip_rect.y_range().contains(t.pos.y + t.galley.size().y))
                })
            };
            let picker = frames(Vec::new()).text_rect(&name).center();
            for opening in 0..2 {
                frames(vec![egui::Event::PointerMoved(picker)]);
                let open = frames(crate::test_events::click_at(picker));
                assert!(in_list(&open), "{name}, opening {opening}");
                frames(vec![egui::Event::PointerMoved(
                    picker + egui::vec2(0.0, 80.0),
                )]);
                let away = frames(vec![egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, other_end),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                    modifiers: egui::Modifiers::NONE,
                }]);
                assert!(!in_list(&away), "{name} is scrolled out of view");
                frames(vec![egui::Event::PointerMoved(picker)]);
                frames(crate::test_events::click_at(picker));
            }
        }
    }

    #[test]
    fn the_picker_rests_raised_and_bordered() {
        let colors = crate::chrome::chrome_colors(&witty_config::ColorScheme::default());
        let edge = egui::Stroke::new(1.0, colors.picker_edge);
        let corners = egui::CornerRadius::same(4);
        let [rest, hovered, open] = picker_states("witty");
        for (state, painted, fill) in [
            ("at rest", &rest, colors.picker),
            ("hovered", &hovered, colors.picker_hover),
            ("open", &open, colors.picker_hover),
        ] {
            let fills: Vec<_> = painted.fills.iter().map(|f| (f.1, f.2, f.3)).collect();
            assert_eq!(
                fills,
                vec![(fill, edge, corners)],
                "{state}: one filled, bordered rect with squarer corners"
            );
            let texts: Vec<&str> = painted.texts.iter().map(|t| t.0.as_str()).collect();
            assert_eq!(
                texts,
                ["witty", "\u{25be}"],
                "{state}: the name, then the arrow"
            );
            for (text, color) in &painted.texts {
                assert_eq!(
                    *color, colors.strong,
                    "{state}: {text:?} is painted in `strong`, the text guarded on the picker"
                );
            }
        }
        // The name uses the interface's medium weight.
        let mut h = HeadlessUi::new(egui::vec2(800.0, 200.0));
        let entries = three();
        let mut drawn = h.frame(Vec::new(), |ui| {
            let _ = picker_in_bar(ui, &entries, "main", &colors);
        });
        for _ in 0..2 {
            drawn = h.frame(Vec::new(), |ui| {
                let _ = picker_in_bar(ui, &entries, "main", &colors);
            });
        }
        let family = drawn
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "witty" => {
                    Some(t.galley.job.sections[0].format.font_id.family.clone())
                }
                _ => None,
            })
            .expect("the name is drawn");
        assert_eq!(family, egui::FontFamily::Name(crate::chrome::MEDIUM.into()));
    }

    #[test]
    fn a_long_workspace_name_is_capped() {
        let long: String = "a long workspace name ".chars().cycle().take(120).collect();
        let h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
        let mut width = 0.0;
        let mut out = h.ctx.run_ui(egui::RawInput::default(), |ui| {
            width = workspace_switcher_width(ui, &long);
        });
        out.textures_delta.clear();
        assert_eq!(width, PICKER_MAX_W, "the picker's width stops at the cap");
        let states = picker_states(&long);
        let rect = states[0].fills[0].0;
        assert!(
            (rect.width() - PICKER_MAX_W).abs() < 0.5,
            "the picker is drawn at the cap: {rect:?}"
        );
        for (state, painted) in ["at rest", "hovered", "open"].iter().zip(&states) {
            assert_eq!(
                painted.fills.iter().map(|f| f.0).collect::<Vec<_>>(),
                vec![rect],
                "{state}: the picker keeps its rect"
            );
            let name = &painted.texts[0].0;
            assert!(
                name.ends_with('\u{2026}') && name.len() < long.len(),
                "{state}: the name is cut with an ellipsis: {name:?}"
            );
        }
    }

    #[test]
    fn the_picker_is_as_wide_as_its_name_and_arrow() {
        // The padding at each end, the name, a gap, then the arrow: no
        // glyph before the name.
        let h = HeadlessUi::new(egui::vec2(800.0, 200.0));
        let mut got = (0.0, 0.0);
        // The first frame installs the fonts.
        let mut out = h.ctx.run_ui(egui::RawInput::default(), |_| {});
        out.textures_delta.clear();
        let mut out = h.ctx.run_ui(egui::RawInput::default(), |ui| {
            let font = picker_font(ui);
            let w = |c| crate::tabs::char_width(ui, c, &font);
            let name: f32 = "witty".chars().map(w).sum();
            got = (
                workspace_switcher_width(ui, "witty"),
                2.0 * PICKER_PAD + name + PICKER_GAP + w(PICKER_ARROW),
            );
        });
        out.textures_delta.clear();
        assert!((got.0 - got.1).abs() < 0.01, "{got:?}");
    }

    #[test]
    fn the_switcher_is_a_combo_box_for_assistive_technology() {
        let colors = crate::chrome::chrome_colors(&witty_config::ColorScheme::default());
        let entries = three();
        let h = HeadlessUi::new(egui::vec2(800.0, 600.0));
        h.ctx.enable_accesskit();
        let mut out = egui::FullOutput::default();
        for _ in 0..2 {
            out = h.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen)),
                    ..Default::default()
                },
                |ui| {
                    let _ = picker_in_bar(ui, &entries, "main", &colors);
                },
            );
            out.textures_delta.clear();
        }
        let combos: Vec<Option<String>> = out
            .platform_output
            .accesskit_update
            .iter()
            .flat_map(|u| &u.nodes)
            .filter(|(_, n)| n.role() == egui::accesskit::Role::ComboBox)
            .map(|(_, n)| n.value().map(str::to_owned))
            .collect();
        assert_eq!(combos, [Some("witty".to_owned())]);
    }

    #[test]
    fn the_switcher_and_its_rows_have_names_and_roles_for_assistive_technology() {
        use egui::accesskit::{Node, Role};
        let mut h = HeadlessUi::new(egui::vec2(800.0, 600.0));
        h.ctx.enable_accesskit();
        let mut nodes = Vec::new();
        let (drawn, _) = switcher_frame(&mut h, Vec::new());
        let at = drawn.text_rect("witty").center();
        let over = vec![egui::Event::PointerMoved(at)];
        for events in [
            over,
            crate::test_events::click_at(at),
            Vec::new(),
            Vec::new(),
        ] {
            nodes = switcher_frame(&mut h, events).0.nodes;
        }
        let named = |role: Role| -> Vec<(&str, Option<bool>)> {
            let of_role = nodes.iter().filter(|n: &&Node| n.role() == role);
            of_role
                .map(|n| (n.label().unwrap_or_default(), n.is_selected()))
                .collect()
        };
        assert_eq!(named(Role::ComboBox), [("Workspace", None)]);
        assert_eq!(named(Role::ListBox), [("Workspaces", None)]);
        let rows = named(Role::ListBoxOption);
        for row in [
            ("witty", Some(true)),
            ("notes (in another window)", Some(false)),
            ("scratch", Some(false)),
            ("Git Client", Some(false)),
        ] {
            assert!(rows.contains(&row), "{row:?} of {rows:?}");
        }
    }

    /// A headless frame drawing the switcher over [`three`] with `events`:
    /// what it drew, and the command it gave.
    fn switcher_frame(
        h: &mut HeadlessUi,
        events: Vec<egui::Event>,
    ) -> (crate::test_frame::Drawn, Option<Command>) {
        let colors = crate::chrome::chrome_colors(&witty_config::ColorScheme::default());
        let entries = three();
        let mut picked = None;
        let drawn = h.frame(events, |ui| {
            crate::chrome::apply_style_to(ui.style_mut(), &colors);
            picked = picker_in_bar(ui, &entries, "main", &colors);
        });
        (drawn, picked)
    }

    /// Clicks the switcher open, then the row `row`: the command the click
    /// gave, and whether a list is still open after it.
    fn pick_row(row: &str) -> (Option<Command>, bool) {
        let mut h = HeadlessUi::new(egui::vec2(800.0, 600.0));
        let (mut drawn, _) = switcher_frame(&mut h, Vec::new());
        for _ in 0..2 {
            drawn = switcher_frame(&mut h, Vec::new()).0;
        }
        let at = drawn.text_rect("witty").center();
        switcher_frame(&mut h, vec![egui::Event::PointerMoved(at)]);
        switcher_frame(&mut h, crate::test_events::click_at(at));
        for _ in 0..2 {
            drawn = switcher_frame(&mut h, Vec::new()).0;
        }
        let at = drawn.text_rect(row).center();
        switcher_frame(&mut h, vec![egui::Event::PointerMoved(at)]);
        let (_, picked) = switcher_frame(&mut h, crate::test_events::click_at(at));
        switcher_frame(&mut h, Vec::new());
        (picked, egui::Popup::is_any_open(&h.ctx))
    }

    /// The switcher over `entries` with its list open.
    fn open_list(entries: &[SwitcherEntry]) -> crate::test_frame::Drawn {
        let colors = crate::chrome::chrome_colors(&witty_config::ColorScheme::default());
        let mut h = HeadlessUi::new(egui::vec2(800.0, 600.0));
        // A second a frame: the list has faded in by the last one.
        let mut time = 0.0;
        let mut frame = |events| {
            time += 1.0;
            h.frame_at(time, events, |ui| {
                crate::chrome::apply_style_to(ui.style_mut(), &colors);
                let _ = picker_in_bar(ui, entries, "main", &colors);
            })
        };
        for _ in 0..2 {
            frame(Vec::new());
        }
        let at = frame(Vec::new()).text_rect("witty").center();
        frame(vec![egui::Event::PointerMoved(at)]);
        frame(crate::test_events::click_at(at));
        for _ in 0..2 {
            frame(Vec::new());
        }
        frame(Vec::new())
    }

    /// The centres of the Needs you dots drawn.
    fn dots(drawn: &crate::test_frame::Drawn) -> Vec<egui::Pos2> {
        let circle = |s: &egui::epaint::ClippedShape| match &s.shape {
            egui::Shape::Circle(c) if c.fill == crate::status::colours::NEEDS_YOU => Some(c.center),
            _ => None,
        };
        drawn.shapes.iter().filter_map(circle).collect()
    }

    #[test]
    fn the_list_groups_its_commands_under_the_workspaces() {
        let drawn = open_list(&three());
        let rows = [
            "scratch",
            "Workspace Manager…",
            "Git Client",
            "File Browser",
            "New Workspace…",
            "End Workspace…",
        ]
        .map(|row| drawn.text_rect(row));
        let gaps: Vec<f32> = rows.windows(2).map(|w| w[1].top() - w[0].top()).collect();
        assert!(gaps.iter().all(|g| *g > 0.0), "in this order: {gaps:?}");
        // A divider is more room: before the first group and between the two.
        let row = gaps[1];
        let divided: Vec<bool> = gaps.iter().map(|g| *g > row + 2.0).collect();
        assert_eq!(divided, [true, false, false, true, false], "{gaps:?}");
        let left = rows[0].left();
        assert!(
            rows.iter().all(|r| (r.left() - left).abs() < 0.5),
            "one left edge: {rows:?}"
        );
    }

    #[test]
    fn a_workspace_that_needs_you_has_a_dot_and_moves_nothing() {
        let quiet = open_list(&three());
        assert_eq!(dots(&quiet), Vec::<egui::Pos2>::new());
        let mut entries = three();
        entries[0].needs_you = 1;
        entries[2].needs_you = 2;
        let asking = open_list(&entries);
        // The last "witty" drawn is the list's row; the first is the picker's name.
        let row = |d: &crate::test_frame::Drawn, name: &str| {
            let text = |s: &egui::epaint::ClippedShape| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == name => {
                    Some(Rect::from_min_size(t.pos, t.galley.size()))
                }
                _ => None,
            };
            d.shapes.iter().filter_map(text).next_back()
        };
        let marks = dots(&asking);
        assert_eq!(marks.len(), 2, "{marks:?}");
        for (dot, name) in marks.iter().zip(["witty", "scratch"]) {
            let text = row(&asking, name).expect("the row is drawn");
            assert!(
                (dot.y - text.center().y).abs() < 1.5,
                "{name}: {dot:?} {text:?}"
            );
            assert!(dot.x < text.left(), "{name}: before the name");
        }
        for name in [
            "witty",
            "notes (in another window)",
            "scratch",
            "Git Client",
        ] {
            assert_eq!(row(&asking, name), row(&quiet, name), "{name}");
        }
    }

    #[test]
    fn a_row_that_needs_you_says_so_to_assistive_technology() {
        let mut h = HeadlessUi::new(egui::vec2(400.0, 200.0));
        h.ctx.enable_accesskit();
        let mut drawn = crate::test_frame::Drawn::default();
        for _ in 0..2 {
            drawn = h.frame(Vec::new(), |ui| {
                let _ = list_row(ui, true, "api", 2);
                let _ = list_row(ui, false, "notes", 0);
            });
        }
        let mut labels: Vec<&str> = drawn.labels.iter().map(|l| l.0.as_str()).collect();
        labels.sort_unstable();
        assert_eq!(labels, ["api, 2 terminals need you", "notes"]);
    }

    #[test]
    fn a_row_s_words_say_how_many_need_you() {
        let mut e = entry(1, "api", true, false);
        assert_eq!(needs_you_words(e.needs_you), None);
        e.needs_you = 1;
        assert_eq!(
            needs_you_words(e.needs_you).as_deref(),
            Some("1 terminal needs you")
        );
        assert_eq!(needs_you_words(2).as_deref(), Some("2 terminals need you"));
    }

    #[test]
    fn a_row_picked_in_the_switcher_gives_its_command_and_closes_the_list() {
        for (row, want) in [
            ("scratch", Command::OpenWorkspace(id(3))),
            ("notes (in another window)", Command::OpenWorkspace(id(2))),
            ("Git Client", Command::OpenGit(Some(TerminalId::from(7)))),
            (
                "File Browser",
                Command::FileBrowser(Some(TerminalId::from(7))),
            ),
            ("New Workspace…", Command::NewWorkspace),
            ("Workspace Manager…", Command::WorkspaceManager),
            ("End Workspace\u{2026}", Command::EndWorkspace(id(1))),
        ] {
            assert_eq!(pick_row(row), (Some(want), false), "{row}");
        }
    }
}
