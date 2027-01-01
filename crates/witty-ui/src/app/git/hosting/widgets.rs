//! Shared visual building blocks for Git hosting views, using Witty's perceptual
//! chrome colour roles (ADR 0058): pill sub-tabs, status pills, header/footer bars,
//! branch chips, accent/overflow menus, and structured selectable list rows.

use egui::containers::menu::MenuButton;
use egui::{
    Align2, Button, Color32, FontId, Frame, Margin, Rect, Response, RichText, Sense, Stroke, Ui,
    vec2,
};
use witty_protocol::hosting::ItemStateView;

use super::super::row;
use super::state_label;
use crate::hover::Hover as _;
use crate::{chrome::ChromeColors, line_text};

/// Primary accent-filled button matching Witty's Commit / Trust actions.
pub(in crate::app::git) fn accent_button(ui: &mut Ui, label: &str, c: &ChromeColors) -> Response {
    ui.add(Button::new(RichText::new(label).color(c.accent_text)).fill(c.accent))
}

/// Primary accent-filled menu button using Witty's styled popup menu chrome.
pub(super) fn accent_menu_button(
    ui: &mut Ui,
    label: &str,
    c: &ChromeColors,
    add_contents: impl FnOnce(&mut Ui),
) {
    let styles = crate::chrome::menu_styles(ui.ctx(), c);
    let button = Button::new(RichText::new(label).color(c.accent_text)).fill(c.accent);
    let _ = MenuButton::from_button(button)
        .config(styles.config())
        .ui(ui, add_contents);
}

/// Compact `⋯` overflow menu button for rare or secondary actions.
pub(in crate::app::git) fn overflow_menu(
    ui: &mut Ui,
    tooltip: &str,
    c: &ChromeColors,
    add_contents: impl FnOnce(&mut Ui),
) {
    let styles = crate::chrome::menu_styles(ui.ctx(), c);
    let button = Button::new(RichText::new("⋯").strong().color(c.strong));
    let (resp, _) = MenuButton::from_button(button)
        .config(styles.config())
        .ui(ui, add_contents);
    resp.hover_text(tooltip);
}

/// Draw a full-width section bar with a distinct surface fill and bottom divider line.
pub(in crate::app::git) fn bar_bottom_divider<R>(
    ui: &mut Ui,
    fill: Color32,
    margin: Margin,
    c: &ChromeColors,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> R {
    let out = Frame::new().fill(fill).inner_margin(margin).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        add_contents(ui)
    });
    let rect = out.response.rect;
    ui.painter()
        .hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, c.divider));
    out.inner
}

/// Draw a full-width footer strip with a distinct surface fill and top divider line.
pub(in crate::app::git) fn bar_top_divider<R>(
    ui: &mut Ui,
    fill: Color32,
    margin: Margin,
    c: &ChromeColors,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> R {
    let out = Frame::new().fill(fill).inner_margin(margin).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        add_contents(ui)
    });
    let rect = out.response.rect;
    ui.painter()
        .hline(rect.x_range(), rect.top(), Stroke::new(1.0, c.divider));
    out.inner
}

/// Pill sub-tab matching History's `inspector.rs` tab buttons.
pub(in crate::app::git) fn pill_tab(
    ui: &mut Ui,
    c: &ChromeColors,
    title: &str,
    badge: Option<usize>,
    active: bool,
) -> Response {
    let font = if active {
        crate::chrome::medium(13.5)
    } else {
        FontId::proportional(13.5)
    };
    let text_w = ui
        .fonts_mut(|f| f.layout_no_wrap(title.to_owned(), font.clone(), c.text))
        .size()
        .x;
    let badge_w = if badge.is_some() { 34.0 } else { 0.0 };
    let size = vec2((text_w + 22.0 + badge_w).ceil(), 30.0);
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, ui.is_enabled(), active, title));
    let (fill, edge, ink) = if active {
        (c.tab_active, c.tab_active_edge, c.tab_active_text)
    } else if r.hovered() || r.has_focus() {
        (c.tab_hover, c.tab_hover_edge, c.text)
    } else {
        (c.tab, c.tab_edge, c.tab_text)
    };
    let p = ui.painter();
    p.rect(
        rect,
        7.0,
        fill,
        Stroke::new(
            1.0,
            if r.has_focus() || (active && r.hovered()) {
                c.link_text
            } else {
                edge
            },
        ),
        egui::StrokeKind::Inside,
    );
    p.text(
        rect.left_center() + vec2(11.0, 0.0),
        Align2::LEFT_CENTER,
        title,
        font,
        ink,
    );
    if let Some(n) = badge {
        let mid = rect.right_center() - vec2(19.0, 0.0);
        let pill_fill = if active { c.well } else { c.pill };
        p.rect_filled(
            Rect::from_center_size(mid, vec2(26.0, 18.0)),
            8.0,
            pill_fill,
        );
        let label = if n > 999 {
            "999+".to_owned()
        } else {
            n.to_string()
        };
        p.text(
            mid,
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(11.0),
            c.text,
        );
    }
    r
}

