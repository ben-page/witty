//! One settings row's control: a switch, a segmented choice, a drop-down
//! (drawn by [`super::drop_down`]), a text field or a list of fonts (a
//! command's, an editor template's and the font list drawn by
//! [`super::editors`]), a number or a slider with its number (drawn by
//! [`super::numbers`]), or a box per flag, each showing the draft's value and
//! returning a value only when the user picked one. The Menu shortcut keys
//! row's own rule is [`super::menu_keys`]'s. The rows the writer checks
//! against `[keys]`, `[[profiles]]` and `[menus]` (Menu shortcut keys, Default
//! profile) are read-only while any has an error ([`RowCtx::locks`]).

use std::borrow::Cow;

use egui::{
    Align, Button, Frame, Layout, Margin, Response, Role, Sense, Stroke, StrokeKind, TextEdit, Ui,
    UiBuilder, WidgetInfo, pos2, vec2,
};
use jetty_config::{Entry, Kind, SettingValue};
use jetty_render::FontFamilies;

use super::draw::RADIUS;
use super::drop_down::{drop_down, names};
use super::editors::{font_list, text_field};
use super::menu_keys::MenuKeys;
use super::numbers::{float_value, int_value, slider_value};
use crate::chrome::{ChromeColors, EDGE_W};
use crate::settings_dialog::draft::Draft;
use crate::settings_dialog::field_text::{FieldTexts, has_field_text, parse_entry_text};
use crate::settings_dialog::shortcuts::MENU_CHORD_MODIFIERS;

/// Width of a free-text setting's field, in points.
const TEXT_FIELD_WIDTH: f32 = 180.0;
/// The empty font name's entry in a font drop-down whose empty value is
/// not one font ([`Kind::Font`]'s `empty`).
const SYSTEM_DEFAULT: &str = "System default";
/// The empty profile name's entry in a profile drop-down.
const FIRST_PROFILE: &str = "First profile";
/// The empty Shell's placeholder, without the login shell's path.
const LOGIN_SHELL: &str = "Your login shell";
/// The automatic editor's placeholder.
const AUTOMATIC: &str = "Automatic";
/// The space between a flag's box and the next one's, in points.
const FLAG_GAP: f32 = 14.0;
/// The rows read-only while `[keys]`, `[[profiles]]` or `[menus]` has an error:
/// the writer checks them against those tables, so Menu shortcut keys' Clear
/// would write shortcuts from values the file no longer says, and a
/// `default_profile` is refused or misapplied.
const LOCKED_ROWS: [&str; 2] = [MENU_CHORD_MODIFIERS, "default_profile"];
/// A locked row's hint.
const LOCKED_HINT: &str = "Not editable while [keys], [[profiles]] or [menus] has an error";

#[cfg(test)]
mod tests;

/// What a row draws with: the draft it edits, the text fields' texts, and
/// what the controls list or name.
pub(super) struct RowCtx<'a> {
    /// The edits.
    pub(super) draft: &'a mut Draft,
    /// The text fields' texts as typed.
    pub(super) fields: &'a mut FieldTexts,
    /// The installed font families, for the font drop-downs.
    pub(super) fonts: &'a FontFamilies,
    /// The user's login shell, named in the empty Shell's placeholder.
    pub(super) login_shell: Option<&'a str>,
    /// The dialog's colours.
    pub(super) chrome: &'a ChromeColors,
    /// The Menu shortcut keys row's state.
    pub(super) menu_keys: &'a mut MenuKeys,
    /// Whether `[keys]`, `[[profiles]]` or `[menus]` has an error in the file.
    pub(super) locked: bool,
}

