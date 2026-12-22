//! The tab bar: row layout (pure, tested) and the egui widget.
//!
//! Click selects a tab, a click on its × or a middle-click closes it, a
//! tab dropped on the bar
//! goes before or after the tab under the pointer on the nearest row by the
//! half hit, or last when dropped beside every row (see
//! [`crate::tab_drag::insert_index`]), right-click opens the tab menu,
//! "+ New" opens a new tab with the default profile, and "▾" beside it
//! lists the profiles (see [`crate::new_button`]; Wrap style draws the same
//! control with a bare "+" after the last tab instead, on the bottom row, the
//! only row that leaves room for it).
//! While a tab is dragged over the bar, it follows the pointer and the bar
//! opens an empty slot at the gap a drop would put it in (see
//! [`crate::tab_drag::flow`] and the `drag` module); over the bar's empty
//! space the slot opens last and the space is outlined.
//! A tab dragged out of the window carries a [`TabDrag`] payload; the app
//! decides what its release means (see [`crate::tab_drag`]).
//!
//! A lead ([`BarLead`], the workspace picker) may start row one: Wrap
//! style's row one then holds fewer tabs and later rows run under it; Scroll
//! style's row scrolls beside it.
//!
//! Scroll style keeps the All tabs picker just before "+ New". Its arrows
//! cover the ends of the strip only while that direction has more tabs.
//! Wrap style can shrink tabs by up to 15% to avoid a second row. Otherwise
//! each row before the last fills its space, favouring clipped text.
//! The preferred cap (`tabs.max_width_px`) includes padding, status slot, optional agent icon, repo dot,
//! title, branch label and close button. Its text room (the cap less
//! the fixed parts) goes to the title and the label whole when they fit;
//! else a part that needs at most half keeps its width and the other gets
//! the rest, or each gets half; then the title keeps at least the whole
//! text room of the narrowest longest tab, so it always shows a few
//! characters, and the label gets the rest. Each is cut to its room with
//! "…" (an empty title's "Terminal" too); a label with no room even for "…"
//! is left out and its room goes to the title (see `cache::split_room`).
//!
//! With `tabs.wheel_switches` on, a plain vertical wheel notch over the bar
//! selects the next tab (down) or the previous one (up), stopping at the
//! ends; the bar then scrolls only by Shift+wheel or a sideways scroll (see
//! `wheel_switch`).
//!
//! The bar's pieces are children: `cache` (what it keeps between frames and
//! measures, and the row split), `styles` (Scroll and Wrap style's rows),
//! `scroll` (edge arrows and All tabs), `tab` (one tab and its close button),
//! `tooltip` (workspace, terminal and Git details on hover), `drag`
//! (a tab being dragged) and `wheel` (the wheel's notches and the tab they
//! step to).

use std::collections::HashMap;
use std::hash::BuildHasher;

use egui::{Rect, TextStyle, Ui, vec2};
use witty_config::{RepoMarker, TabStyle};
use witty_protocol::{LayoutNode, TabId, TabView, TerminalId, TerminalView};

use crate::chrome::ChromeColors;
use crate::command::{Command, WindowFacts, tab_index};
use crate::context::TabDeco;
use crate::galley_cache::AtlasState;
use crate::new_button::NewShortcuts;
use crate::profiles::ProfileLabel;
use crate::status::{Marker, marker};
use styles::{draw_rows, empty_space, uncover};
pub(crate) use tab::{draw_marker, paint_agent_icon, paint_pill, paint_repo_marker};
use tab::{paint_tab, place_tab};
use wheel::TabWheel;

pub(crate) use cache::char_width;
#[cfg(test)]
pub use cache::tab_rows_into;

