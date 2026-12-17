//! The settings dialog's number controls: a whole number, a number (a
//! percentage when the entry says so) and a slider with its value box, each
//! in a field's look, snapped to its step within its range.

use egui::{Align, DragValue, Layout, Slider, SliderClamping, Ui};
use witty_config::SettingValue;

use crate::chrome::{ChromeColors, field_look};

/// Width of a slider's value box, in points: room for "1200" and its
/// padding, so the rail's length does not change with the value.
const SLIDER_VALUE_W: f32 = 52.0;

/// A whole number: a drag value (or typed) in a field's look, and its unit,
/// snapped to the step within the range. A value outside the range is shown
/// as it is until the user changes it.
pub(super) fn int_value(
    ui: &mut Ui,
    n: i64,
    (min, max, step): (i64, i64, i64),
    unit: &str,
    chrome: &ChromeColors,
) -> Option<SettingValue> {
    if !unit.is_empty() {
        ui.label(unit);
    }
    let mut v = n;
    #[allow(clippy::cast_precision_loss)] // a drag speed: precision is irrelevant
    let speed = step as f64 / 4.0;
    let drag = DragValue::new(&mut v)
        .range(min..=max)
        .clamp_existing_to_range(false)
        .update_while_editing(false)
        .speed(speed);
    let resp = field_look(ui, chrome, |ui| ui.add(drag));
    resp.changed()
        .then(|| SettingValue::Int(snap_int(v, min, max, step)))
}

/// A number: a drag value (or typed) in a field's look, a percentage ×100
/// with "%" when `percent`, snapped to the step within the range. A value
/// outside the range is shown as it is until the user changes it.
pub(super) fn float_value(
    ui: &mut Ui,
    v: f64,
    (min, max, step): (f64, f64, f64),
    percent: bool,
    chrome: &ChromeColors,
) -> Option<SettingValue> {
    let k = if percent { 100.0 } else { 1.0 };
    let mut shown = v * k;
    let mut drag = DragValue::new(&mut shown)
        .range(min * k..=max * k)
        .clamp_existing_to_range(false)
        .update_while_editing(false)
        .speed(step * k / 4.0)
        .max_decimals(decimals(step * k));
    if percent {
        drag = drag.suffix("%");
    }
    let resp = field_look(ui, chrome, |ui| ui.add(drag));
    resp.changed()
        .then(|| SettingValue::Float(snap_float(shown / k, min, max, step)))
}

/// A number on a slider over `min..=max` with its value box right of the
/// rail (dragged or typed), filling the control column, snapped to the step
/// within the range. A value outside the range is shown as it is until the
/// user changes it. The rail is a trough in the `field` fill and its fill
/// up to the handle is quiet: `active`, a pressed control's, not egui's
/// selection colour. The value box is a field ([`field_look`]).
pub(super) fn slider_value(
    ui: &mut Ui,
    v: f64,
    (min, max, step): (f64, f64, f64),
    chrome: &ChromeColors,
) -> Option<SettingValue> {
    let mut shown = v;
    let width = ui.available_width();
    // The column is right to left; the slider reads left to right, rail
    // first, and fills the column so its right edge is the other controls'.
    let resp = field_look(ui, chrome, |ui| {
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let v = ui.visuals_mut();
            // egui paints the rail (and the handle at rest) in the inactive
            // fill and the trailing fill in the selection's, which the value
            // box's text selection uses too: `active` shows on the `field`
            // rail in a dark and a light scheme, and `strong` reads on it
            // (`highlight_text` does not on every scheme).
            v.widgets.inactive.bg_fill = chrome.field;
            v.selection.bg_fill = chrome.active;
            v.selection.stroke.color = chrome.strong;
            let spacing = ui.spacing_mut();
            spacing.interact_size.x = SLIDER_VALUE_W;
            spacing.slider_width = (width - SLIDER_VALUE_W - spacing.item_spacing.x).max(0.0);
            ui.add(
                Slider::new(&mut shown, min..=max)
                    .step_by(step)
                    .clamping(SliderClamping::Edits)
                    .update_while_editing(false)
                    .max_decimals(decimals(step))
                    .trailing_fill(true),
            )
        })
        .inner
    });
    resp.changed()
        .then(|| SettingValue::Float(snap_float(shown, min, max, step)))
}

/// The decimal places `step` needs: 0 for 10, 1 for 0.5, 2 for 0.05 (at
/// most 6).
fn decimals(step: f64) -> usize {
    (0..=6)
        .find(|&d| {
            let s = step * 10f64.powi(d);
            (s - s.round()).abs() < 1e-9
        })
        .and_then(|d| usize::try_from(d).ok())
        .unwrap_or(6)
}

/// `v` rounded to a whole number of `step`s, within `min..=max`. The result
/// is rounded to the step's decimal places, so a value dragged back to the
/// file's (0.9) is exactly that, not 0.9000000000000001, and its edit
/// clears.
pub(super) fn snap_float(v: f64, min: f64, max: f64, step: f64) -> f64 {
    let snapped = if step > 0.0 && v.is_finite() {
        let places = i32::try_from(decimals(step)).unwrap_or(6);
        let scale = 10f64.powi(places);
        ((v / step).round() * step * scale).round() / scale
    } else {
        v
    };
    snapped.max(min).min(max)
}

/// `v` rounded to the nearest multiple of `step`, within `min..=max`.
pub(super) fn snap_int(v: i64, min: i64, max: i64, step: i64) -> i64 {
    let snapped = if step > 1 {
        let down = v - v.rem_euclid(step);
        if v.rem_euclid(step) * 2 >= step {
            down.saturating_add(step)
        } else {
            down
        }
    } else {
        v
    };
    snapped.max(min).min(max)
}
