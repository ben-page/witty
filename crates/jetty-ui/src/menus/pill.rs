//! The "Jetty mode" pill at the menu bar's right end, left of the Overview
//! button: lit while Jetty mode is on, an outline while it is off. A click is
//! the Command that the Jetty Mode entry runs.

use egui::Ui;

use super::bar::MenuPick;
use super::overview_button::{OverviewButton, OverviewSizes, overview_button, overview_height};
use crate::chords::chord_label;
use crate::chrome::ChromeColors;
use crate::command::{Command, WindowFacts};
use crate::kept_text;

/// The pill's text.
const LABEL: &str = "Jetty mode";
/// Space between the pill and the Overview button.
const GAP: f32 = 22.0;
/// Space inside the pill, left and right of its text.
const PAD_X: f32 = 10.0;

/// The pill's tooltip: what the state means and how to flip it, naming the
/// chord when the toggle has one.
#[must_use]
pub fn pill_tooltip(on: bool, chord: Option<&str>) -> String {
    let (head, tail) = if on {
        (
            "Jetty mode is on: Jetty's menu chords and shortcuts work.",
            "to give every key to the program.",
        )
    } else {
        (
            "Jetty mode is off: every key goes to the program.",
            "to turn Jetty's keys back on.",
        )
    };
    match chord {
        Some(chord) => format!("{head} Click or press {chord} {tail}"),
        None => format!("{head} Click {tail}"),
    }
}

/// The pill's width: its text and the padding.
fn pill_width(ui: &Ui) -> f32 {
    let font = egui::TextStyle::Button.resolve(ui.style());
    kept_text::text(ui.ctx(), LABEL, &font).size().x + PAD_X * 2.0
}

/// Draws the pill; true when clicked. `tooltip` runs only while the tooltip
/// is shown, so nothing is formatted per frame.
pub(super) fn jetty_pill(
    ui: &mut Ui,
    colors: &ChromeColors,
    on: bool,
    tooltip: impl FnOnce() -> String,
) -> bool {
    let size = egui::vec2(pill_width(ui), overview_height(ui));
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, LABEL));
    // Rounder than half the height: egui clamps it to a full pill.
    let radius = 255;
    let painter = ui.painter();
    let ink = if on {
        painter.rect_filled(rect, radius, colors.pill_on);
        colors.text
    } else {
        painter.rect_stroke(
            rect,
            radius,
            egui::Stroke::new(1.0, colors.hint_edge),
            egui::StrokeKind::Inside,
        );
        if response.hovered() {
            colors.text
        } else {
            colors.dim
        }
    };
    let font = egui::TextStyle::Button.resolve(ui.style());
    let centre = egui::Align2::CENTER_CENTER;
    kept_text::paint(painter, rect.center(), centre, LABEL, &font, ink);
    response.clone().on_hover_ui(|ui| {
        ui.label(tooltip());
    });
    response.clicked()
}

/// The bar's right end: the Overview button and the pill left of it, each
/// drawn only when it fits beside the menus (never over them). Returns what
/// a click picked.
pub(super) fn right_end(
    ui: &mut Ui,
    cx: &WindowFacts<'_>,
    colors: &ChromeColors,
    overview: OverviewButton,
) -> Option<MenuPick> {
    // Nothing is measured for a button that is not drawn.
    let sizes = overview
        .shown
        .then(|| OverviewSizes::of(ui, overview.count));
    let button_w = sizes.map_or(0.0, |s| s.width(ui));
    let gap = if overview.shown { GAP } else { 0.0 };
    let pill_fits = ui.available_width() >= button_w + gap + pill_width(ui);
    if !(pill_fits || overview.shown && ui.available_width() >= button_w) {
        return None;
    }
    let mut picked = None;
    // One menu button's height, so the labels share the titles' line (the
    // bar's row is taller; centring in it sits low).
    let size = egui::vec2(ui.available_width(), overview_height(ui));
    let layout = egui::Layout::right_to_left(egui::Align::Center);
    ui.allocate_ui_with_layout(size, layout, |ui| {
        if let Some(sizes) = sizes {
            if overview_button(ui, colors, overview, sizes) {
                picked = Some(MenuPick::Run(Command::OpenOverview));
            }
            if pill_fits {
                ui.add_space(GAP - ui.spacing().item_spacing.x);
            }
        }
        if pill_fits {
            let on = cx.jetty_mode;
            let tip = || {
                let chord = chord_label(cx.bindings, jetty_config::Action::ToggleJettyMode);
                pill_tooltip(on, chord.as_deref())
            };
            if jetty_pill(ui, colors, on, tip) {
                picked = Some(MenuPick::Run(Command::ToggleJettyMode));
            }
        }
    });
    picked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_frame::HeadlessUi;

    #[test]
    fn a_hidden_overview_button_is_not_measured() {
        let colors = crate::chrome::chrome_colors(&jetty_config::ColorScheme::default());
        let kept = |shown| {
            let overview = OverviewButton {
                count: 3,
                open: false,
                shown,
            };
            let mut h = HeadlessUi::new(egui::vec2(800.0, 200.0));
            h.frame(Vec::new(), |ui| {
                right_end(ui, &WindowFacts::empty(), &colors, overview);
            });
            kept_text::len(&h.ctx)
        };
        assert_eq!(kept(true), 3, "the pill's label, Overview, the count");
        assert_eq!(kept(false), 1, "the pill's label alone");
    }
}