/// Tab height, in points.
pub(crate) const TAB_H: f32 = 32.0;
/// Horizontal padding inside a tab, left of the status slot.
const PAD: f32 = 14.0;
/// Gap after each tab, and after the lead.
pub(crate) const GAP: f32 = 4.0;
/// Corner radius of a tab.
pub(crate) const RADIUS: u8 = 7;
/// Width (and height) of the status slot, left of the title, on every tab.
const MARK_W: f32 = 14.0;
/// Width of the icon after the status slot, only on tabs showing one.
const ICON_W: f32 = 12.0;
/// Room before the title.
const MARK_GAP: f32 = 4.0;
/// Diameter of the repo dot.
const TINT_D: f32 = 6.0;
/// Width the repo dot reserves after the title and branch label in dot
/// mode, on every tab: a gap, then the dot.
const DOT_W: f32 = TINT_D + 8.0;
/// Thickness of the repo underline.
const UNDERLINE_H: f32 = 3.0;
/// Height of the strip along a tab's bottom edge that is the underline's
/// for its tooltip.
const UNDERLINE_HOVER: f32 = 8.0;
/// Side of the close button's square hit target.
const CLOSE_S: f32 = 22.0;
/// Room between the close button and what is left of it.
const CLOSE_GAP: f32 = 4.0;
/// The close button's inset from the tab's right edge: as far as from its
/// top and bottom.
const CLOSE_INSET: f32 = (TAB_H - CLOSE_S) / 2.0;

/// The drag-and-drop payload of a dragged tab. It names the tab, not its
/// index: the tab list can change before the release (see [`drop_command`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabDrag {
    /// The tab.
    pub tab: TabId,
}

/// What the tab bar reports for a frame.
pub struct TabBarResponse {
    /// The command the user gave the tab bar, if any.
    pub picked: Option<Command>,
}

/// Caller-owned buffers reused across frames: short titles, cut branch
/// labels and widths are recomputed only when the tabs' titles, branch
/// labels, icon presence, the font, the pixel density or the longest tab in effect change
/// ([`TabBarCache::refresh`] compares a cheap key: tab ids, title lengths
/// and hashes, the font's size, family and pixels per point, and the cap),
/// or egui starts its font atlas over, as it does when fonts are added.
/// Wrap style also keys its rows and text cuts on the available room.
#[derive(Default)]
pub struct TabBarCache {
    titles: Vec<String>,
    /// Per tab: its branch label cut to its room; empty for none.
    branches: Vec<String>,
    widths: Vec<f32>,
    /// Scratch space for the amount each tab can shrink or grow.
    adjust: Vec<f32>,
    rows: Vec<std::ops::Range<usize>>,
    order: Vec<usize>,
    /// Per tab: id, title length, hash of the title, branch label and icon presence.
    key: Vec<(TabId, usize, u64)>,
    /// Hash of everything besides the titles that a width depends on, the
    /// installed fonts left out (see `atlas`).
    font_key: u64,
    /// The font atlas of the last frame: a new one may have come with new
    /// fonts (the system's, for a character the chrome's lack), and then
    /// every width is measured again.
    atlas: Option<AtlasState>,
    /// The longest tab in effect (the setting, or the row's width when
    /// narrower; see `cache`'s `prepare`) the titles and labels were last
    /// cut for.
    max_width: f32,
    /// The active tab as of the last frame: a tab is scrolled into view
    /// only in the frame it becomes active.
    shown_active: Option<TabId>,
    /// Where each tab was placed this frame, by index.
    placed: Vec<Placed>,
    /// What a tab drag keeps between frames.
    drag: drag::DragState,
    fades: scroll::Fades,
    /// What the wheel keeps between frames (`tabs.wheel_switches`), the
    /// window's latest tab pick among it.
    wheel: TabWheel,
    /// The bar's rect last frame (none before the first): the wheel
    /// switches tabs only over it.
    area: Option<Rect>,
    /// Where each row's tabs start this frame, by row (row one's after the
    /// lead, even when it holds no tab): a reflow while a tab is dragged
    /// moves tabs by these.
    row_starts: Vec<egui::Pos2>,
}

impl TabBarCache {
    /// The window sent `SelectTab` for `tab`, then `Sync` with `id`: the
    /// wheel steps from `tab` until the server's `Synced` with `id` or a
    /// later one ([`Self::synced`]), or until the connection ends (a server
    /// that refuses the `Sync` drops the connection, and the reconnect
    /// forgets the pick). The window calls it for every `SelectTab` it
    /// sends, whatever gave it, and only for one it sent.
    pub fn select_tab_sent(&mut self, tab: TabId, id: u64) {
        self.wheel.sent(tab, id);
    }