/// Colors and label for an issue/PR state pill (always paired with visible text).
pub(super) fn state_badge_style(
    state: ItemStateView,
    draft: bool,
    c: &ChromeColors,
) -> (&'static str, Color32, Color32, Color32) {
    if draft {
        return ("Draft", c.scope_fill, c.divider, c.scope_text);
    }
    match state {
        ItemStateView::Open => (state_label(state), c.card, c.card_edge, c.status_text.done),
        ItemStateView::Merged => (state_label(state), c.pill_on, c.hint_lit_edge, c.link_text),
        ItemStateView::Closed => (state_label(state), c.card, c.card_edge, c.error_text),
        ItemStateView::All => (state_label(state), c.pill, c.divider, c.text),
    }
}

/// Inline status pill painted as a framed rounded badge.
pub(in crate::app::git) fn status_pill(
    ui: &mut Ui,
    label: &str,
    fill: Color32,
    edge: Color32,
    ink: Color32,
) {
    Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, edge))
        .corner_radius(10.0)
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(label).size(11.5).strong().color(ink));
        });
}

/// Compact rounded chip for metadata labels or tags.
pub(in crate::app::git) fn tag_chip(ui: &mut Ui, text: &str, mono: bool, c: &ChromeColors) {
    let mut rt = RichText::new(text).size(11.5).color(c.tab_text);
    if mono {
        rt = rt.monospace();
    }
    Frame::new()
        .fill(c.pill)
        .stroke(Stroke::new(1.0, c.divider))
        .corner_radius(4.0)
        .inner_margin(Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(rt);
        });
}

/// Compact metadata pill for the header bar (e.g. `origin · alice`).
pub(in crate::app::git) fn context_pill(ui: &mut Ui, text: &str, tooltip: &str, c: &ChromeColors) {
    Frame::new()
        .fill(c.pill)
        .stroke(Stroke::new(1.0, c.divider))
        .corner_radius(5.0)
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(12.0).color(c.tab_text));
        })
        .response
        .hover_text(tooltip);
}

/// Two-line structured list row for PRs/MRs and Issues, with clear bottom hairline,
/// left accent selection indicator, monospace number, title, status pill, and metadata.
#[allow(clippy::too_many_arguments)]
pub(super) fn item_list_row(
    ui: &mut Ui,
    number: u64,
    title: &str,
    meta: &str,
    state: ItemStateView,
    draft: bool,
    selected: bool,
    c: &ChromeColors,
) -> Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 58.0), Sense::click());
    let (badge_text, badge_fill, badge_edge, badge_ink) = state_badge_style(state, draft, c);

    if ui.is_rect_visible(rect) {
        row::background(ui, &response, selected, c);
        let p = ui.painter();
        p.hline(
            (rect.left() + 8.0)..=(rect.right() - 8.0),
            rect.bottom(),
            Stroke::new(1.0, c.divider),
        );

        let left = rect.left() + 12.0;
        let right = rect.right() - 10.0;
        let top_y = rect.top() + 19.0;
        let bot_y = rect.top() + 41.0;

        let badge_font = FontId::proportional(11.0);
        let badge_w = ui
            .fonts_mut(|f| f.layout_no_wrap(badge_text.to_owned(), badge_font.clone(), badge_ink))
            .size()
            .x
            + 14.0;
        let badge_rect = Rect::from_center_size(
            egui::pos2(right - badge_w * 0.5, top_y),
            vec2(badge_w, 18.0),
        );
        p.rect(
            badge_rect,
            9.0,
            badge_fill,
            Stroke::new(1.0, badge_edge),
            egui::StrokeKind::Inside,
        );
        p.text(
            badge_rect.center(),
            Align2::CENTER_CENTER,
            badge_text,
            badge_font,
            badge_ink,
        );

        let num_str = format!("#{number}");
        let num_font = FontId::monospace(12.0);
        let num_w = ui
            .fonts_mut(|f| f.layout_no_wrap(num_str.clone(), num_font.clone(), c.dim))
            .size()
            .x;
        let num_color = if selected { c.link_text } else { c.dim };
        p.text(
            egui::pos2(left, top_y),
            Align2::LEFT_CENTER,
            &num_str,
            num_font,
            num_color,
        );

        let title_left = left + num_w + 8.0;
        let title_right = (badge_rect.left() - 8.0).max(title_left);
        let title_font = crate::chrome::medium(13.0);
        line_text::paint(
            p,
            title,
            title_left,
            title_right,
            top_y,
            (&title_font, c.strong),
        );

        let meta_color = if selected { c.text } else { c.dim };
        let meta_font = FontId::proportional(12.0);
        line_text::paint(p, meta, left, right, bot_y, (&meta_font, meta_color));
    }

    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::Button,
            ui.is_enabled(),
            selected,
            format!("#{number} {title}, {badge_text}"),
        )
    });
    response.hover_text(format!("#{number} {title}\n{meta}"))
}

/// Format an ISO-8601 timestamp compactly (date portion) for preview headers.
pub(super) fn short_date(ts: &str) -> &str {
    ts.split_once('T').map_or(ts, |(d, _)| d)
}
