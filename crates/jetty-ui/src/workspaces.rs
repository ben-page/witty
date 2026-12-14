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
    Align2, CornerRadius, Id, Popup, PopupCloseBehavior, Rect, RectAlign, Role, ScrollArea, Sense,
    Stroke, StrokeKind, TextStyle, TextWrapMode, Ui, WidgetInfo, pos2,
};
use jetty_config::{Settings, WindowMode};
use jetty_protocol::{
    AttachTo, ClientMsg, ClientPrefs, LaunchSpec, TerminalId, WindowModeView, WireName,
    WorkspaceId, WorkspaceSummary,
};

use crate::chrome::ChromeColors;
use crate::command::{Command, SwitcherEntry, WindowFacts, WorkspaceChoice};
use crate::elide::short_name;
use crate::menus::opens_upward;
use crate::palette::{PaletteEntry, PaletteRow, PaletteSource, PaletteTarget};

/// Shown when window mode is "one workspace per window" and the chosen
/// workspace is already shown by another window.
pub const IN_ANOTHER_WINDOW: &str = "That workspace is open in another window.";

/// The entries for the server's workspace list, in the server's order;
/// `current` is the workspace this window shows (`None` before it is known).
#[must_use]
pub fn switcher_entries(
    list: &[WorkspaceSummary],
    current: Option<WorkspaceId>,
) -> Vec<SwitcherEntry> {
    list.iter()
        .map(|w| {
            let here = current == Some(w.id);
            SwitcherEntry {
                id: w.id,
                name: w.name.to_string(),
                here,
                elsewhere: w.shown && !here,
            }
        })
        .collect()
}

/// An entry's text: its name cut to
/// `NAME_COLUMNS`, marked when another window
/// shows it.
#[must_use]
pub fn entry_label(e: &SwitcherEntry) -> Cow<'_, str> {
    let name = short_name(&e.name);
    if e.elsewhere {
        Cow::Owned(format!("{name} (in another window)"))
    } else {
        name
    }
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
    /// Show this notice.
    Notice(&'static str),
    /// Nothing to do.
    Nothing,
}

