//! One tab: its face (status marker, title, branch label, repo marker and
//! close button) and its place in the bar (clicks, drag payload, menu,
//! tooltips and accessibility label).

use std::ops::RangeInclusive;

use egui::{
    Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Sense, Stroke, StrokeKind, Ui,
};
use egui::{pos2, vec2};
use witty_config::RepoMarker;
use witty_protocol::TabId;

use super::{
    CLOSE_GAP, CLOSE_INSET, CLOSE_S, MARK_GAP, MARK_W, PAD, Placed, RADIUS, TAB_H, TINT_D, TabDrag,
    TabFace, TabInput, UNDERLINE_H, UNDERLINE_HOVER,
};
use crate::chrome::{self, ChromeColors, EDGE_W};
use crate::command::{Command, WindowFacts};
use crate::kept_text;
use crate::menus::{show_context_menu, tab_menu};
use crate::status::Marker;
use crate::uncut::own_tooltip;

/// Radius of a status marker's circle (a small one is smaller).
const MARK_R: f32 = 4.0;
/// Corner radius of the close button's hover fill.
const CLOSE_RADIUS: u8 = 5;

/// The status slot: the left end of `tab`, inside [`PAD`]. Every tab
/// reserves it, so a status appearing moves nothing.
pub(super) fn status_slot(tab: Rect) -> Rect {
    Rect::from_min_size(
        pos2(tab.left() + PAD, tab.center().y - MARK_W / 2.0),
        vec2(MARK_W, MARK_W),
    )
}

/// Draw the adapter's strokes in `color`, inset by half a stroke.
pub(crate) fn paint_agent_icon(
    painter: &Painter,
    slot: Rect,
    icon: &witty_core::AgentIcon,
    color: Color32,
) {
    let stroke = Stroke::new(1.4, color);
    let inner = slot.shrink(stroke.width / 2.0);
    let point =
        |x: u8, y: u8| inner.min + vec2(f32::from(x), f32::from(y)) * (inner.width() / 255.0);
    for &[x, y, u, v] in icon {
        if (x, y) != (u, v) {
            painter.line_segment([point(x, y), point(u, v)], stroke);
        }
    }
}

/// The close button: a square at the right end of `tab`, as far from its
/// right edge as from its top and bottom.
pub(super) fn close_rect(tab: Rect) -> Rect {
    Rect::from_center_size(
        pos2(tab.right() - CLOSE_INSET - CLOSE_S / 2.0, tab.center().y),
        vec2(CLOSE_S, CLOSE_S),
    )
}

/// The centre of the repo dot: just before the close button.
fn dot_center(tab: Rect) -> Pos2 {
    pos2(
        close_rect(tab).left() - CLOSE_GAP - TINT_D / 2.0,
        tab.center().y,
    )
}

/// The underline's extent across `tab`: inset from the rounded corners.
fn underline_x(tab: Rect) -> RangeInclusive<f32> {
    let inset = f32::from(RADIUS);
    tab.left() + inset..=tab.right() - inset
}

/// The repo underline: along the inside of `tab`'s bottom edge.
fn underline_rect(tab: Rect) -> Rect {
    let bottom = tab.bottom() - EDGE_W;
    Rect::from_x_y_ranges(underline_x(tab), bottom - UNDERLINE_H..=bottom)
}

/// The part of `tab` that is its repo marker's, for the marker's tooltip:
/// a square around the dot, or the strip along the bottom edge that holds
/// the underline. Only a tab whose terminal is in a repo draws the marker.
pub(super) fn repo_marker_area(tab: Rect, marker: RepoMarker) -> Rect {
    match marker {
        RepoMarker::Underline => Rect::from_x_y_ranges(
            underline_x(tab),
            tab.bottom() - UNDERLINE_HOVER..=tab.bottom(),
        ),
        // Dot, and any marker added later until it is drawn.
        _ => Rect::from_center_size(dot_center(tab), vec2(MARK_W, MARK_W)),
    }
}

/// What the pointer is on, for a tab's tooltip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pointed {
    /// The status marker.
    Status,
    /// The repo marker.
    Repo,
    /// Anywhere else on the tab (the close button included).
    Tab,
}

