//! The look the settings dialog's pages share for a row: the changed dot, the
//! label column beside it and the indent under the label. The catalogue's
//! rows ([`super::page`]), the Shortcuts page's ([`super::shortcuts_page`])
//! and a profile's page's ([`super::profile_page`]) draw them here, each
//! keeping its own column widths and row pads, so a dot and a label sit in
//! the same place on every page.

use egui::{Align, Layout, Sense, Ui, vec2};

use crate::chrome::ChromeColors;

/// The space between a row's label column and its control, in points.
pub(super) const ROW_GAP: f32 = 16.0;
/// The width kept before each label for the changed dot, in points.
pub(super) const DOT_W: f32 = 8.0;
/// The changed dot's radius, in points.
pub(super) const DOT_R: f32 = 3.0;
/// The space between the dot's column and the label, in points.
pub(super) const DOT_GAP: f32 = 6.0;

/// The changed dot's column, `line_h` high, with the dot when `dot`. The
/// row's item spacing after it is its [`DOT_GAP`].
pub(super) fn changed_dot(ui: &mut Ui, line_h: f32, dot: bool, chrome: &ChromeColors) {
    let (at, _) = ui.allocate_exact_size(vec2(DOT_W, line_h), Sense::hover());
    if dot {
        ui.painter()
            .circle_filled(at.center(), DOT_R, chrome.strong);
    }
}

/// A row's label column `width` wide, drawn top-down by `lines` with the
/// lines 2 points apart. What `lines` returned.
pub(super) fn label_column<R>(ui: &mut Ui, width: f32, lines: impl FnOnce(&mut Ui) -> R) -> R {
    ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = 2.0;
        lines(ui)
    })
    .inner
}

/// What goes under a row's label, in line with it: `add` after the dot's
/// column and its gap. What `add` returned.
pub(super) fn under_label<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal_top(|ui| {
        ui.add_space(DOT_W + DOT_GAP);
        add(ui)
    })
    .inner
}
