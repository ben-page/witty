//! One settings row's control: a switch, a segmented choice, a drop-down, a
//! text field or a number, each showing the draft's value and returning a value
//! only when the user picked one.

use egui::{
    Color32, ComboBox, DragValue, Frame, Margin, Response, Role, Sense, TextEdit, Ui, WidgetInfo,
    pos2, vec2,
};
use jetty_config::{Entry, Kind, Profile, SettingValue};
use jetty_render::FontFamilies;

use super::draw::RADIUS;
use crate::chrome::{ChromeColors, menu_styles};
use crate::settings_dialog::draft::Draft;

/// Width of a free-text setting's field, in points.
const TEXT_FIELD_WIDTH: f32 = 180.0;
/// A drop-down's width, in points.
const DROP_W: f32 = 190.0;
/// The empty font name's entry in a font drop-down.
const SYSTEM_DEFAULT: &str = "System default";
/// The empty profile name's entry in a profile drop-down.
const FIRST_PROFILE: &str = "First profile";

/// The control for `e`'s kind, showing the draft's value. A value the user
/// picked goes into the draft; returns whether that changed it.
pub(super) fn control(
    ui: &mut Ui,
    e: &'static Entry,
    draft: &mut Draft,
    fonts: &FontFamilies,
    profiles: &[Profile],
    chrome: &ChromeColors,
) -> bool {
    let value = draft.value(e);
    let picked = match (e.kind, &value) {
        (Kind::Switch, SettingValue::Bool(on)) => {
            let mut on = *on;
            toggle(ui, &mut on, chrome)
                .changed()
                .then_some(SettingValue::Bool(on))
        }
        (Kind::Choice(choices), SettingValue::Str(now)) if choices.len() <= 3 => {
            segmented(ui, choices, now, chrome)
        }
        (Kind::Choice(choices), SettingValue::Str(now)) => {
            let shown = choices
                .iter()
                .find(|(v, _)| v == now)
                .map_or(now.as_str(), |(_, name)| name);
            drop_down(ui, e.key, shown, chrome, |ui| {
                let mut picked = None;
                for (v, name) in choices {
                    if ui.selectable_label(v == now, *name).clicked() {
                        picked = Some(SettingValue::Str((*v).to_owned()));
                    }
                }
                picked
            })
        }
        (
            Kind::Int {
                min,
                max,
                step,
                unit,
            },
            SettingValue::Int(n),
        ) => int_value(ui, *n, (min, max, step), unit),
        (
            Kind::Float {
                min,
                max,
                step,
                percent,
            },
            SettingValue::Float(v),
        ) => float_value(ui, *v, (min, max, step), percent),
        (Kind::Font { monospace }, SettingValue::Str(now)) => {
            let list = if monospace {
                &fonts.monospace
            } else {
                &fonts.all
            };
            names(
                ui,
                e.key,
                now,
                SYSTEM_DEFAULT,
                list.iter().map(String::as_str),
                chrome,
            )
        }
        (Kind::Profile, SettingValue::Str(now)) => {
            let list = profiles.iter().map(|p| p.name.as_str());
            names(ui, e.key, now, FIRST_PROFILE, list, chrome)
        }
        (Kind::Text { max_bytes }, SettingValue::Str(now)) => text_value(ui, now, max_bytes),
        _ => None,
    };
    match picked {
        Some(v) if v != value => {
            draft.set(e, v);
            true
        }
        _ => false,
    }
}

/// A one-line monospace text field showing `now`; the edited text when it
/// changed. The field stops at `max_bytes` characters; the loader checks
/// the byte length on Save.
fn text_value(ui: &mut Ui, now: &str, max_bytes: usize) -> Option<SettingValue> {
    let mut text = now.to_owned();
    let edit = TextEdit::singleline(&mut text)
        .font(egui::TextStyle::Monospace)
        .char_limit(max_bytes)
        .desired_width(TEXT_FIELD_WIDTH);
    ui.add(edit).changed().then_some(SettingValue::Str(text))
}

