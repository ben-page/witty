//! The controls of the kinds that take a few lines to draw: a choice, a number,
//! a font and a text field, each showing a value and returning one only when
//! the user picked it. [`super::control`] hands each kind here.

use egui::Ui;
use jetty_config::{Entry, Kind, SettingValue};

use super::super::drop_down::{drop_down, names};
use super::super::editors::text_field;
use super::super::numbers::{float_value, int_value, slider_value};
use super::{RowCtx, SYSTEM_DEFAULT, placeholder, segmented};
use crate::chrome::ChromeColors;
use crate::settings_dialog::field_text::parse_entry_text;

/// A choice: up to three as a segmented control, more as a drop-down.
pub(super) fn choice_value(
    ui: &mut Ui,
    e: &'static Entry,
    choices: &[(&'static str, &'static str)],
    now: &str,
    chrome: &ChromeColors,
) -> Option<SettingValue> {
    if choices.len() <= 3 {
        return segmented(ui, choices, now, None, chrome).map(|v| SettingValue::Str(v.to_owned()));
    }
    let shown = choices
        .iter()
        .find(|(v, _)| *v == now)
        .map_or(now, |(_, name)| name);
    drop_down(ui, e.key, shown, chrome, |ui| {
        let mut picked = None;
        for (v, name) in choices {
            if ui.selectable_label(*v == now, *name).clicked() {
                picked = Some(SettingValue::Str((*v).to_owned()));
            }
        }
        picked
    })
}

/// An integer or float: a slider, or a stepped number field.
pub(super) fn number_value(
    ui: &mut Ui,
    kind: Kind,
    value: &SettingValue,
    chrome: &ChromeColors,
) -> Option<SettingValue> {
    match (kind, value) {
        (
            Kind::Int {
                min,
                max,
                step,
                unit,
            },
            SettingValue::Int(n),
        ) => int_value(ui, *n, (min, max, step), unit, chrome),
        (
            Kind::Float {
                min,
                max,
                step,
                percent,
                slider,
            },
            SettingValue::Float(v),
        ) => {
            if slider {
                slider_value(ui, *v, (min, max, step), chrome)
            } else {
                float_value(ui, *v, (min, max, step), percent, chrome)
            }
        }
        _ => None,
    }
}

/// A font drop-down over the installed families (`font` is the kind's
/// `monospace` and `empty`).
pub(super) fn font_value(
    ui: &mut Ui,
    e: &'static Entry,
    font: (bool, Option<&'static str>),
    now: &str,
    cx: &RowCtx<'_>,
) -> Option<SettingValue> {
    let (monospace, empty) = font;
    let list = if monospace {
        &cx.fonts.monospace
    } else {
        &cx.fonts.all
    };
    names(
        ui,
        e.key,
        now,
        empty.unwrap_or(SYSTEM_DEFAULT),
        // The font the empty choice names is not offered again.
        list.iter()
            .map(String::as_str)
            .filter(move |n| Some(*n) != empty),
        cx.chrome,
    )
}

/// A one-line text field for `e`, checked as the entry's own text.
pub(super) fn field_value(
    ui: &mut Ui,
    e: &'static Entry,
    value: &SettingValue,
    cx: &mut RowCtx<'_>,
) -> Option<SettingValue> {
    let placeholder = placeholder(e.kind, cx.login_shell);
    let field = cx.fields.field(e, value);
    let salt = ("jetty-settings", e.key);
    text_field(ui, salt, field, &placeholder, cx.chrome, |t| {
        parse_entry_text(e, t)
    })
}