/// What choosing workspace `id` does. This window's workspace, or one no
/// longer in `entries`: nothing. Switcher and single window mode: this window
/// shows it (one shown elsewhere is swapped by the server). Window mode: a
/// window opens for a detached one; one shown elsewhere gets
/// [`IN_ANOTHER_WINDOW`].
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
    if mode.switches() {
        WorkspaceOutcome::Send(ClientMsg::SwitchWorkspace {
            to: AttachTo::Workspace(id),
            launch: None,
        })
    } else if entry.elsewhere {
        WorkspaceOutcome::Notice(IN_ANOTHER_WINDOW)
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
/// accepts ([`MAX_TITLE`](jetty_protocol::MAX_TITLE) chars). Empty means "no name".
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
/// The workspace glyph before the picker's name: ▦, a square of panes.
/// Inter lacks it; Hack, among the medium family's fallbacks
/// ([`crate::chrome::fonts`]), has it.
pub(crate) const WORKSPACE_GLYPH: char = '\u{25A6}';
/// The arrow after the picker's name.
const PICKER_ARROW: char = '\u{25BE}';
/// The room inside each end of the picker, in points.
const PICKER_PAD: f32 = 10.0;
/// The room between the picker's glyph, name and arrow, in points.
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

/// The picker's font: the chrome's semibold, Inter Medium, at the `Button`
/// size (the glyph and the arrow come from its fallbacks).
fn picker_font(ui: &Ui) -> egui::FontId {
    crate::chrome::medium(TextStyle::Button.resolve(ui.style()).size)
}

/// The picker's width less its name's: the padding, the glyph, the arrow
/// and the gaps between them, in `font`.
fn picker_frame_w(ui: &Ui, font: &egui::FontId) -> f32 {
    let glyph = crate::tabs::char_width(ui, WORKSPACE_GLYPH, font);
    let arrow = crate::tabs::char_width(ui, PICKER_ARROW, font);
    2.0 * PICKER_PAD + glyph + 2.0 * PICKER_GAP + arrow
}

/// The workspace picker's width for the shown name `name` (see
/// [`picker_name`]): the glyph, the name and the arrow with their padding,
/// at most [`PICKER_MAX_W`]. It follows the name only, so hovering or
/// opening the picker never changes it. Each character is measured as the
/// cut measures it ([`crate::elide::elide_into`]); none is laid out.
#[must_use]
pub fn workspace_switcher_width(ui: &Ui, name: &str) -> f32 {
    let font = picker_font(ui);
    let mut width = picker_frame_w(ui, &font);
    for c in name.chars() {
        width += crate::tabs::char_width(ui, c, &font);
        if width >= PICKER_MAX_W {
            return PICKER_MAX_W;
        }
    }
    width
}

/// The workspace picker, drawn into `rect` (as wide as
/// [`workspace_switcher_width`] and a tab high, at the start of the tab
/// bar's first row): this window's workspace, listing every workspace and
/// New Workspace. `name` is shown while this window's workspace is not in
/// `entries` (see [`picker_name`]). Returns the command picked this frame,
/// if any.
///
/// A raised button: filled in `picker` and bordered in `picker_edge`, with
/// squarer corners than a tab's ([`PICKER_RADIUS`]); `picker_hover` under
/// the pointer and while its list is open, a change of colour only. The
/// workspace glyph, the name in the chrome's semibold (cut with "…" to the
/// room left) and the arrow are drawn in `strong`, the text the colour
/// roles keep readable on both fills.
///
/// Its list opens clear of the tabs ([`ListOpening`]), from `bar`, the tab
/// bar's rect, its frame included.
pub fn workspace_switcher(
    ui: &mut Ui,
    rect: Rect,
    bar: Rect,
    entries: &[SwitcherEntry],
    name: &str,
    colors: &ChromeColors,
) -> Option<Command> {
    let current = picker_name(entries, name);
    let popup = crate::chrome::menu_styles(ui.ctx(), colors).popup;
    let opening = ListOpening::of(bar, ui.ctx().content_rect());
    // One picker per window: an id that does not follow where the bar puts
    // it (inside Wrap style's rows, beside Scroll style's), so a change of
    // tab style keeps its list.
    let id = Id::unique("jetty-workspace-switcher");
    let list_id = id.with("popup");
    let open = Popup::is_id_open(ui.ctx(), list_id);
    let button = ui.interact(rect, id, Sense::click());
    paint_picker(ui, rect, current, button.hovered() || open, colors);
    button.widget_info(|| {
        let mut info = WidgetInfo::new(Role::ComboBox);
        info.enabled = ui.is_enabled();
        info.current_text_value = Some(current.to_owned());
        info
    });
    let max_height = ui.spacing().combo_height;
    let mut picked = None;
    let shown = Popup::menu(&button)
        .id(list_id)
        .anchor(opening.anchor(button.rect))
        .align(opening.align())
        // Only where `opening` puts it: egui's alternatives would put a
        // list that does not fit over the bar.
        .align_alternatives(&[])
        .width(button.rect.width())
        .close_behavior(PopupCloseBehavior::CloseOnClick)
        .style(popup)
        .show(|ui| {
            ui.set_min_width(ui.available_width());
            let frame = egui::Frame::popup(ui.style()).total_margin().sum().y;
            let height = opening.max_height(max_height, frame);
            ScrollArea::vertical()
                .max_height(height)
                // egui would otherwise keep a scrolled list at least 64
                // points tall, past the room beside the bar.
                .min_scrolled_height(height)
                .show(ui, |ui| {
                    // A row is as wide as its text, as in egui's
                    // ComboBox, so the list may be wider than the button.
                    ui.style_mut().wrap_mode = Some(TextWrapMode::Extend);
                    switcher_rows(ui, entries, &mut picked);
                });
        });
    if shown.is_some() {
        ui.ctx().accesskit_node_builder(list_id, |node| {
            node.set_role(egui::accesskit::Role::ListBox);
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
    let font = picker_font(ui);
    let glyph_w = crate::tabs::char_width(ui, WORKSPACE_GLYPH, &font);
    // The name's room: what the width left it. Half a point more, so a
    // name the width was measured for whole is not cut by a rounding
    // difference between the two sums.
    let room = rect.width() - picker_frame_w(ui, &font) + 0.5;
    let mut shown = String::new();
    crate::elide::elide_into(
        name,
        room,
        |c| crate::tabs::char_width(ui, c, &font),
        &mut shown,
    );
    let (left, y) = (rect.left() + PICKER_PAD, rect.center().y);
    let ink = colors.strong;
    painter.text(
        pos2(left, y),
        Align2::LEFT_CENTER,
        WORKSPACE_GLYPH,
        font.clone(),
        ink,
    );
    painter.text(
        pos2(left + glyph_w + PICKER_GAP, y),
        Align2::LEFT_CENTER,
        shown,
        font.clone(),
        ink,
    );
    painter.text(
        pos2(rect.right() - PICKER_PAD, y),
        Align2::RIGHT_CENTER,
        PICKER_ARROW,
        font,
        ink,
    );
}

/// The switcher list's rows: every workspace (this window's selected),
/// then New Workspace… and, when this window's workspace is listed, End
/// Workspace…; the one clicked sets `picked`.
fn switcher_rows(ui: &mut Ui, entries: &[SwitcherEntry], picked: &mut Option<Command>) {
    for e in entries {
        if ui.selectable_label(e.here, entry_label(e)).clicked() {
            *picked = Some(Command::OpenWorkspace(e.id));
        }
    }
    ui.separator();
    if ui.selectable_label(false, "New Workspace…").clicked() {
        *picked = Some(Command::NewWorkspace);
    }
    if let Some(here) = entries.iter().find(|e| e.here)
        && ui
            .selectable_label(false, "End Workspace\u{2026}")
            .clicked()
    {
        *picked = Some(Command::EndWorkspace(here.id));
    }
}

/// Where the switcher's list opens from the tab bar: from a bar in the
/// window's upper half, downward with its top on the bar's bottom edge;
/// from one in the lower half ([`opens_upward`]), upward with its bottom on
/// the bar's top edge, so it covers neither the tabs nor a bottom menu bar
/// under the bar. Its left edge is the button's either way.
#[derive(Clone, Copy, Debug)]
struct ListOpening {
    /// The tab bar's rect, its frame included.
    bar: Rect,
    /// Whether the list opens upward.
    upward: bool,
    /// The room between the bar and the window's edge on the list's side.
    room: f32,
}

impl ListOpening {
    /// The opening from the tab bar `bar` in `window`, its room running to
    /// the window's edge on the list's side, so the list keeps clear of the
    /// tabs, though in a window under about 280 points tall with many
    /// workspaces a list opening toward a menu bar at the far edge (tabs at
    /// the top and menus at the bottom, or the reverse) can cover it.
    fn of(bar: Rect, window: Rect) -> Self {
        let upward = opens_upward(bar, window);
        let room = if upward {
            bar.min.y - window.min.y
        } else {
            window.max.y - bar.max.y
        };
        Self { bar, upward, room }
    }

    /// The rect the list opens against: the button's, stretched to the
    /// bar's edge on the list's side.
    fn anchor(self, button: Rect) -> Rect {
        if self.upward {
            Rect::from_min_max(egui::pos2(button.min.x, self.bar.min.y), button.max)
        } else {
            Rect::from_min_max(button.min, egui::pos2(button.max.x, self.bar.max.y))
        }
    }

    /// How the list is aligned to [`Self::anchor`]: on its top edge or
    /// below its bottom edge, left edges together.
    fn align(self) -> RectAlign {
        if self.upward {
            RectAlign::TOP_START
        } else {
            RectAlign::BOTTOM_START
        }
    }

    /// The tallest the list's rows may be before they scroll: `cap`, and no
    /// more than the room beside the bar less the list's `frame` (its
    /// margins and edge).
    fn max_height(self, cap: f32, frame: f32) -> f32 {
        cap.min(self.room - frame).max(0.0)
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
        out.extend(others().map(|e| PaletteEntry {
            label: format!("Switch to Workspace: {}", short_name(&e.name)),
            keywords: keywords("workspace", &e.name),
            shortcut: None,
            target: PaletteTarget::Command(Command::OpenWorkspace(e.id)),
        }));
        if facts.movable_tab().is_some() {
            out.extend(others().map(|e| PaletteEntry {
                label: format!("Move Tab to Workspace: {}", short_name(&e.name)),
                keywords: keywords("workspace", &e.name),
                shortcut: None,
                target: PaletteTarget::Deferred(PaletteRow::MoveTab(WorkspaceChoice::Existing(
                    e.id,
                ))),
            }));
        }
        if facts.movable_pane().is_some() {
            out.extend(others().map(|e| PaletteEntry {
                label: format!("Move Pane to Workspace: {}", short_name(&e.name)),
                keywords: keywords("workspace terminal", &e.name),
                shortcut: None,
                target: PaletteTarget::Deferred(PaletteRow::MovePane(WorkspaceChoice::Existing(
                    e.id,
                ))),
            }));
        }
    }
}

/// A palette row's `words`, then `name` when its label shows it cut.
fn keywords(words: &str, name: &str) -> String {
    match short_name(name) {
        Cow::Borrowed(_) => words.to_owned(),
        Cow::Owned(_) => format!("{words} {name}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_frame::HeadlessUi;
    use jetty_config::default_bindings;
    use jetty_protocol::{LaunchCwd, MAX_TITLE, TabId, TabView};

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
        s.name = jetty_protocol::WireChars::cut(name);
        s.shown = shown;
        s
    }

    fn entry(n: u64, name: &str, here: bool, elsewhere: bool) -> SwitcherEntry {
        SwitcherEntry {
            id: id(n),
            name: name.to_owned(),
            here,
            elsewhere,
        }
    }

    /// Workspace 1 is here, 2 is in another window, 3 is detached.
    fn three() -> Vec<SwitcherEntry> {
        vec![
            entry(1, "jetty", true, false),
            entry(2, "notes", false, true),
            entry(3, "scratch", false, false),
        ]
    }

    #[test]
    fn switcher_marks_here_and_elsewhere() {
        let list = vec![
            summary(3, "scratch", false),
            summary(1, "jetty", true),
            summary(2, "notes", true),
        ];
        assert_eq!(
            switcher_entries(&list, Some(id(1))),
            vec![
                entry(3, "scratch", false, false),
                entry(1, "jetty", true, false),
                entry(2, "notes", false, true),
            ]
        );
        // Before this window's workspace is known, nothing is here.
        let none = switcher_entries(&list, None);
        assert!(none.iter().all(|e| !e.here));
        assert_eq!(none.iter().filter(|e| e.elsewhere).count(), 2);
        assert_eq!(entry_label(&three()[1]), "notes (in another window)");
        assert_eq!(entry_label(&three()[2]), "scratch");
    }

    #[test]
    fn a_long_name_is_cut_in_lists_and_palette_rows_but_still_found() {
        let long = format!("{}tail", "w".repeat(60));
        let cut = format!("{}…", "w".repeat(47));
        let entries = vec![entry(1, "jetty", true, false), entry(2, &long, false, true)];
        assert_eq!(
            entry_label(&entries[1]),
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
    fn open_in_switcher_mode_sends_switch() {
        for n in [2, 3] {
            assert_eq!(
                open_workspace(WindowMode::Switcher, id(n), &three()),
                WorkspaceOutcome::Send(ClientMsg::SwitchWorkspace {
                    to: AttachTo::Workspace(id(n)),
                    launch: None,
                })
            );
        }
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
    fn open_in_window_mode_names_another_window() {
        assert_eq!(
            open_workspace(WindowMode::Window, id(2), &three()),
            WorkspaceOutcome::Notice(IN_ANOTHER_WINDOW)
        );
        assert_eq!(
            IN_ANOTHER_WINDOW,
            "That workspace is open in another window."
        );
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
            rename_message(id(2), "jetty", "  notes \n"),
            Some(ClientMsg::RenameWorkspace {
                workspace: id(2),
                name: jetty_protocol::WireName::try_new("notes".to_owned())
                    .expect("within the cap"),
            })
        );
        assert_eq!(rename_message(id(2), "jetty", ""), None);
        assert_eq!(rename_message(id(2), "jetty", " \t "), None);
        // Cut to what the server accepts.
        let long = "é".repeat(MAX_TITLE + 10);
        let Some(ClientMsg::RenameWorkspace { name, .. }) = rename_message(id(2), "jetty", &long)
        else {
            panic!("a long name is still a rename");
        };
        assert_eq!(name.chars().count(), MAX_TITLE);
    }

    #[test]
    fn rename_message_skips_an_unchanged_name() {
        // Confirming the dialog as opened must not mark the workspace
        // renamed (the server would then never name it after its repo).
        assert_eq!(rename_message(id(2), "jetty", "jetty"), None);
        assert_eq!(rename_message(id(2), "jetty", "  jetty "), None);
        assert!(rename_message(id(2), "jetty", "Jetty").is_some());
    }

    #[test]
    fn prefs_follow_settings() {
        let mut s = Settings::default();
        assert_eq!(prefs_of(&s), ClientPrefs::default());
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
                ("Move Tab to Workspace: notes".to_owned(), mv(2)),
                ("Move Tab to Workspace: scratch".to_owned(), mv(3)),
            ]
        );
        // No tab, nothing to move.
        assert_eq!(palette_rows(None).len(), 2);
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
        // Only one tab is left: it cannot move.
        let one = [tab(1)];
        let alone = facts_at_pick(&one, Some(pane));
        assert_eq!(
            PaletteTarget::Deferred(PaletteRow::MoveTab(to)).resolve(&alone),
            None
        );
    }

    #[test]
    fn a_window_with_one_tab_lists_no_move_tab_rows() {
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
        assert!(out.iter().all(|e| !e.label.starts_with("Move Tab")));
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
        let mut picked = None;
        in_top_bar(ui, |ui| {
            let bar = ui.clip_rect();
            let width = workspace_switcher_width(ui, picker_name(entries, name));
            let rect = Rect::from_min_size(
                bar.min + egui::vec2(8.0, 4.0),
                egui::vec2(width, crate::tabs::TAB_H),
            );
            picked = workspace_switcher(ui, rect, bar, entries, name, colors);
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
        let colors = crate::chrome::chrome_colors(&jetty_config::ColorScheme::default());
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
    fn the_picker_rests_raised_and_bordered() {
        let colors = crate::chrome::chrome_colors(&jetty_config::ColorScheme::default());
        let edge = egui::Stroke::new(1.0, colors.picker_edge);
        let corners = egui::CornerRadius::same(4);
        let [rest, hovered, open] = picker_states("jetty");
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
                ["\u{25a6}", "jetty", "\u{25be}"],
                "{state}: the workspace glyph, the name, then the arrow"
            );
            for (text, color) in &painted.texts {
                assert_eq!(
                    *color, colors.strong,
                    "{state}: {text:?} is painted in `strong`, the text guarded on the picker"
                );
            }
        }
        // The name is in the chrome's semibold, Inter Medium.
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
                egui::Shape::Text(t) if t.galley.text() == "jetty" => {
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
            let name = &painted.texts[1].0;
            assert!(
                name.ends_with('\u{2026}') && name.len() < long.len(),
                "{state}: the name is cut with an ellipsis: {name:?}"
            );
        }
    }

    #[test]
    fn the_workspace_glyph_is_in_the_bundled_fonts() {
        let h = HeadlessUi::new(egui::vec2(200.0, 100.0));
        let mut out = h.ctx.run_ui(egui::RawInput::default(), |_| {});
        out.textures_delta.clear();
        let family = egui::FontFamily::Name(crate::chrome::MEDIUM.into());
        for c in [WORKSPACE_GLYPH, '\u{25be}'] {
            let fonts = h
                .ctx
                .fonts_mut(|f| f.characters(&family).get(&c).cloned())
                .unwrap_or_default();
            assert!(!fonts.is_empty(), "{c:?} is in a font of the medium family");
        }
    }

    #[test]
    fn the_switcher_is_a_combo_box_for_assistive_technology() {
        let colors = crate::chrome::chrome_colors(&jetty_config::ColorScheme::default());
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
        assert_eq!(combos, [Some("jetty".to_owned())]);
    }

    /// A headless frame drawing the switcher over [`three`] with `events`:
    /// what it drew, and the command it gave.
    fn switcher_frame(
        h: &mut HeadlessUi,
        events: Vec<egui::Event>,
    ) -> (crate::test_frame::Drawn, Option<Command>) {
        let colors = crate::chrome::chrome_colors(&jetty_config::ColorScheme::default());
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
        let at = drawn.text_rect("jetty").center();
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

    #[test]
    fn a_row_picked_in_the_switcher_gives_its_command_and_closes_the_list() {
        for (row, want) in [
            ("scratch", Command::OpenWorkspace(id(3))),
            ("notes (in another window)", Command::OpenWorkspace(id(2))),
            ("New Workspace…", Command::NewWorkspace),
            ("End Workspace\u{2026}", Command::EndWorkspace(id(1))),
        ] {
            assert_eq!(pick_row(row), (Some(want), false), "{row}");
        }
    }
}