/// What the pointer at `pos` is on, on `tab` at `rect` whose part in view
/// is `visible`: a marker only where the tab draws one.
fn pointed(tab: &TabFace<'_>, rect: Rect, visible: Rect, pos: Option<Pos2>) -> Pointed {
    let Some(p) = pos.filter(|p| visible.contains(*p)) else {
        return Pointed::Tab;
    };
    if tab.marker.is_some() && status_slot(rect).contains(p) {
        Pointed::Status
    } else if tab.deco.tint.is_some()
        && !close_rect(rect).contains(p)
        && repo_marker_area(rect, tab.repo).contains(p)
    {
        Pointed::Repo
    } else {
        Pointed::Tab
    }
}

/// A tab's accessibility label (its full title, agent icon's name, status and status
/// message, then its repo) and its tooltip, which names what the pointer
/// is on (`pointed`): over the status marker the status and its message,
/// over the repo marker the repo's name and path, elsewhere the full title,
/// workspace and details of the focused pane or Git checkout. Built only when asked for: the tooltip
/// while it shows, the label when an accessibility tree is being produced.
fn describe_tab(resp: &egui::Response, tab: &TabInput<'_>, pointed: Pointed) {
    let (marker, deco) = (tab.face.marker, tab.face.deco);
    resp.widget_info(|| {
        let mut label = tab.view.title.to_string();
        if let Some((name, _)) = tab.face.agent_icon {
            label.push_str(", ");
            label.push_str(name);
        }
        if let Some(m) = marker {
            label.push_str(", ");
            label.push_str(m.label);
            if let Some(msg) = tab.message {
                label.push_str(": ");
                label.push_str(msg);
            }
        }
        if let Some(p) = tab.face.progress {
            use witty_protocol::ProgressView;
            let (name, percent) = match p {
                ProgressView::Running(n) => ("Progress", n),
                ProgressView::Error(n) => ("Error", n),
                ProgressView::Paused(n) => ("Paused", n),
            };
            label.push_str(", ");
            label.push_str(name);
            if let Some(n) = percent {
                use std::fmt::Write as _;
                let _ = write!(label, " {n}%");
            }
        }
        if let Some(repo) = deco.repo_label.as_ref().or(deco.repo_name.as_ref()) {
            label.push_str(", repo ");
            label.push_str(repo);
        }
        egui::WidgetInfo::labeled(egui::Role::Button, true, label)
    });
    let status_tip = |ui: &mut Ui, m: Marker| match tab.message {
        Some(msg) => ui.label(format!("{}: {msg}", m.label)),
        None => ui.label(m.label),
    };
    match (pointed, marker) {
        (Pointed::Status, Some(m)) => {
            own_tooltip(resp, "status", |ui| {
                status_tip(ui, m);
            });
        }
        // A Git tab already describes the checkout, including its last known status.
        (Pointed::Repo, _) if tab.view.focused().is_some() => {
            own_tooltip(resp, "repo", |ui| {
                if let Some(name) = &deco.repo_name {
                    ui.label(name);
                }
                if let Some(path) = &deco.repo_path {
                    ui.label(path);
                }
            });
        }
        _ => own_tooltip(resp, "tab", |ui| super::tooltip::show(ui, tab)),
    }
}

/// The font of a tab's title, and of the `×` of its close button, so the
/// glyph has the title's weight: the medium UI weight on the active tab, `font`
/// (regular) on the others.
pub(super) fn title_font(active: bool, font: &FontId) -> FontId {
    if active {
        chrome::medium(font.size)
    } else {
        font.clone()
    }
}

/// Paints a tab's bordered fill, status marker, title, branch label and
/// repo marker.
fn paint_tab_face(
    painter: &Painter,
    rect: Rect,
    tab: &TabFace<'_>,
    hovered: bool,
    font: &FontId,
    colors: &ChromeColors,
) -> Rect {
    // The text is guarded against the pill's fill (`tab_text` at rest and
    // under the pointer, `strong` and `tab_active_text` selected).
    let (title_color, second_color) = if tab.active {
        (colors.strong, colors.tab_active_text)
    } else {
        (colors.tab_text, colors.tab_text)
    };
    paint_pill(painter, rect, tab.active, hovered, colors);
    let status = status_slot(rect);
    if let Some(m) = &tab.marker {
        draw_marker(painter, status, m);
    }
    let mut left = status.right();
    if let Some((_, icon)) = tab.agent_icon
        && rect.width() >= super::cache::fixed_w(tab.repo) + super::ICON_W
    {
        let slot = Rect::from_center_size(
            pos2(left + super::ICON_W / 2.0, rect.center().y),
            egui::Vec2::splat(super::ICON_W),
        );
        paint_agent_icon(painter, slot, icon, title_color);
        left = slot.right();
    }
    let title_rect = kept_text::paint(
        painter,
        pos2(left + MARK_GAP, rect.center().y),
        Align2::LEFT_CENTER,
        tab.title,
        &title_font(tab.active, font),
        title_color,
    );
    if let Some(progress) = tab.progress {
        crate::status::paint_progress(painter, title_rect, progress);
    }
    let branch_rect = if let Some(branch) = tab.branch {
        kept_text::paint(
            painter,
            pos2(title_rect.right() + PAD / 2.0, rect.center().y),
            Align2::LEFT_CENTER,
            branch,
            font,
            second_color,
        )
    } else {
        Rect::NOTHING
    };
    if let Some(t) = tab.deco.tint {
        paint_repo_marker(painter, rect, chrome::color32(t), tab.repo);
    }
    branch_rect
}