/// An on/off switch: a rounded track with a knob, the knob right when on.
fn toggle(ui: &mut Ui, on: &mut bool, chrome: &ChromeColors) -> Response {
    let height = ui.spacing().interact_size.y;
    let size = vec2(height * 1.8, height);
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let now = *on;
    resp.widget_info(|| WidgetInfo::selected(Role::Switch, true, now, ""));
    if ui.is_rect_visible(rect) {
        let how_on = ui.ctx().animate_bool_responsive(resp.id, now);
        let radius = rect.height() / 2.0;
        let lit = resp.hovered() || resp.has_focus();
        let (track, knob) = if now {
            (chrome.strong, chrome.popup)
        } else if lit {
            (chrome.button_hover, chrome.text)
        } else {
            (chrome.button, chrome.dim)
        };
        let painter = ui.painter();
        painter.rect_filled(rect, radius, track);
        let knob_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
        painter.circle_filled(pos2(knob_x, rect.center().y), radius * 0.7, knob);
    }
    resp
}

/// A segmented control: each choice's display name, the current one filled.
fn segmented(
    ui: &mut Ui,
    choices: &[(&'static str, &'static str)],
    now: &str,
    chrome: &ChromeColors,
) -> Option<SettingValue> {
    let mut picked = None;
    Frame::new()
        .fill(chrome.bg)
        .corner_radius(RADIUS)
        .inner_margin(Margin::same(2))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let v = ui.visuals_mut();
            v.selection.bg_fill = chrome.button;
            v.selection.stroke.color = chrome.strong;
            v.widgets.hovered.weak_bg_fill = chrome.hover;
            // The control column is right to left: the last choice is
            // added first, so they read left to right.
            for &(value, name) in choices.iter().rev() {
                if ui.selectable_label(value == now, name).clicked() {
                    picked = Some(SettingValue::Str(value.to_owned()));
                }
            }
        });
    picked
}

/// A drop-down showing `shown`; `add` fills its list and returns a pick.
pub(super) fn drop_down(
    ui: &mut Ui,
    key: &'static str,
    shown: &str,
    chrome: &ChromeColors,
    add: impl FnOnce(&mut Ui) -> Option<SettingValue>,
) -> Option<SettingValue> {
    let popup = menu_styles(ui.ctx(), chrome).popup;
    ComboBox::from_id_salt(("jetty-settings", key))
        .selected_text(shown)
        .width(DROP_W)
        .truncate()
        .popup_style(popup)
        .show_ui(ui, add)
        .inner
        .flatten()
}

/// A drop-down of names: `empty` (the empty value) first, then the current
/// name when `list` lacks it (shown as it is, still selectable), then
/// `list`.
pub(super) fn names<'a>(
    ui: &mut Ui,
    key: &'static str,
    now: &str,
    empty: &str,
    list: impl Iterator<Item = &'a str> + Clone,
    chrome: &ChromeColors,
) -> Option<SettingValue> {
    let shown = if now.is_empty() { empty } else { now };
    let unknown = !now.is_empty() && !list.clone().any(|n| n == now);
    drop_down(ui, key, shown, chrome, |ui| {
        let mut picked = None;
        let first = ui.selectable_label(now.is_empty(), empty);
        if first.clicked() {
            picked = Some(String::new());
        }
        let mut lead_focused = first.has_focus();
        if unknown {
            let row = ui.selectable_label(true, now);
            if row.clicked() {
                picked = Some(now.to_owned());
            }
            lead_focused |= row.has_focus();
        }
        let row_h = first.rect.height();
        name_rows(ui, list, now, row_h, lead_focused)
            .or(picked)
            .map(SettingValue::Str)
    })
}

/// The rows of `list` in a drop-down's popup, each one line `row_h` high.
/// Laid out are only the rows in the popup's view, the focused row and the
/// two on each side (so a key moves the focus along the list as before) and the
/// widest row (the popup is as wide as its widest row); the rest are bare
/// space of their height, so the popup's size and scroll range are the
/// whole list's, but a row not laid out gives no accessibility node.
/// `lead_focused`: a row above the list (the empty value's) has the focus.
/// Returns the name clicked.
fn name_rows<'a>(
    ui: &mut Ui,
    list: impl Iterator<Item = &'a str> + Clone,
    now: &str,
    row_h: f32,
    lead_focused: bool,
) -> Option<String> {
    let focus_id = ui.scope_id().with("jetty-focused-row");
    let n = list.clone().count();
    let pitch = row_h + ui.spacing().item_spacing.y;
    let top = ui.cursor().top();
    let clip = ui.clip_rect();
    let range = rows_in_span(n, pitch, clip.top() - top, clip.bottom() - top);
    // The row focused when the last frame laid it out: a key since may have
    // moved the focus one row on, and the next key moves it from there.
    let focused = if lead_focused {
        Some(0)
    } else {
        ui.data(|d| d.get_temp::<usize>(focus_id))
    };
    let near_focus = focused.map_or(0..0, |f| f.saturating_sub(2)..f + 3);
    let widest = widest_row(ui, list.clone());
    let mut picked = None;
    let mut now_focused = None;
    let mut skipped = 0;
    for (i, name) in list.enumerate() {
        if !range.contains(&i) && !near_focus.contains(&i) && widest != Some(i) {
            skipped += 1;
            continue;
        }
        if skipped > 0 {
            ui.add_space(gap(skipped, pitch));
            // The same ids for a row however far it is scrolled.
            ui.skip_ahead_auto_ids(skipped);
            skipped = 0;
        }
        let row = ui.selectable_label(name == now, name);
        if row.clicked() {
            picked = Some(name.to_owned());
        }
        if row.has_focus() {
            now_focused = Some(i);
        }
    }
    if skipped > 0 {
        // The last row has no gap after it.
        ui.add_space(gap(skipped, pitch) - ui.spacing().item_spacing.y);
    }
    ui.data_mut(|d| {
        if let Some(i) = now_focused {
            d.insert_temp(focus_id, i);
        } else {
            d.remove::<usize>(focus_id);
        }
    });
    picked
}