    /// The server sent `Synced` with `id`: the wheel's pick, if its `Sync`
    /// had that id or an earlier one, is answered in the view the window
    /// already applied, and the wheel steps from the active tab again.
    pub fn synced(&mut self, id: u64) {
        self.wheel.synced(id);
    }

    /// Forgets the wheel's pick: the window shows another workspace, or
    /// another server's.
    pub fn forget_pick(&mut self) {
        self.wheel.forget();
    }

    /// The wheel's pick the server has not caught up with.
    #[cfg(test)]
    pub(crate) fn unsynced_pick(&self) -> Option<TabId> {
        self.wheel.pick()
    }

    /// Each tab's width, its gap included, as last measured.
    #[cfg(test)]
    pub(crate) fn widths(&self) -> &[f32] {
        &self.widths
    }

    /// The tab indices of each row, as last split.
    #[cfg(test)]
    pub(crate) fn rows(&self) -> Vec<Vec<usize>> {
        self.rows
            .iter()
            .map(|r| self.order[r.clone()].to_vec())
            .collect()
    }
}

/// What the tab bar draws this frame.
pub struct TabBarModel<'a> {
    /// The workspace's tabs, in order.
    pub tabs: &'a [TabView],
    /// The attached workspace, including when its switcher is hidden.
    pub workspace: &'a str,
    /// Last known Git details, without retaining inactive tabs' files and history.
    pub git: &'a HashMap<TabId, GitDetails>,
    /// The file or folder currently shown inside a browser's worktree.
    pub browser_path: &'a dyn Fn(TabId) -> Option<&'a str>,
    /// One [`TabDeco`] per tab; a missing one draws no decoration.
    pub decos: &'a [TabDeco],
    /// The active tab's index.
    pub active: usize,
    /// How tabs that do not fit are laid out.
    pub style: TabStyle,
    /// Show the focused terminal's agent icon when its adapter supplies one.
    pub show_agent_icons: bool,
    /// How a tab shows its focused terminal's repo.
    pub repo_marker: RepoMarker,
    /// The most height `Wrap` style's rows take; past it they scroll.
    pub max_height: f32,
    /// Preferred maximum tab width in points (`tabs.max_width_px`). Rows
    /// that wrap can use more space to show clipped titles and labels.
    pub max_width: f32,
    /// Whether a plain vertical wheel notch over the bar selects the next
    /// or previous tab (`tabs.wheel_switches`); Shift+wheel or a sideways
    /// scroll then scrolls the bar.
    pub wheel_switches: bool,
    /// The rows of the "▾" list, one per profile, in order.
    pub profiles: &'a [ProfileLabel],
    /// The shortcuts of the list's New Window and split rows.
    pub shortcuts: &'a NewShortcuts,
    /// The window's facts: the list's rows read them (single window mode
    /// leaves out New Window; the splits act on the focused pane).
    pub facts: WindowFacts<'a>,
    /// The facts aimed at a tab, for its menu (asked only while the menu is
    /// open).
    pub tab_facts: &'a dyn Fn(TabId) -> WindowFacts<'a>,
    /// Each terminal's status, for each tab's status message (see
    /// [`tab_message`]).
    pub terminals: &'a HashMap<TerminalId, TerminalView>,
    /// The chrome's colours.
    pub colors: &'a ChromeColors,
}

impl TabBarModel<'_> {
    fn agent_icon(&self, tab: &TabView) -> Option<(&str, &witty_core::AgentIcon)> {
        if !self.show_agent_icons {
            return None;
        }
        let agent = self.terminals.get(&tab.focused()?)?.agent.as_ref()?;
        Some((&agent.name, agent.icon.as_ref()?))
    }
}

/// What the tab bar draws before row one's first tab: the workspace
/// picker, in `single` and `switcher` window modes.
pub struct BarLead<'a> {
    /// Its width, in points; it is [`TAB_H`] high, and a [`GAP`] follows it.
    pub width: f32,
    /// Draws it into the rect the bar gives it (`width` by [`TAB_H`]).
    pub draw: &'a mut dyn FnMut(&mut Ui, Rect),
}