/// Paints a tab's bordered pill in `rect`: selected (`active`), under the
/// pointer (`hovered`) or at rest, each with its own fill and edge. The tabs
/// and the Tab markers legend's sample tab both paint it here.
pub(crate) fn paint_pill(
    painter: &Painter,
    rect: Rect,
    active: bool,
    hovered: bool,
    colors: &ChromeColors,
) {
    let (fill, edge) = if active {
        (colors.tab_active, colors.tab_active_edge)
    } else if hovered {
        (colors.tab_hover, colors.tab_hover_edge)
    } else {
        (colors.tab, colors.tab_edge)
    };
    painter.rect(
        rect,
        CornerRadius::same(RADIUS),
        fill,
        Stroke::new(EDGE_W, edge),
        StrokeKind::Inside,
    );
}

/// Paints a tab's repo marker in `tint`: the dot before the close button, or
/// the underline along the bottom edge, per `marker`. The tabs and the Tab
/// markers legend both draw it here.
pub(crate) fn paint_repo_marker(painter: &Painter, tab: Rect, tint: Color32, marker: RepoMarker) {
    match marker {
        RepoMarker::Underline => {
            painter.rect_filled(underline_rect(tab), CornerRadius::same(1), tint);
        }
        // Dot, and any marker added later until it is drawn.
        _ => {
            painter.circle_filled(dot_center(tab), TINT_D / 2.0, tint);
        }
    }
}

/// Paints `rect`'s close button, shown on every tab: the `×` in the title's
/// font (see [`title_font`]) in `text` (`tab_active_text` on the selected
/// tab); under the pointer (`hot`), in `strong` on a rounded `close_hover`
/// fill.
fn paint_close(
    painter: &Painter,
    rect: Rect,
    active: bool,
    hot: bool,
    font: &FontId,
    colors: &ChromeColors,
) {
    let close = close_rect(rect);
    let color = if hot {
        painter.rect_filled(close, CornerRadius::same(CLOSE_RADIUS), colors.close_hover);
        colors.strong
    } else if active {
        colors.tab_active_text
    } else {
        colors.text
    };
    kept_text::paint(
        painter,
        close.center(),
        Align2::CENTER_CENTER,
        "×",
        &title_font(active, font),
        color,
    );
}

/// Whether the pointer at `pos` (if there is one) is on `area`: the close
/// button's highlight and its click share this test.
fn is_on(area: Rect, pos: Option<Pos2>) -> bool {
    pos.is_some_and(|p| area.contains(p))
}

/// The part of `rect`'s close button in view, `visible` being the part of
/// the tab in view: none of it when the button is scrolled out of sight or
/// under the new-tab buttons.
fn close_in_view(rect: Rect, visible: Rect) -> Rect {
    visible_part(close_rect(rect), visible)
}

/// What a click at `pos` on `tab`, at `rect` with the part `visible` in
/// view, does: close it if the pointer is on the part of the close button
/// in view, otherwise select it.
pub(super) fn click_command(tab: TabId, rect: Rect, visible: Rect, pos: Option<Pos2>) -> Command {
    if is_on(close_in_view(rect, visible), pos) {
        Command::CloseTab(tab)
    } else {
        Command::SelectTab(tab)
    }
}

/// A tab widget's id: from its [`TabId`], not its position, so its hover,
/// drag and open menu follow the tab when the list changes.
fn tab_widget_id(tab: TabId) -> egui::Id {
    egui::Id::unique(("witty-tab", tab))
}

