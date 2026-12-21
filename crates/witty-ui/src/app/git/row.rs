//! Shared feedback for selectable Git rows. Each line has its own room for an ellipsis.
use super::icons::Icon;
use crate::{chrome::ChromeColors, line_text};
use egui::{Color32, FontId, Response, Ui, vec2};

pub(super) const INDENT: f32 = 12.;

/// The optional marker uses the space before the icon. It never moves the label.
pub(super) struct Columns {
    pub marker: egui::Pos2,
    pub icon: egui::Pos2,
    pub label: f32,
}

pub(super) fn columns(rect: egui::Rect, indent: f32) -> Columns {
    let left = rect.left_center() + vec2(indent, 0.);
    Columns {
        marker: left + vec2(4., 0.),
        icon: left + vec2(21., 0.),
        label: left.x + 35.,
    }
}

pub(super) const FILE: f32 = 22.;
pub(super) const ITEM: f32 = 24.;

pub(super) fn background(ui: &Ui, r: &Response, active: bool, c: &ChromeColors) {
    if active || r.hovered() || r.has_focus() {
        ui.painter()
            .rect_filled(r.rect, 3.0, if active { c.active } else { c.hover });
    }
    if active {
        let mut mark = r.rect.shrink2(vec2(0.0, 4.0));
        mark.set_width(3.0);
        ui.painter().rect_filled(mark, 1.0, c.accent);
    }
    if r.has_focus() {
        ui.painter().rect_stroke(
            r.rect,
            3.0,
            egui::Stroke::new(1.0, c.accent),
            egui::StrokeKind::Inside,
        );
    }
}

pub(super) fn navigation(
    ui: &mut Ui,
    id: egui::Id,
    title: &str,
    detail: &str,
    active: bool,
    c: &ChromeColors,
) -> Response {
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), 40.0));
    let response = ui.interact(rect, id, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        background(ui, &response, active, c);
        let text = |s: &str, y, font, color| {
            line_text::paint(
                ui.painter(),
                s,
                rect.left() + 10.0,
                rect.right() - 6.0,
                rect.center().y + y,
                (&font, color),
            );
        };
        text(title, -8.0, FontId::proportional(13.0), c.strong);
        text(
            detail,
            8.0,
            FontId::proportional(12.0),
            if active { c.link_text } else { c.text },
        );
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            ui.is_enabled(),
            format!("{title}, {detail}"),
        )
    });
    response
}

pub(super) fn file(
    ui: &Ui,
    response: &Response,
    active: bool,
    code: char,
    name: &str,
    color: Color32,
    c: &ChromeColors,
) {
    background(ui, response, active, c);
    let cell = response.rect.shrink2(vec2(9.0, 0.0));
    let y = cell.center().y;
    let cols = columns(response.rect, 0.);
    let icon = if name.ends_with('/') {
        Icon::Folder
    } else {
        Icon::File
    };
    icon.paint(ui, cols.icon, c.dim);
    let status = code.to_string();
    line_text::paint(
        ui.painter(),
        &status,
        cell.right() - 13.,
        cell.right(),
        y,
        (&FontId::monospace(12.0), color),
    );
    line_text::paint(
        ui.painter(),
        name,
        cols.label,
        cell.right() - 18.,
        y,
        (
            &FontId::proportional(13.0),
            if active { c.strong } else { c.text },
        ),
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            ui.is_enabled(),
            format!("{code} {name}"),
        )
    });
}

/// The three pages stay in reach even when a repository has many refs.
pub(super) fn page(
    ui: &mut Ui,
    title: &str,
    count: Option<usize>,
    active: bool,
    c: &ChromeColors,
) -> Response {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 36.0), egui::Sense::click());
    let color = if !ui.is_enabled() {
        c.dim
    } else if active {
        c.link_text
    } else {
        c.strong
    };
    background(ui, &response, active, c);
    let p = ui.painter();
    let cols = columns(rect, 0.);
    let mid = cols.icon;
    let stroke = egui::Stroke::new(1.4, color);
    if title == "Terminals" {
        Icon::Terminal.paint(ui, mid, color);
        number(ui, rect, count.unwrap_or_default(), color);
    } else if title == "Hosting" {
        Icon::Remote.paint(ui, mid, color);
        if let Some(count) = count
            && count > 0
        {
            number(ui, rect, count, color);
        }
    } else if let Some(count) = count {
        // Document with two lines.
        p.rect_stroke(
            egui::Rect::from_center_size(mid, vec2(11.0, 14.0)),
            1.5,
            stroke,
            egui::StrokeKind::Middle,
        );
        for y in [-2.0, 2.0] {
            p.line_segment([mid + vec2(-3.0, y), mid + vec2(3.0, y)], stroke);
        }
        if count > 0 {
            number(ui, rect, count, color);
        }
    } else {
        p.circle_stroke(mid, 7.0, stroke);
        p.line_segment([mid - vec2(0.0, 4.5), mid], stroke);
        p.line_segment([mid, mid + vec2(3.5, 2.0)], stroke);
    }
    line_text::paint(
        p,
        title,
        cols.label,
        rect.right() - 36.0,
        mid.y,
        (&FontId::proportional(14.0), color),
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Tab, ui.is_enabled(), active, title)
    });
    response
}

fn number(ui: &Ui, rect: egui::Rect, count: usize, color: Color32) {
    ui.painter().text(
        rect.right_center() - vec2(8.0, 0.0),
        egui::Align2::RIGHT_CENTER,
        count.to_string(),
        FontId::proportional(12.0),
        color,
    );
}

pub(super) fn section(
    ui: &mut Ui,
    label: &str,
    count: usize,
    open: &mut bool,
    c: &ChromeColors,
) -> Response {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 28.0), egui::Sense::click());
    if count > 0 && response.clicked() {
        *open = !*open;
    }
    if ui.is_rect_visible(rect) {
        background(ui, &response, false, c);
        let cols = columns(rect, 0.);
        if count > 0 {
            chevron(ui, cols.marker, *open, c);
        }
        let icon = match label {
            "Worktrees" => Icon::Worktree,
            "Branches" => Icon::Branch,
            "Tags" => Icon::Tag,
            "Stashes" => Icon::Stash,
            "Submodules" => Icon::Module,
            _ => Icon::Remote,
        };
        icon.paint(ui, cols.icon, c.dim);
        line_text::paint(
            ui.painter(),
            label,
            cols.label,
            rect.right() - 40.0,
            cols.icon.y,
            (&FontId::proportional(14.0), c.strong),
        );
        number(ui, rect, count, c.text);
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            ui.is_enabled(),
            format!("{label}, {count}"),
        )
    });
    response
}

pub(super) fn chevron(ui: &Ui, mid: egui::Pos2, open: bool, c: &ChromeColors) {
    let points = if open {
        [(-3., -1.5), (0., 1.5), (3., -1.5)]
    } else {
        [(-1.5, -3.), (1.5, 0.), (-1.5, 3.)]
    };
    marker(ui, mid, points, c);
}

pub(super) fn check(ui: &Ui, mid: egui::Pos2, c: &ChromeColors) {
    marker(ui, mid, [(-4., 0.), (-1., 3.), (4., -3.)], c);
}

fn marker(ui: &Ui, mid: egui::Pos2, points: [(f32, f32); 3], c: &ChromeColors) {
    ui.painter().add(egui::Shape::line(
        points.into_iter().map(|(x, y)| mid + vec2(x, y)).collect(),
        egui::Stroke::new(1.1, c.dim),
    ));
}
