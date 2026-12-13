//! One tab: its face, its marker and hover close button, and its place in
//! the bar (clicks, drag payload, menu and accessibility label).

use egui::{Align2, CornerRadius, FontId, Painter, Pos2, Rect, Sense, Ui, pos2, vec2};
use jetty_protocol::TabId;

use super::{MARK_W, PAD, Placed, RADIUS, TAB_H, TINT_D, TINT_W, TabDrag, TabFace, TabInput};
use crate::chrome::{self, ChromeColors};
use crate::command::{Command, WindowFacts};
use crate::menus::tab_menu;
use crate::status::Marker;

/// Radius of a status marker's circle (a small one is smaller).
const MARK_R: f32 = 4.0;

/// The rect the status marker and the hover close button share: the
/// right end of `tab`, inside [`PAD`].
pub(super) fn marker_slot(tab: Rect) -> Rect {
    Rect::from_center_size(
        pos2(tab.right() - PAD - MARK_W / 2.0, tab.center().y),
        vec2(MARK_W, MARK_W),
    )
}

/// A tab's accessibility label and tooltip: its full title, then its
/// status and status message. Built only when asked for: the tooltip while
/// hovered, the label when an accessibility tree is being produced.
fn describe_tab(resp: &egui::Response, tab: &TabInput<'_>) {
    let marker = tab.face.marker;
    resp.widget_info(|| {
        let label = match marker {
            Some(m) => match tab.message {
                Some(msg) => format!("{}, {}: {msg}", tab.full_title, m.label),
                None => format!("{}, {}", tab.full_title, m.label),
            },
            None => tab.full_title.to_owned(),
        };
        egui::WidgetInfo::labeled(egui::Role::Button, true, label)
    });
    if tab.face.title != tab.full_title || marker.is_some() {
        resp.clone().on_hover_ui(|ui| {
            if tab.face.title != tab.full_title {
                ui.label(tab.full_title);
            }
            if let Some(m) = marker {
                match tab.message {
                    Some(msg) => ui.label(format!("{}: {msg}", m.label)),
                    None => ui.label(m.label),
                };
            }
        });
    }
}

/// The font of a tab's title, and of the hover `×` beside it, so the glyph
/// has the title's weight: Inter Medium on the active tab, `font` (regular)
/// on the others.
pub(super) fn title_font(active: bool, font: &FontId) -> FontId {
    if active {
        chrome::medium(font.size)
    } else {
        font.clone()
    }
}

/// Paints a tab's fill, tint dot, title and branch label.
pub(super) fn paint_tab_face(
    painter: &Painter,
    rect: Rect,
    tab: &TabFace<'_>,
    hovered: bool,
    font: &FontId,
    colors: &ChromeColors,
) {
    // Every tab is a pill: rest, hover and selected each have their own fill,
    // and the text is guarded against it (`tab_text` on the first two).
    let fill = if tab.active {
        colors.tab_active
    } else if hovered {
        colors.tab_hover
    } else {
        colors.tab
    };
    let (title_color, second_color) = if tab.active {
        (colors.strong, colors.text)
    } else {
        (colors.tab_text, colors.tab_text)
    };
    let title_font = title_font(tab.active, font);
    painter.rect_filled(rect, CornerRadius::same(RADIUS), fill);
    if let Some(t) = tab.deco.tint {
        painter.circle_filled(
            pos2(rect.left() + PAD + TINT_D / 2.0, rect.center().y),
            TINT_D / 2.0,
            chrome::color32(t),
        );
    }
    let title_rect = painter.text(
        pos2(rect.left() + PAD + TINT_W, rect.center().y),
        Align2::LEFT_CENTER,
        tab.title,
        title_font.clone(),
        title_color,
    );
    if let Some(branch) = &tab.deco.branch {
        painter.text(
            pos2(title_rect.right() + PAD / 2.0, rect.center().y),
            Align2::LEFT_CENTER,
            branch,
            font.clone(),
            second_color,
        );
    }
}

/// Whether the pointer at `pos` (if there is one) is on the marker `slot`:
/// the hover close button's highlight and its click share this test.
fn on_slot(slot: Rect, pos: Option<egui::Pos2>) -> bool {
    pos.is_some_and(|p| slot.contains(p))
}

/// What a click at `pos` on `tab` does: close it if the pointer is on the
/// marker `slot` (the hover close button), otherwise select it.
pub(super) fn click_command(tab: TabId, slot: Rect, pos: Option<egui::Pos2>) -> Command {
    if on_slot(slot, pos) {
        Command::CloseTab(tab)
    } else {
        Command::SelectTab(tab)
    }
}

/// A tab widget's id: from its [`TabId`], not its position, so its hover,
/// drag and open menu follow the tab when the list changes.
fn tab_widget_id(tab: TabId) -> egui::Id {
    egui::Id::unique(("jetty-tab", tab))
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
/// it): takes its space, clicks, drag, menu and accessibility label.
/// `hover` is the pointer, for the hover close button; `tab_facts` aims
/// the window's facts at a tab, for its menu. Returns where it went and the
/// command given to it, if any.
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
    let visible = visible_part(rect, ui.clip_rect());
    if tab.reveal {
        ui.scroll_to_rect(rect, None);
    }
    let resp = ui.interact(rect, tab_widget_id(tab.id), Sense::CLICK | Sense::DRAG);
    let start = next_shape(ui);
    paint_tab(
        ui.painter(),
        rect,
        &tab.face,
        resp.hovered(),
        hover,
        font,
        colors,
    );
    let shapes = (start, next_shape(ui));
    let slot = marker_slot(rect);
    let mut picked = None;
    if resp.clicked() {
        picked = Some(click_command(tab.id, slot, resp.interact_pointer_pos()));
    }
    if resp.middle_clicked() {
        picked = Some(Command::CloseTab(tab.id));
    }
    resp.dnd_set_drag_payload(TabDrag { tab: tab.id });
    describe_tab(&resp, tab);
    let styles = chrome::menu_styles(ui.ctx(), colors);
    egui::Popup::context_menu(&resp)
        .style(styles.popup.clone())
        .show(|ui| {
            if let Some(c) = tab_menu(ui, &tab_facts(tab.id), &styles) {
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

/// Paints a tab at `rect`: its face, then the hover close button when
/// `hovered` (highlighted with the pointer, at `hover_pos`, on it) or its
/// status marker.
fn paint_tab(
    painter: &Painter,
    rect: Rect,
    face: &TabFace<'_>,
    hovered: bool,
    hover_pos: Option<Pos2>,
    font: &FontId,
    colors: &ChromeColors,
) {
    paint_tab_face(painter, rect, face, hovered, font, colors);
    let slot = marker_slot(rect);
    if hovered {
        let color = if on_slot(slot, hover_pos) {
            colors.strong
        } else {
            colors.text
        };
        painter.text(
            slot.center(),
            Align2::CENTER_CENTER,
            "×",
            title_font(face.active, font),
            color,
        );
    } else if let Some(m) = &face.marker {
        draw_marker(painter, slot, m);
    }
}

/// Draws a status marker centred in `slot` (see [`marker_slot`]): a filled
/// circle or a ring, smaller for New output. Painter shapes only, never
/// animated.
pub(super) fn draw_marker(painter: &egui::Painter, slot: Rect, m: &Marker) {
    let center = slot.center();
    if m.small {
        painter.circle_filled(center, MARK_R * 0.5, m.color);
    } else if m.filled {
        painter.circle_filled(center, MARK_R, m.color);
    } else {
        painter.circle_stroke(center, MARK_R - 0.75, (1.5, m.color));
    }
}