/// The part of `rect` inside `clip`: [`Rect::NOTHING`], which no point is
/// on, when none of it is.
pub(super) fn visible_part(rect: Rect, clip: Rect) -> Rect {
    let part = rect.intersect(clip);
    if part.is_positive() {
        part
    } else {
        Rect::NOTHING
    }
}

/// The index the next shape painted on `ui`'s layer gets.
fn next_shape(ui: &Ui) -> usize {
    let layer = ui.layer_id();
    ui.ctx().graphics_mut(|g| g.entry(layer).next_idx().0)
}

/// Places one tab and paints it where it rests (see [`super::drag`] for moving
/// it): takes its space, clicks, drag, menu, tooltip and accessibility
/// label. `hover` is the pointer, for the close button's highlight and the
/// tooltip; `tab_facts` aims the window's facts at a tab, for its menu.
/// Returns where it went and the command given to it, if any.
pub(super) fn place_tab<'a>(
    ui: &mut Ui,
    tab: &TabInput<'_>,
    hover: Option<Pos2>,
    font: &FontId,
    colors: &ChromeColors,
    tab_facts: &dyn Fn(TabId) -> WindowFacts<'a>,
) -> (Placed, Option<Command>) {
    let (_, rect) = ui.allocate_space(vec2(tab.width, TAB_H));
    // A drop sees only the part of the tab in view: none of a tab scrolled
    // out of sight (behind "+ New", or a row scrolled away).
    let visible = visible_part(rect, tab.clear);
    if tab.reveal {
        ui.scroll_to_rect(rect.expand2(vec2(tab.reveal_margin, 0.0)), None);
    }
    let terminal = tab.view.focused();
    let resp = ui.interact(
        rect.intersect(tab.clear),
        tab_widget_id(tab.view.id),
        Sense::CLICK | Sense::DRAG,
    );
    let start = next_shape(ui);
    let hot = resp.hovered() && is_on(close_in_view(rect, visible), hover);
    let branch = paint_tab(
        ui.painter(),
        rect,
        &tab.face,
        resp.hovered(),
        hot,
        font,
        colors,
    );
    let branch = branch.intersect(visible);
    let shapes = (start, next_shape(ui));
    let mut picked = None;
    if resp.clicked() {
        let at = resp.interact_pointer_pos();
        picked = Some(
            if terminal.is_some() && is_on(branch, at) && !is_on(close_rect(rect), at) {
                Command::OpenGit(terminal)
            } else {
                click_command(tab.view.id, rect, visible, at)
            },
        );
    }
    if resp.middle_clicked() {
        picked = Some(Command::CloseTab(tab.view.id));
    }
    if resp.drag_started_by(egui::PointerButton::Primary) {
        egui::DragAndDrop::set_payload(ui.ctx(), TabDrag { tab: tab.view.id });
    }
    let tip = if terminal.is_some() && resp.hovered() && is_on(branch, hover) && !hot {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        Pointed::Tab
    } else {
        pointed(&tab.face, rect, visible, hover)
    };
    describe_tab(&resp, tab, tip);
    show_context_menu(&resp, colors, |ui, styles| {
        if let Some(c) = tab_menu(ui, &tab_facts(tab.view.id), styles) {
            picked = Some(c);
        }
    });
    let placed = Placed {
        rect,
        visible,
        shapes,
    };
    (placed, picked)
}

/// Paints a tab at `rect`: its face (with the hover fill when `hovered`),
/// then its close button, highlighted when `hot` (the pointer is on it).
pub(super) fn paint_tab(
    painter: &Painter,
    rect: Rect,
    face: &TabFace<'_>,
    hovered: bool,
    hot: bool,
    font: &FontId,
    colors: &ChromeColors,
) -> Rect {
    let branch = paint_tab_face(painter, rect, face, hovered, font, colors);
    paint_close(painter, rect, face.active, hot, font, colors);
    branch
}

/// Draws a status marker centred in `slot` (see [`status_slot`]): a filled
/// circle or a ring, smaller for New output. Painter shapes only, never
/// animated.
pub(crate) fn draw_marker(painter: &Painter, slot: Rect, m: &Marker) {
    let center = slot.center();
    if m.small {
        painter.circle_filled(center, MARK_R * 0.5, m.color);
    } else if m.filled {
        painter.circle_filled(center, MARK_R, m.color);
    } else {
        painter.circle_stroke(center, MARK_R - 0.75, (1.5, m.color));
    }
}
