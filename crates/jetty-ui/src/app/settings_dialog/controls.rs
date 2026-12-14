//! One settings row's control: a switch, a segmented choice, a drop-down
//! (drawn by [`super::drop_down`]), a text field or a list of fonts (a
//! command's, an editor template's and the font list drawn by
//! [`super::editors`]), a number, a slider with its number, or a box per
//! flag, each showing the draft's value and returning a value only when the
//! user picked one. The Menu shortcut keys row's own rule is
//! [`super::menu_keys`]'s.

use std::borrow::Cow;

use egui::{
    Align, DragValue, Frame, Layout, Margin, Response, Role, Sense, Slider, SliderClamping, Stroke,
    TextEdit, Ui, WidgetInfo, pos2, vec2,
};
use jetty_config::{Entry, Kind, Profile, SettingValue};
use jetty_render::FontFamilies;

use super::draw::RADIUS;
use super::drop_down::{drop_down, names};
use super::editors::{font_list, text_field};
use super::menu_keys::MenuKeys;
use crate::chrome::{ChromeColors, EDGE_W, field_look};
use crate::settings_dialog::draft::Draft;
use crate::settings_dialog::field_text::{FieldTexts, has_field_text, parse_entry_text};

/// Width of a free-text setting's field, in points.
const TEXT_FIELD_WIDTH: f32 = 180.0;
/// Width of a slider's value box, in points: room for "1200" and its
/// padding, so the rail's length does not change with the value.
const SLIDER_VALUE_W: f32 = 52.0;
/// The empty font name's entry in a font drop-down.
const SYSTEM_DEFAULT: &str = "System default";
/// The empty profile name's entry in a profile drop-down.
const FIRST_PROFILE: &str = "First profile";
/// The empty Shell's placeholder, without the login shell's path.
const LOGIN_SHELL: &str = "Your login shell";
/// The automatic editor's placeholder.
const AUTOMATIC: &str = "Automatic";
/// The space between a flag's box and the next one's, in points.
const FLAG_GAP: f32 = 14.0;

/// What a row draws with: the draft it edits, the text fields' texts, and
/// what the controls list or name.
pub(super) struct RowCtx<'a> {
    /// The edits.
    pub(super) draft: &'a mut Draft,
    /// The text fields' texts as typed.
    pub(super) fields: &'a mut FieldTexts,
    /// The installed font families, for the font drop-downs.
    pub(super) fonts: &'a FontFamilies,
    /// The profiles, for the profile drop-down.
    pub(super) profiles: &'a [Profile],
    /// The user's login shell, named in the empty Shell's placeholder.
    pub(super) login_shell: Option<&'a str>,
    /// The dialog's colours.
    pub(super) chrome: &'a ChromeColors,
    /// The Menu shortcut keys row's state.
    pub(super) menu_keys: &'a mut MenuKeys,
}

/// The control for `e`'s kind, showing the draft's value. A value the user
/// picked goes into the draft; returns whether that changed it.
pub(super) fn control(ui: &mut Ui, e: &'static Entry, cx: &mut RowCtx<'_>) -> bool {
    let chrome = cx.chrome;
    let value = cx.draft.value(e);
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
        (Kind::Font { monospace }, SettingValue::Str(now)) => {
            let list = if monospace {
                &cx.fonts.monospace
            } else {
                &cx.fonts.all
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
            let list = cx.profiles.iter().map(|p| p.name.as_str());
            names(ui, e.key, now, FIRST_PROFILE, list, chrome)
        }
        (Kind::Text { max_bytes }, SettingValue::Str(now)) => {
            text_value(ui, now, max_bytes, chrome)
        }
        (Kind::FontList { max }, SettingValue::List(now)) => font_list(ui, e, now, max, cx),
        (Kind::Flags(flags), SettingValue::List(now)) => {
            let enabled = !cx.menu_keys.locks(e);
            ui.add_enabled_ui(enabled, |ui| flags_value(ui, flags, now, chrome))
                .inner
        }
        (k, _) if has_field_text(k) => {
            let placeholder = placeholder(e.kind, cx.login_shell);
            let field = cx.fields.field(e, &value);
            let salt = ("jetty-settings", e.key);
            text_field(ui, salt, field, &placeholder, chrome, |t| {
                parse_entry_text(e, t)
            })
        }
        _ => None,
    };
    match picked {
        Some(v) if v != value => {
            if cx.menu_keys.asks_first(e, cx.draft, &v) {
                return false;
            }
            cx.draft.set(e, v);
            true
        }
        _ => false,
    }
}

