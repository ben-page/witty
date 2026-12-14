//! The look of a profile's page's rows, as the catalogue's rows look: a
//! field's row (the changed dot, the label with its hint, the control
//! column at the right), a row whose control goes under its label, one line
//! of a control column, and the message area under a row.

use egui::{Align, Layout, RichText, Sense, TextStyle, Ui, vec2};

use super::super::editors::field_message;
use super::super::page::{DOT_R, DOT_W, ROW_GAP, ROW_PAD, SMALL_PT};
use crate::chrome::ChromeColors;

/// The widest a row's control column gets, in points.
const CONTROL_W: f32 = 300.0;
/// The most of the page's width the control column takes.
const CONTROL_SHARE: f32 = 0.6;

/// One field's row, after the space above it: the changed dot, the label
/// with `hint` under it, and `control` drawn top-down at the right of the
/// control column. The caller adds what goes under it (a message area) and
/// the space below. What `control` returned.
pub(super) fn row<R>(
    ui: &mut Ui,
    label: &str,
    hint: Option<&str>,
    dot: bool,
    chrome: &ChromeColors,
    control: impl FnOnce(&mut Ui) -> R,
) -> R {
    let width = ui.available_width();
    let control_w = CONTROL_W.min(width * CONTROL_SHARE);
    let label_w = (width - control_w - ROW_GAP - DOT_W - 6.0).max(0.0);
    let line_h = ui.text_style_height(&TextStyle::Body);
    ui.add_space(ROW_PAD);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        dot_at(ui, line_h, dot, chrome);
        label_column(ui, label_w, label, hint, chrome);
        ui.add_space(ROW_GAP - 6.0);
        let size = vec2(ui.available_width(), 0.0);
        ui.allocate_ui_with_layout(size, Layout::top_down(Align::Max), control)
            .inner
    })
    .inner
}

/// A row whose control is too wide to sit beside its label: the changed
/// dot, then the label with `hint` under it across the row. The caller
/// draws the control under it.
pub(super) fn wide_label(ui: &mut Ui, label: &str, hint: &str, dot: bool, chrome: &ChromeColors) {
    let line_h = ui.text_style_height(&TextStyle::Body);
    ui.add_space(ROW_PAD);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        dot_at(ui, line_h, dot, chrome);
        label_column(ui, ui.available_width(), label, Some(hint), chrome);
    });
}

/// The changed dot's column, `line_h` high, with the dot when `dot`.
fn dot_at(ui: &mut Ui, line_h: f32, dot: bool, chrome: &ChromeColors) {
    let (at, _) = ui.allocate_exact_size(vec2(DOT_W, line_h), Sense::hover());
    if dot {
        ui.painter()
            .circle_filled(at.center(), DOT_R, chrome.strong);
    }
}

/// A row's label with `hint` under it, wrapped in `width`.
fn label_column(ui: &mut Ui, width: f32, label: &str, hint: Option<&str>, chrome: &ChromeColors) {
    ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(RichText::new(label).color(chrome.strong));
        if let Some(hint) = hint {
            let hint = RichText::new(hint).size(SMALL_PT).color(chrome.dim);
            ui.add(egui::Label::new(hint).wrap());
        }
    });
}

/// One line of a control column, as tall as a control, laid out right to
/// left as the catalogue's controls are.
pub(super) fn line<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), add)
        .inner
}

/// The message area under a row, in line with its label, then the space
/// below the row.
pub(super) fn message(ui: &mut Ui, problem: Option<&str>, chrome: &ChromeColors) {
    ui.horizontal_top(|ui| {
        ui.add_space(DOT_W + 6.0);
        field_message(ui, problem, chrome);
    });
    ui.add_space(ROW_PAD);
}
