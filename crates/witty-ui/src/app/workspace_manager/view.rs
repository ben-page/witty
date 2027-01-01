//! Shared heading, list surfaces and the aligned columns of the workspace table.

use egui::{Align2, Button, Color32, FontId, Frame, Popup, Rect, Response, Sense, Ui, pos2, vec2};

use super::super::icons::Icon;
use crate::chrome::ChromeColors;
use crate::hover::Hover as _;
use crate::kept_text::{cut, paint, paint_galley};

pub(super) const HEIGHT: f32 = 34.;
const MENU: f32 = 48.;

pub(super) fn title(ui: &mut Ui, c: &ChromeColors, title: &str, root: bool) {
    let (fill, ink, icon) = if root {
        (c.scope_fill, c.scope_text, Icon::Folder)
    } else {
        (c.accent, c.accent_text, Icon::Terminal)
    };
    let (rect, _) = ui.allocate_exact_size(vec2(30., 30.), Sense::hover());
    ui.painter().rect_filled(rect, 8., fill);
    icon.paint(ui, rect.center(), ink);
    ui.heading(egui::RichText::new(title).color(c.strong));
}

pub(super) fn well(ui: &mut Ui, c: &ChromeColors, body: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(c.well)
        .corner_radius(9.)
        .inner_margin(6.)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.;
            body(ui);
        });
}

fn cell(ui: &Ui, rect: Rect, text: &str, ink: Color32) -> bool {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let shown = cut(ui.ctx(), text, &font, rect.width().max(0.), |ch| {
        crate::tabs::char_width(ui, ch, &font)
    });
    paint_galley(
        ui.painter(),
        rect.left_center(),
        Align2::LEFT_CENTER,
        shown.galley,
        ink,
    );
    shown.cut
}

struct Columns {
    name: Rect,
    path: Rect,
    status: Rect,
}

impl Columns {
    fn new(rect: Rect) -> Self {
        let col = |x, end| Rect::from_x_y_ranges(x..=end, rect.y_range());
        let left = rect.left() + 38.;
        let right = rect.right() - 86.;
        let split = left + ((right - left) * 0.32).min(280.);
        Self {
            name: col(left, split - 12.),
            path: col(split, right - 10.),
            status: col(right, rect.right() - 8.),
        }
    }
}

pub(super) fn header(ui: &mut Ui, c: &ChromeColors) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.), Sense::hover());
    ui.painter().rect_filled(rect, 5., c.hint_lit);
    let cols = Columns::new(Rect::from_min_max(rect.min, rect.max - vec2(MENU, 0.)));
    for (r, label) in [
        (cols.name, "Name"),
        (cols.path, "Path"),
        (cols.status, "Status"),
    ] {
        paint(
            ui.painter(),
            r.left_center(),
            Align2::LEFT_CENTER,
            label,
            &FontId::proportional(12.),
            c.strong,
        );
    }
}

/// The whole row except its action menu is one click target.
pub(super) fn item(
    ui: &mut Ui,
    c: &ChromeColors,
    label: &str,
    selected: bool,
    menu: bool,
) -> Response {
    let width = ui.available_width() - if menu { MENU } else { 0. };
    let (rect, r) = ui.allocate_exact_size(vec2(width.max(0.), HEIGHT), Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
    if selected || r.has_focus() || r.hovered() || r.context_menu_opened() {
        let fill = if selected {
            c.highlight
        } else if r.has_focus() {
            c.selection
        } else {
            c.hover
        };
        ui.painter().rect_filled(rect, 6., fill);
    }
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(super) fn actions(
    ui: &mut Ui,
    label: &str,
    root: Option<Response>,
    menu: impl FnOnce(&mut Ui),
) {
    let button = ui
        .add(Button::new("…").frame_when_inactive(false))
        .hover_text(label);
    let trigger = if let Some(row) = root {
        button.union(row)
    } else {
        button
    };
    Popup::menu(&trigger).show(menu);
}

pub(super) fn folder(ui: &mut Ui, c: &ChromeColors, name: &str, root: bool) -> Response {
    let row = item(ui, c, name, false, root);
    let ink = c.status_text.needs_you;
    Icon::Folder.paint(ui, row.rect.left_center() + vec2(18., 0.), ink);
    let mut rect = row.rect.shrink2(vec2(8., 0.));
    rect.min.x += 30.;
    if !root {
        let mid = rect.right_center() - vec2(9., 0.);
        ui.painter().add(egui::Shape::line(
            vec![mid - vec2(3., 4.), mid + vec2(1., 0.), mid + vec2(-3., 4.)],
            egui::Stroke::new(1.5, c.dim),
        ));
        rect.max.x -= 24.;
    }
    if cell(ui, rect, name, c.strong) {
        row.hover_text(name)
    } else {
        row
    }
}

#[derive(Clone, Copy)]
pub(super) enum Status {
    Saved,
    Running,
    Current,
    Hidden,
}

impl Status {
    pub(super) fn draw(
        self,
        ui: &Ui,
        c: &ChromeColors,
        row: &Response,
        name: &str,
        path: &str,
        selected: bool,
    ) {
        let cols = Columns::new(row.rect);
        let (label, fill, ink) = match self {
            Self::Saved => ("Saved", c.pill_on, c.text),
            Self::Running => ("Running", c.card_header, c.status_text.done),
            Self::Current => ("Current", c.accent, c.accent_text),
            Self::Hidden => ("Hidden", c.scope_fill, c.scope_text),
        };
        let (icon, color) = match self {
            Self::Saved => (Icon::Folder, c.link_text),
            Self::Hidden => (Icon::Folder, c.dim),
            Self::Running | Self::Current => (Icon::Terminal, c.status_text.done),
        };
        let foreground = |normal| if selected { c.highlight_text } else { normal };
        icon.paint(
            ui,
            row.rect.left_center() + vec2(18., 0.),
            foreground(color),
        );
        let short_name = cell(ui, cols.name, name, foreground(c.strong));
        let short_path = cell(ui, cols.path, path, foreground(c.text));
        if short_name || short_path {
            row.clone().hover_ui(|ui| {
                ui.strong(name);
                if !path.is_empty() {
                    ui.label(path);
                }
            });
        }
        let mid = pos2(cols.status.center().x, row.rect.center().y);
        ui.painter()
            .rect_filled(Rect::from_center_size(mid, vec2(78., 22.)), 11., fill);
        paint(
            ui.painter(),
            mid,
            Align2::CENTER_CENTER,
            label,
            &FontId::proportional(12.5),
            ink,
        );
    }
}