/// A box per flag, each with its display name, ticked when `now` holds its
/// file value; the flags picked, in `flags`' order, when one was clicked.
fn flags_value(
    ui: &mut Ui,
    flags: &[(&'static str, &'static str)],
    now: &[String],
    chrome: &ChromeColors,
) -> Option<SettingValue> {
    let holds = |v: &str| now.iter().any(|n| n == v);
    ui.spacing_mut().item_spacing.x = FLAG_GAP;
    // The box takes a framed button's quiet fill.
    let w = &mut ui.visuals_mut().widgets;
    w.inactive.bg_fill = chrome.button;
    w.hovered.bg_fill = chrome.button_hover;
    w.active.bg_fill = chrome.active;
    let mut clicked = None;
    // The control column is right to left: the last flag is added first,
    // so they read left to right.
    for &(value, name) in flags.iter().rev() {
        let mut on = holds(value);
        if ui.checkbox(&mut on, name).changed() {
            clicked = Some((value, on));
        }
    }
    let (flag, on) = clicked?;
    let picked = flags
        .iter()
        .map(|(v, _)| *v)
        .filter(|v| if *v == flag { on } else { holds(v) })
        .map(str::to_owned)
        .collect();
    Some(SettingValue::List(picked))
}

/// The hint an empty text field of `kind` shows: the login shell a blank
/// command runs (named when known), or that the editor is automatic. Any
/// other kind has none.
pub(super) fn placeholder(kind: Kind, login_shell: Option<&str>) -> Cow<'static, str> {
    match (kind, login_shell) {
        (Kind::Command { .. }, Some(path)) => Cow::Owned(format!("{LOGIN_SHELL} ({path})")),
        (Kind::Command { .. }, None) => Cow::Borrowed(LOGIN_SHELL),
        (Kind::EditorTemplate, _) => Cow::Borrowed(AUTOMATIC),
        _ => Cow::Borrowed(""),
    }
}

/// A one-line monospace text field showing `now`; the edited text when it
/// changed. The field stops at `max_bytes` characters; the loader checks
/// the byte length on Save.
fn text_value(
    ui: &mut Ui,
    now: &str,
    max_bytes: usize,
    chrome: &ChromeColors,
) -> Option<SettingValue> {
    let mut text = now.to_owned();
    let edit = TextEdit::singleline(&mut text)
        .font(egui::TextStyle::Monospace)
        .char_limit(max_bytes)
        .desired_width(TEXT_FIELD_WIDTH);
    crate::chrome::text_field(ui, chrome, edit)
        .changed()
        .then_some(SettingValue::Str(text))
}

/// An on/off switch: a rounded track with a knob, the knob right when on.
/// On, the track is the accent and the knob `accent_text`.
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
            (chrome.accent, chrome.accent_text)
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

/// A segmented control: each choice's display name in a field's trough and
/// border, the current one filled in the accent with `accent_text`; a hovered
/// choice is filled in `hover`. The choices have no border of their own.
fn segmented(
    ui: &mut Ui,
    choices: &[(&'static str, &'static str)],
    now: &str,
    chrome: &ChromeColors,
) -> Option<SettingValue> {
    let mut picked = None;
    Frame::new()
        .fill(chrome.field)
        .stroke(Stroke::new(EDGE_W, chrome.field_edge))
        .corner_radius(RADIUS)
        .inner_margin(Margin::same(2))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let v = ui.visuals_mut();
            v.selection.bg_fill = chrome.accent;
            v.selection.stroke.color = chrome.accent_text;
            v.widgets.hovered.weak_bg_fill = chrome.hover;
            for w in [
                &mut v.widgets.inactive,
                &mut v.widgets.hovered,
                &mut v.widgets.active,
            ] {
                w.bg_stroke = Stroke::NONE;
            }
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

/// A whole number: a drag value (or typed) in a field's look, and its unit,
/// snapped to the step within the range. A value outside the range is shown
/// as it is until the user changes it.
fn int_value(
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
fn float_value(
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
fn slider_value(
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
            // rail in a dark and a light scheme, and `text` and `strong`
            // read on it.
            v.widgets.inactive.bg_fill = chrome.field;
            v.selection.bg_fill = chrome.active;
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
