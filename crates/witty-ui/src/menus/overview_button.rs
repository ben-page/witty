//! The Overview button at the menu bar's right end: its facts, badge and
//! measurements.

use std::sync::Arc;

use egui::{Color32, Galley, Ui};
use witty_protocol::StatusView;

use crate::chrome::ChromeColors;
use crate::kept_text;

/// The Overview button at the bar's right end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OverviewButton {
    /// Terminals that need the user (the badge); 0 draws no badge.
    pub count: u32,
    /// The Overview is open (the button is drawn pressed).
    pub open: bool,
    /// Draw the button. False in a window with no workspace, where the
    /// Overview is all the window shows and the button would close it.
    pub shown: bool,
}

/// The badge's text: nothing for 0, the count up to 99, then `99+`.
#[must_use]
pub fn badge_text(count: u32) -> Option<String> {
    match count {
        0 => None,
        1..=99 => Some(count.to_string()),
        _ => Some("99+".to_owned()),
    }
}

/// The height of a menu button: its text plus the button padding.
pub(super) fn overview_height(ui: &Ui) -> f32 {
    let text = ui.text_style_height(&egui::TextStyle::Button);
    (text + ui.spacing().button_padding.y * 2.0).max(ui.spacing().interact_size.y)
}

/// The badge text's colour: the menu bar's fill or strong text, whichever
/// contrasts more with the Needs-you marker's colour (the fill alone is
/// unreadable on a light scheme), else black or white.
pub(super) fn badge_text_color(colors: &ChromeColors, marker: Color32) -> Color32 {
    let ratio = |c: Color32| crate::chrome::contrast32(c, marker);
    let best = if ratio(colors.menu_bar) >= ratio(colors.strong) {
        colors.menu_bar
    } else {
        colors.strong
    };
    if ratio(best) >= crate::chrome::MIN_CONTRAST {
        return best;
    }
    // A scheme whose colours both sit near the marker's (solarized-light).
    if ratio(Color32::BLACK) >= ratio(Color32::WHITE) {
        Color32::BLACK
    } else {
        Color32::WHITE
    }
}

/// The Overview button's measurements: the label's and the badge pill's
/// sizes, from their kept galleys.
#[derive(Clone, Copy)]
pub(super) struct OverviewSizes {
    label: egui::Vec2,
    pill: Option<egui::Vec2>,
}

/// The Overview button's label.
const OVERVIEW: &str = "Overview";
/// Space inside the badge's pill.
const PILL_PAD: egui::Vec2 = egui::vec2(6.0, 1.0);
/// Space between the Overview label and its badge.
const BADGE_GAP: f32 = 6.0;

/// The badge's font.
fn badge_font() -> egui::FontId {
    crate::chrome::medium(11.0)
}

/// The badge's kept text, formatted only when the count changes; none for 0.
fn count_galley(ctx: &egui::Context, count: u32) -> Option<Arc<Galley>> {
    (count > 0).then(|| {
        kept_text::keyed(ctx, ("overview count", count), &badge_font(), || {
            badge_text(count).unwrap_or_default()
        })
    })
}

impl OverviewSizes {
    pub(super) fn of(ui: &Ui, count: u32) -> Self {
        let font = egui::TextStyle::Button.resolve(ui.style());
        Self {
            label: kept_text::text(ui.ctx(), OVERVIEW, &font).size(),
            pill: count_galley(ui.ctx(), count).map(|text| text.size() + PILL_PAD * 2.0),
        }
    }

    /// The button's width: the label, the badge and the button padding.
    pub(super) fn width(&self, ui: &Ui) -> f32 {
        let content = self.label.x + self.pill.map_or(0.0, |p| BADGE_GAP + p.x);
        content + ui.spacing().button_padding.x * 2.0
    }
}

/// Draws the Overview button and its badge; true when clicked.
pub(super) fn overview_button(
    ui: &mut Ui,
    colors: &ChromeColors,
    overview: OverviewButton,
    sizes: OverviewSizes,
) -> bool {
    // The menu bar's button padding, so the label lines up with the titles.
    let pad = ui.spacing().button_padding;
    let marker = crate::status::marker(StatusView::NeedsYou).map_or(colors.text, |m| m.color);
    let height = overview_height(ui);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(sizes.width(ui), height), egui::Sense::click());
    let count = overview.count;
    response.widget_info(|| {
        let label = match (count, badge_text(count)) {
            (1, _) => "Overview, 1 terminal needs you".to_owned(),
            (_, Some(n)) => format!("Overview, {n} terminals need you"),
            (_, None) => OVERVIEW.to_owned(),
        };
        egui::WidgetInfo::labeled(egui::Role::Button, true, label)
    });
    let fill = if overview.open {
        colors.active
    } else if response.hovered() {
        colors.hover
    } else {
        Color32::TRANSPARENT
    };
    // Like the menu titles: strong when hovered or open.
    let ink = if overview.open || response.hovered() {
        colors.strong
    } else {
        colors.text
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 6.0, fill);
    let font = egui::TextStyle::Button.resolve(ui.style());
    let x = rect.left() + pad.x;
    kept_text::paint(
        painter,
        egui::pos2(x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        OVERVIEW,
        &font,
        ink,
    );
    // Only a non-zero count has a badge.
    if let (Some(text), Some(size)) = (count_galley(ui.ctx(), count), sizes.pill) {
        let at = egui::pos2(
            x + sizes.label.x + BADGE_GAP,
            rect.center().y - size.y / 2.0,
        );
        let pill_rect = egui::Rect::from_min_size(at, size);
        painter.rect_filled(pill_rect, size.y / 2.0, marker);
        let ink = badge_text_color(colors, marker);
        painter.galley(pill_rect.min + PILL_PAD, text, ink);
    }
    response.clicked()
}