/// The row of `list` with the widest name in the button font, remembered
/// for the list, font and scale it was measured for.
fn widest_row<'a>(ui: &Ui, list: impl Iterator<Item = &'a str> + Clone) -> Option<usize> {
    use std::hash::{Hash, Hasher};
    let id = ui.scope_id().with("jetty-widest-row");
    let font = egui::TextStyle::Button.resolve(ui.style());
    let mut h = std::collections::hash_map::DefaultHasher::new();
    font.hash(&mut h);
    ui.ctx().pixels_per_point().to_bits().hash(&mut h);
    for name in list.clone() {
        name.hash(&mut h);
    }
    let key = h.finish();
    if let Some((k, row)) = ui.data(|d| d.get_temp::<(u64, Option<usize>)>(id))
        && k == key
    {
        return row;
    }
    let row = ui.fonts_mut(|f| {
        list.enumerate()
            .map(|(i, name)| {
                let w = f
                    .layout_no_wrap(name.to_owned(), font.clone(), Color32::PLACEHOLDER)
                    .size()
                    .x;
                (i, w)
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    });
    ui.data_mut(|d| d.insert_temp(id, (key, row)));
    row
}

/// The height of `rows` rows `pitch` apart (each row and the gap after it).
fn gap(rows: usize, pitch: f32) -> f32 {
    #[allow(clippy::cast_precision_loss)] // a row count: far below 2^24
    let rows = rows as f32;
    rows * pitch
}

/// The rows of `n`, `pitch` apart from 0, that may touch the span from
/// `top` to `bottom` (relative to the first row's top): egui paints a row
/// whose edge only touches its clip rect, so a row starting at `bottom` is
/// one.
fn rows_in_span(n: usize, pitch: f32, top: f32, bottom: f32) -> std::ops::Range<usize> {
    let n_f = gap(n, 1.0);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped to 0..=n first
    let row = |y: f32| (y / pitch).floor().clamp(0.0, n_f) as usize;
    let start = row(top);
    let end = (row(bottom) + 1).min(n).max(start);
    start..end
}

/// A whole number: a drag value (or typed) and its unit, snapped to the
/// step within the range. A value outside the range is shown as it is
/// until the user changes it.
fn int_value(
    ui: &mut Ui,
    n: i64,
    (min, max, step): (i64, i64, i64),
    unit: &str,
) -> Option<SettingValue> {
    if !unit.is_empty() {
        ui.label(unit);
    }
    let mut v = n;
    #[allow(clippy::cast_precision_loss)] // a drag speed: precision is irrelevant
    let speed = step as f64 / 4.0;
    let resp = ui.add(
        DragValue::new(&mut v)
            .range(min..=max)
            .clamp_existing_to_range(false)
            .update_while_editing(false)
            .speed(speed),
    );
    resp.changed()
        .then(|| SettingValue::Int(snap_int(v, min, max, step)))
}

/// A number: a drag value (or typed), a percentage ×100 with "%" when
/// `percent`, snapped to the step within the range. A value outside the
/// range is shown as it is until the user changes it.
fn float_value(
    ui: &mut Ui,
    v: f64,
    (min, max, step): (f64, f64, f64),
    percent: bool,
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
    let resp = ui.add(drag);
    resp.changed()
        .then(|| SettingValue::Float(snap_float(shown / k, min, max, step)))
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
