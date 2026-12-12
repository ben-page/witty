//! The toolbar, its search box and Show menu, and the footer: drawn from the
//! overlay state, returning what the pointer did.

use egui::{
    Align, Align2, CornerRadius, Layout, Rect, Sense, Stroke, StrokeKind, Ui, UiBuilder, pos2, vec2,
};

use super::feedback::ToolbarFeedback;
use super::model::{GroupBy, StateFilter};
use super::overlay::{Focus, OverviewState, SHOW_FILTERS, ToolbarItem};
use super::row_text::ROW_H;
use super::rows::{ICON_W, paint_marker};
use crate::chrome::ChromeColors;
use crate::status::marker;

/// The search box's height, in points.
const SEARCH_H: f32 = 28.0;
/// The search box's width range, in points.
const SEARCH_W: (f32, f32) = (160.0, 300.0);

/// The keyboard's outline around the toolbar item it is on.
fn focus_outline(ui: &Ui, r: Rect, radius: u8) {
    ui.painter().rect_stroke(
        r.expand(1.0),
        CornerRadius::same(radius),
        Stroke::new(1.0, ui.visuals().selection.stroke.color),
        StrokeKind::Outside,
    );
}

/// The toolbar in `rect`: the search box, Group by, Show (the workspace
/// view only) and a Close button at the right (the mouse's way out of a
/// window that shows only the Overview). Returns what the pointer did.
pub(super) fn toolbar(
    ui: &mut Ui,
    rect: Rect,
    s: &OverviewState,
    c: &ChromeColors,
) -> ToolbarFeedback {
    let mut clicks = ToolbarFeedback::default();
    let focus = (s.focus() == Focus::Toolbar).then_some(s.toolbar_item());
    let builder = UiBuilder::new()
        .max_rect(rect)
        .layout(Layout::right_to_left(Align::Center));
    ui.scope_builder(builder, |ui| {
        // The Close button first; the rest fills what is left of it, so it
        // cannot push the button out of view.
        clicks.close = ui
            .button("Close")
            .on_hover_text("Close the Overview")
            .clicked();
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let w = (ui.available_width() * 0.4).clamp(SEARCH_W.0, SEARCH_W.1);
            clicks.search = search_box(ui, s, w, focus == Some(ToolbarItem::Search), c);
            ui.add_space(20.0);
            ui.colored_label(c.dim, "Group by");
            ui.add_space(4.0);
            for (g, name) in [
                (GroupBy::Status, "Status"),
                (GroupBy::Workspace, "Workspace"),
            ] {
                let on = s.list().options().group == g;
                let resp = ui.selectable_label(on, name);
                if on && focus == Some(ToolbarItem::GroupBy) {
                    focus_outline(ui, resp.rect, 3);
                }
                if resp.clicked() {
                    clicks.group = Some(g);
                }
            }
            if s.list().options().group == GroupBy::Workspace {
                ui.add_space(20.0);
                show_menu(ui, s, focus == Some(ToolbarItem::Show), c, &mut clicks);
            }
        });
    });
    clicks
}

/// The painted search box, `width` wide: a magnifier, the query (or the
/// placeholder) and, with the keyboard in it, a caret. Returns whether it
/// was clicked.
fn search_box(ui: &mut Ui, s: &OverviewState, width: f32, focused: bool, c: &ChromeColors) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(width, SEARCH_H), Sense::click());
    let painter = ui.painter_at(r.expand(2.0));
    painter.rect_filled(r, CornerRadius::same(6), c.hover);
    let glass = pos2(r.left() + 14.0, r.center().y - 1.0);
    let stroke = Stroke::new(1.5, c.text);
    painter.circle_stroke(glass, 4.5, stroke);
    painter.line_segment([glass + vec2(3.3, 3.3), glass + vec2(6.5, 6.5)], stroke);
    let text_left = r.left() + 28.0;
    let text_right = r.right() - 8.0;
    let font = egui::TextStyle::Body.resolve(ui.style());
    let text = painter.with_clip_rect(Rect::from_x_y_ranges(text_left..=text_right, r.y_range()));
    let caret_x = if s.list().options().query.is_empty() {
        text.text(
            pos2(text_left, r.center().y),
            Align2::LEFT_CENTER,
            "Search terminals",
            font.clone(),
            c.dim,
        );
        text_left
    } else {
        let galley =
            painter.layout_no_wrap(s.list().options().query.clone(), font.clone(), c.strong);
        // A query longer than the box shows its end, where the caret is.
        let start = text_left.min(text_right - galley.size().x - 2.0);
        let top = r.center().y - galley.size().y / 2.0;
        let right = start + galley.size().x;
        text.galley(pos2(start, top), galley, c.strong);
        right + 1.0
    };
    if focused {
        let half = font.size * 0.6;
        painter.line_segment(
            [
                pos2(caret_x, r.center().y - half),
                pos2(caret_x, r.center().y + half),
            ],
            Stroke::new(1.0, c.strong),
        );
        focus_outline(ui, r, 6);
    }
    resp.clicked()
}

/// The Show menu button and its menu: All, then the six statuses with
/// their markers and counts.
fn show_menu(
    ui: &mut Ui,
    s: &OverviewState,
    focused: bool,
    c: &ChromeColors,
    clicks: &mut ToolbarFeedback,
) {
    let styles = crate::chrome::menu_styles(ui.ctx(), c);
    let (resp, _) = egui::containers::menu::MenuButton::new(s.list().show_label())
        .config(styles.config())
        .ui(ui, |ui| {
            ui.set_min_width(180.0);
            for (f, label) in SHOW_FILTERS.iter().zip(s.list().show_labels()) {
                let (r, resp) =
                    ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
                let visuals = ui.visuals();
                if s.list().options().filter == *f {
                    ui.painter()
                        .rect_filled(r, CornerRadius::same(4), visuals.selection.bg_fill);
                } else if resp.hovered() {
                    ui.painter().rect_filled(
                        r,
                        CornerRadius::same(4),
                        visuals.widgets.hovered.weak_bg_fill,
                    );
                }
                let icon = pos2(r.left() + 6.0 + ICON_W / 2.0, r.center().y);
                if let StateFilter::Only(st) = f
                    && let Some(m) = marker(*st)
                {
                    paint_marker(ui.painter(), icon, m);
                }
                ui.painter().text(
                    pos2(r.left() + 6.0 + ICON_W + 6.0, r.center().y),
                    Align2::LEFT_CENTER,
                    label,
                    egui::TextStyle::Body.resolve(ui.style()),
                    c.strong,
                );
                if resp.clicked() {
                    clicks.filter = Some(*f);
                    ui.close();
                }
            }
        });
    if focused {
        focus_outline(ui, resp.rect, 3);
    }
    if resp.clicked() {
        clicks.show = true;
    }
}

/// The footer in `rect`: Clear all at the left when some terminal is
/// Done, Failed or New output. The row is there either way, so the list
/// never moves when it comes or goes. Returns whether it was clicked.
pub(super) fn footer(ui: &mut Ui, rect: Rect, s: &OverviewState) -> bool {
    if !s.clearable() {
        return false;
    }
    let mut clear = false;
    let builder = UiBuilder::new()
        .max_rect(rect)
        .layout(Layout::left_to_right(Align::Center));
    ui.scope_builder(builder, |ui| {
        clear = ui
            .button("Clear all")
            .on_hover_text("Mark every Done, Failed and New output terminal seen")
            .clicked();
    });
    clear
}