/// Draws the tab bar for `model`. `cache` holds the titles, widths and rows
/// between frames. `tab_rects` is cleared and refilled with the part of each
/// tab in view, in index order ([`Rect::NOTHING`] for a tab scrolled out of
/// sight or under the new-tab buttons; the buttons are not in it), so a drop
/// placed by [`crate::tab_drag::insert_index`] lands beside a tab the user can see; the
/// caller keeps both between frames so their capacity is reused. They are
/// where the tabs rest: while a slot is open the tabs are drawn elsewhere,
/// but a drop is placed by these.
///
/// `lead`, if any, is drawn first, at the start of row one: in Wrap style
/// inside the rows' scrolling part (it scrolls away with row one, and later
/// rows start under it, at the bar's left edge), in Scroll style before the
/// scrolling row (it stays put). It is not a drop target: a tab dropped on
/// it goes before the first tab.
pub fn tab_bar(
    ui: &mut Ui,
    model: &TabBarModel<'_>,
    cache: &mut TabBarCache,
    tab_rects: &mut Vec<Rect>,
    lead: Option<BarLead<'_>>,
) -> TabBarResponse {
    let (tabs, colors, active) = (model.tabs, model.colors, model.active);
    forget_lost_drag(ui.ctx());
    let font = TextStyle::Button.resolve(ui.style());
    let inset = lead.as_ref().map_or(0.0, |l| l.width + GAP);
    let (bounds, reveal) = cache.prepare(ui, model, inset);
    let none = TabDeco::default();
    let dragging = drag::dragged_tab(ui.ctx(), tabs);
    let wheeled = wheel_switch(ui, model, cache, dragging.is_some());
    let hover = ui.input(|i| i.pointer.hover_pos());
    let widths = &cache.widths;
    let drag = &mut cache.drag;
    drag.begin();
    cache.row_starts.clear();
    let scroll_to = drag.scroll_to.take();
    reset_places(tab_rects, &mut cache.placed, tabs.len());
    let face = |i: usize| TabFace {
        title: &cache.titles[i],
        branch: Some(cache.branches[i].as_str()).filter(|b| !b.is_empty()),
        active: i == active,
        deco: model.decos.get(i).unwrap_or(&none),
        marker: marker(tabs[i].status),
        progress: tabs[i]
            .focused()
            .and_then(|t| model.terminals.get(&t)?.progress),
        agent_icon: model.agent_icon(&tabs[i]),
        repo: model.repo_marker,
    };
    let last = cache.order.last().copied();
    // The painter of the rows (clipped to their scrolling part).
    let mut rows_painter = None;
    // Places the tabs of one row; returns the command given to one.
    let mut place_tabs = |ui: &mut Ui, row: &std::ops::Range<usize>| {
        cache.row_starts.push(ui.cursor().min);
        let (clear, reveal_margin) = scroll::uncovered(ui, widths, bounds.wrap);
        let mut picked = None;
        for &i in &cache.order[row.clone()] {
            let tab = TabInput {
                face: face(i),
                view: &tabs[i],
                workspace: model.workspace,
                home: model.facts.home,
                terminals: model.terminals,
                git: model.git,
                width: widths[i] - GAP,
                clear,
                reveal: reveal && i == active,
                reveal_margin,
                message: tab_message(&tabs[i], model.terminals),
            };
            let (p, c) = place_tab(ui, &tab, hover, &font, colors, model.tab_facts);
            (tab_rects[i], cache.placed[i]) = (p.visible, p);
            rows_painter.get_or_insert_with(|| ui.painter().clone());
            if Some(i) == last
                && let Some(d) = dragging
            {
                drag.reserve(ui.painter(), vec2(widths[d] - GAP, TAB_H));
            }
            picked = c.or(picked);
            ui.add_space(GAP);
        }
        if !bounds.wrap {
            cache.fades.draw(ui, clear, colors);
        }
        picked
    };
    let rows = &cache.rows;
    let drawn = draw_rows(ui, model, &bounds, rows, scroll_to, lead, &mut place_tabs);
    if bounds.wrap {
        uncover(tab_rects, drawn.new.expand2(vec2(GAP, 0.0)));
    } else if matches!(drawn.picked, Some(Command::SelectTab(id)) if Some(id) == cache.shown_active)
    {
        // Choosing the active tab again must also reveal it after scrolling away.
        cache.shown_active = None;
    }
    // The bar: its full width, the height its rows took.
    let area = Rect::from_x_y_ranges(ui.max_rect().x_range(), ui.min_rect().y_range());
    cache.area = Some(area);
    let over = drag::drag_over(ui.ctx(), tab_rects, drawn.lead, area);
    let (dropped, slot) = drag::drop_or_slot(ui.ctx(), tabs, over);
    if let Some(painter) = rows_painter {
        let bar = drag::Bar {
            painter,
            tabs,
            placed: &cache.placed,
            row_starts: &cache.row_starts,
            widths,
            bounds,
            dragging,
            space: empty_space(tab_rects.last().copied(), &drawn, area, bounds.wrap),
            view: drawn.rows,
            scroll_x: drawn.scroll_x,
            face: &face,
            font: &font,
            colors,
        };
        drag.finish(ui, &bar, slot.zip(over), dropped);
    }
    TabBarResponse {
        picked: dropped.or(drawn.picked).or(wheeled),
    }
}