impl RowCtx<'_> {
    /// Whether `e`'s control is disabled: one of [`LOCKED_ROWS`], while the
    /// file has an error in `[keys]`, `[[profiles]]` or `[menus]`.
    pub(super) fn locks(&self, e: &Entry) -> bool {
        self.locked && LOCKED_ROWS.contains(&e.key)
    }

    /// The hint under `e`'s label: a locked row's says why.
    pub(super) fn hint(&self, e: &Entry) -> Option<&'static str> {
        if self.locks(e) {
            Some(LOCKED_HINT)
        } else {
            e.hint
        }
    }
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
            segmented(ui, choices, now, None, chrome).map(|v| SettingValue::Str(v.to_owned()))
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
        (Kind::Font { monospace, empty }, SettingValue::Str(now)) => {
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
                chrome,
            )
        }
        (Kind::Profile, SettingValue::Str(now)) => profile_value(ui, e, now, cx),
        (Kind::Text { max_bytes }, SettingValue::Str(now)) => {
            text_value(ui, now, max_bytes, chrome)
        }
        (Kind::FontList { max }, SettingValue::List(now)) => font_list(ui, e, now, max, cx),
        (Kind::Flags(flags), SettingValue::List(now)) => {
            let enabled = !cx.locks(e);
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

/// The profile drop-down: `First profile`, then the draft's profiles, so an
/// added or renamed one is offered; disabled while the row is locked.
fn profile_value(
    ui: &mut Ui,
    e: &'static Entry,
    now: &str,
    cx: &RowCtx<'_>,
) -> Option<SettingValue> {
    let list = cx.draft.profiles().list().iter().map(|p| p.name.as_str());
    ui.add_enabled_ui(!cx.locks(e), |ui| {
        names(ui, e.key, now, FIRST_PROFILE, list, cx.chrome)
    })
    .inner
}

/// A box per flag, each with its display name, ticked when `now` holds its
/// file value, read and focused left to right ([`left_to_right`]); the flags
/// picked, in `flags`' order, when one was clicked.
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
    let (flag, on) = left_to_right(ui, |ui| {
        let mut clicked = None;
        for &(value, name) in flags {
            let mut on = holds(value);
            if ui.checkbox(&mut on, name).changed() {
                clicked = Some((value, on));
            }
        }
        clicked
    })?;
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
/// border, the current one (`now`) filled in the accent with
/// `accent_text`; a hovered choice is filled in `hover`. The choices have no
/// border of their own; the focused one has an edge ([`focus_edge`]).
/// `disabled`: a choice's value, drawn disabled, and what it says on hover.
/// The choices read and take the focus left to right ([`left_to_right`]).
/// The value of the choice clicked.
pub(super) fn segmented(
    ui: &mut Ui,
    choices: &[(&'static str, &'static str)],
    now: &str,
    disabled: Option<(&str, &str)>,
    chrome: &ChromeColors,
) -> Option<&'static str> {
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
            left_to_right(ui, |ui| {
                let mut picked = None;
                for &(value, name) in choices {
                    let selected = value == now;
                    let off = disabled.filter(|(v, _)| *v == value);
                    let choice = Button::selectable(selected, name);
                    let resp = ui.add_enabled(off.is_none(), choice);
                    if resp.has_focus() {
                        focus_edge(ui, &resp, selected, chrome);
                    }
                    let resp = match off {
                        Some((_, why)) => resp.on_disabled_hover_text(why),
                        None => resp,
                    };
                    if resp.clicked() {
                        picked = Some(value);
                    }
                }
                picked
            })
        })
        .inner
}

/// The keyboard focus's mark on a segment: an edge inside it, as the
/// primary button's, `accent_text` on the selected segment's accent fill
/// and the accent on the others.
fn focus_edge(ui: &Ui, resp: &Response, selected: bool, chrome: &ChromeColors) {
    let color = if selected {
        chrome.accent_text
    } else {
        chrome.accent
    };
    let radius = ui.style().interact_selectable(resp, selected).corner_radius;
    ui.painter().rect_stroke(
        resp.rect,
        radius,
        Stroke::new(EDGE_W, color),
        StrokeKind::Inside,
    );
}

/// Shows `add` left to right at the right end of `ui`'s right-to-left
/// control column, so the keyboard visits it in reading order and it sits
/// where the column puts a control. It is measured first in an invisible
/// child, which takes no input or focus and gives no accessibility node.
fn left_to_right<R>(ui: &mut Ui, mut add: impl FnMut(&mut Ui) -> R) -> R {
    let layout = Layout::left_to_right(Align::Center);
    let mut measure = ui.new_child(UiBuilder::new().layout(layout).sizing_pass().invisible());
    add(&mut measure);
    let size = measure.min_rect().size();
    ui.allocate_ui_with_layout(size, layout, add).inner
}
