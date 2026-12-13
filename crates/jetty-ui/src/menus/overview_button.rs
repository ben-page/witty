//! The Overview button at the menu bar's right end: its facts, badge and
//! measurements.

use egui::{Color32, Ui};
use jetty_protocol::StatusView;

use crate::chrome::ChromeColors;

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
/// sizes, measured once per font size, pixel density and count and kept in
/// the context (as `new_button` keeps its halves), so the bar does not lay
/// them out twice a frame to see whether the button fits. Galleys are not
/// kept: they point into egui's font atlas, which egui rebuilds when it
/// fills (epaint `Fonts::begin_pass`), and painting goes through egui's
/// own galley cache.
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

impl OverviewSizes {
    pub(super) fn of(ui: &Ui, count: u32) -> Self {
        let font = egui::TextStyle::Button.resolve(ui.style());
        let key = (
            font.size.to_bits(),
            ui.ctx().pixels_per_point().to_bits(),
            count,
        );
        let id = egui::Id::unique("jetty-overview-button");
        if let Some((k, sizes)) = ui.data(|d| d.get_temp::<((u32, u32, u32), Self)>(id))
            && k == key
        {
            return sizes;
        }
        let painter = ui.painter();
        let measure =
            |text: String, font| painter.layout_no_wrap(text, font, Color32::WHITE).size();
        let sizes = Self {
            label: measure(OVERVIEW.to_owned(), font),
            pill: badge_text(count).map(|text| measure(text, badge_font()) + PILL_PAD * 2.0),
        };
        ui.data_mut(|d| d.insert_temp(id, (key, sizes)));
        sizes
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
    painter.text(
        egui::pos2(x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        OVERVIEW,
        font,
        ink,
    );
    // Only a non-zero count lays out a badge.
    if let (Some(text), Some(size)) = (badge_text(count), sizes.pill) {
        let at = egui::pos2(
            x + sizes.label.x + BADGE_GAP,
            rect.center().y - size.y / 2.0,
        );
        let pill_rect = egui::Rect::from_min_size(at, size);
        painter.rect_filled(pill_rect, size.y / 2.0, marker);
        let ink = badge_text_color(colors, marker);
        let galley = painter.layout_no_wrap(text, badge_font(), ink);
        painter.galley(pill_rect.min + PILL_PAD, galley, ink);
    }
    response.clicked()
}