/// Empties `tab_rects` and `placed` to `n` unplaced tabs each, keeping
/// their capacity.
fn reset_places(tab_rects: &mut Vec<Rect>, placed: &mut Vec<Placed>, n: usize) {
    tab_rects.clear();
    tab_rects.resize(n, Rect::NOTHING);
    placed.clear();
    placed.resize(n, Placed::default());
}

/// The wheel over the bar (`tabs.wheel_switches`): with switching on, no
/// tab dragged and the pointer over last frame's bar (and not over a popup
/// or dialog above it), a plain vertical wheel's notches step from the
/// active tab (or the latest tab the window picked, until the server's
/// `Synced` says it has caught up with it; see `wheel`'s module doc),
/// stopping at the ends; the pick is the tab to select. A frame with a
/// sideways or modified wheel event is a scroll, not a turn. The
/// vertical scroll is then the switch's: before the rows draw, the frame's
/// smoothed scroll keeps only its sideways part (Shift+wheel, which egui
/// makes sideways, or a sideways scroll), along the strip in Scroll style,
/// down the rows in Wrap style. Anywhere else the notch fraction is dropped,
/// the wheel events only keep a touchpad gesture's modifier latch, and the
/// scroll is left alone.
fn wheel_switch(
    ui: &Ui,
    model: &TabBarModel<'_>,
    cache: &mut TabBarCache,
    dragging: bool,
) -> Option<Command> {
    if !model.wheel_switches || dragging || !cache.area.is_some_and(|a| ui.rect_contains_pointer(a))
    {
        let wheel = &mut cache.wheel;
        ui.input(|i| wheel.leave(&i.events, i.time));
        return None;
    }
    let notch_points = ui.ctx().options(|o| o.input_options.line_scroll_speed);
    let scroll = model.style == TabStyle::Scroll;
    let wheel = &mut cache.wheel;
    ui.input_mut(|i| {
        let sideways = i.smooth_scroll_delta.x;
        i.smooth_scroll_delta = if scroll {
            vec2(sideways, 0.0)
        } else {
            vec2(0.0, sideways)
        };
        wheel.turn(&i.events, notch_points, i.time, model.tabs, model.active)
    })
    .map(Command::SelectTab)
}

/// What a style's rows report for a frame.
struct Drawn {
    /// The command given, if any.
    picked: Option<Command>,
    /// Where the rows' scrolling part is on the screen.
    rows: Rect,
    /// Scroll style's scroll offset.
    scroll_x: f32,
    /// Where the new-tab button or buttons are.
    new: Rect,
    /// The part of the lead in view ([`Rect::NOTHING`] for none).
    lead: Rect,
}

/// Forgets a tab drag whose release was lost. egui ends a drag only on a
/// release or Escape, so a release that never arrives (the window lost
/// focus, or the pointer left it, with the button down) leaves the payload
/// set, and the next click's release would drop it. A press while a tab is
/// still being dragged proves the release was lost: the payload goes before
/// any tab reads it this frame (a drag that starts this frame sets it after).
/// Only a frame whose first button event is a press: a release then a press
/// in one frame is a drop, then a new click.
/// Focus loss and the pointer leaving do not clear it themselves: a tab
/// dragged out to another window leaves this one with the button down.
fn forget_lost_drag(ctx: &egui::Context) {
    let pressed_first = ctx.input(|i| {
        i.events.iter().find_map(|e| match e {
            egui::Event::PointerButton { pressed, .. } => Some(*pressed),
            _ => None,
        }) == Some(true)
    });
    if pressed_first && egui::DragAndDrop::has_payload_of_type::<TabDrag>(ctx) {
        egui::DragAndDrop::clear_payload(ctx);
    }
}

/// What a tab's face shows.
struct TabFace<'a> {
    /// The title, cut short (see [`cache::short_title_into`]).
    title: &'a str,
    /// The branch label, cut to its room; drawn instead of `deco`'s.
    branch: Option<&'a str>,
    active: bool,
    deco: &'a TabDeco,
    marker: Option<Marker>,
    progress: Option<witty_protocol::ProgressView>,
    agent_icon: Option<(&'a str, &'a witty_core::AgentIcon)>,
    /// How the repo in `deco` is marked.
    repo: RepoMarker,
}

struct TabInput<'a> {
    face: TabFace<'a>,
    view: &'a TabView,
    workspace: &'a str,
    home: Option<&'a str>,
    terminals: &'a HashMap<TerminalId, TerminalView>,
    git: &'a HashMap<TabId, GitDetails>,
    width: f32,
    /// Scroll the tab into view: it became active this frame.
    reveal: bool,
    reveal_margin: f32,
    /// Only the area between the arrows can take clicks and drops.
    clear: Rect,
    message: Option<&'a str>,
}

/// What dropping the dragged tab `dragged` in the gap `gap` of `tabs`
/// (this frame's list, counted before the tab leaves it, as
/// [`crate::tab_drag::insert_index`] counts) does: it moves the tab from its index in
/// `tabs` to `to`. The server's `MoveTab` takes the tab out, then inserts it
/// at `to`, so a gap past the tab is one less; no gap (beside every row)
/// is the end. A drop in either gap beside the tab, or of a tab no longer in
/// the list, moves nothing.
fn drop_command(tabs: &[TabView], dragged: TabId, gap: Option<usize>) -> Option<Command> {
    let from = tab_index(tabs, dragged)?;
    let to = match gap {
        Some(g) if g > from => g - 1,
        Some(g) => g,
        None => tabs.len() - 1,
    };
    (from != to).then_some(Command::MoveTab { tab: dragged, to })
}

/// Where a tab was placed this frame.
#[derive(Clone, Copy, Debug)]
struct Placed {
    /// Its rect, where it rests.
    rect: Rect,
    /// The part of it in view (see [`tab::visible_part`]).
    visible: Rect,
    /// Its shapes in the rows' paint list: the first, and one past the last.
    shapes: (usize, usize),
}

impl Default for Placed {
    fn default() -> Self {
        Self {
            rect: Rect::NOTHING,
            visible: Rect::NOTHING,
            shapes: (0, 0),
        }
    }
}

/// The status message of a tab's loudest terminal: the first terminal of
/// the tab whose status equals the tab's and that has a message.
#[must_use]
pub fn tab_message<'a, S: BuildHasher>(
    tab: &TabView,
    terminals: &'a HashMap<TerminalId, TerminalView, S>,
) -> Option<&'a str> {
    tab.nodes().iter().find_map(|n| match n {
        LayoutNode::Leaf(t) => terminals
            .get(t)
            .filter(|v| v.status == tab.status)
            .and_then(|v| v.status_msg.as_deref()),
        LayoutNode::Split { .. } => None,
    })
}

mod cache;
mod drag;
mod scroll;
mod styles;
mod tab;
#[cfg(test)]
mod tests;
mod tooltip;
pub use tooltip::GitDetails;
mod wheel;
