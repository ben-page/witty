//! The settings dialog's editors beyond one control: a text field whose
//! text is kept as typed ([`FieldText`]), bordered in the error colour while
//! the text has a problem, with the message area under its row, always the
//! same height so nothing moves when a message comes or goes; and an
//! ordered list ([`list_rows`]), the Fallback fonts row's ([`font_list`]).

use std::fmt::Debug;
use std::hash::Hash;

use egui::text::LayoutJob;
use egui::{
    Align, Button, FontId, Frame, Layout, Margin, Role, Sense, Stroke, TextEdit, TextStyle,
    TextWrapMode, Ui, WidgetInfo, vec2,
};
use jetty_config::{Entry, MAX_FONT_FALLBACK_BYTES, SettingValue};

use super::controls::RowCtx;
use super::draw::RADIUS;
use super::drop_down::pick_name;
use super::page::SMALL_PT;
use super::prompt::error_colour;
use crate::chrome::ChromeColors;
use crate::settings_dialog::field_text::FieldText;
use crate::settings_dialog::list_op::ListOp;

/// The lines of `SMALL_PT` text kept under a text field for its message.
const MESSAGE_LINES: u8 = 2;
/// The Fallback fonts row's add control.
const ADD_FONT: &str = "+ Add font";
/// A list row's move-up button: its glyph and what it does.
const UP: (&str, &str) = ("↑", "Move up");
/// A list row's move-down button: its glyph and what it does.
const DOWN: (&str, &str) = ("↓", "Move down");
/// A list row's remove button: its glyph and what it does.
const REMOVE: (&str, &str) = ("×", "Remove");
/// A list row's buttons' least width, in points: the three glyphs differ.
const LIST_BUTTON_W: f32 = 24.0;

/// A one-line monospace text field showing `field`'s text, as wide as the
/// control column, with `placeholder` while it is empty and a border in
/// `field_edge` ([`chrome::text_field`]), in the error colour while the text
/// has a problem. When the user changed the
/// text, `parse` turns it into a value ([`FieldText::edit`]): the value if
/// it parsed, else `None` with the problem kept. Nothing is parsed in a
/// frame the text did not change. The border is chosen before the text is
/// parsed, so a problem that comes or goes asks for the next frame, which
/// draws the border it calls for.
pub(super) fn text_field(
    ui: &mut Ui,
    id_salt: impl Hash + Debug,
    field: &mut FieldText,
    placeholder: &str,
    chrome: &ChromeColors,
    parse: impl FnOnce(&str) -> Result<SettingValue, String>,
) -> Option<SettingValue> {
    let mut text = field.text().to_owned();
    let width = ui.available_width();
    let problem = field.problem().is_some();
    let changed = ui
        .scope(|ui| {
            let edge = Stroke::new(crate::chrome::EDGE_W, chrome.field_edge);
            let w = &mut ui.visuals_mut().widgets;
            w.inactive.bg_stroke = edge;
            w.hovered.bg_stroke = edge;
            if problem {
                let stroke = Stroke::new(1.0, error_colour(ui.visuals().dark_mode));
                let v = ui.visuals_mut();
                v.widgets.inactive.bg_stroke = stroke;
                v.widgets.hovered.bg_stroke = stroke;
                v.widgets.active.bg_stroke = stroke;
                // A focused field is outlined in the selection's stroke.
                v.selection.stroke = stroke;
            }
            let edit = TextEdit::singleline(&mut text)
                .id_salt(id_salt)
                .font(TextStyle::Monospace)
                .hint_text(placeholder)
                .desired_width(width);
            ui.add(edit).changed()
        })
        .inner;
    if !changed {
        return None;
    }
    let value = field.edit(text, parse);
    if field.problem().is_some() != problem {
        ui.ctx().request_repaint();
    }
    value
}

/// The message area under a text field's row: [`MESSAGE_LINES`] lines of
/// `SMALL_PT` text across the rest of the row, reserved whether or not there
/// is a `problem`. A problem is drawn in the error colour; one too long for
/// the area is cut with "…" and shown whole on hover.
pub(super) fn field_message(ui: &mut Ui, problem: Option<&str>, chrome: &ChromeColors) {
    let font = FontId::proportional(SMALL_PT);
    let line = ui.fonts_mut(|f| f.row_height(&font));
    let size = vec2(ui.available_width(), line * f32::from(MESSAGE_LINES));
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    let Some(problem) = problem else {
        return;
    };
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, problem));
    let colour = error_colour(chrome.dark);
    let mut job = LayoutJob::simple(problem.to_owned(), font, colour, rect.width());
    job.wrap.max_rows = usize::from(MESSAGE_LINES);
    job.wrap.overflow_character = Some('…');
    let galley = ui.painter().layout_job(job);
    let cut = galley.elided;
    ui.painter().galley(rect.min, galley, colour);
    if cut {
        resp.on_hover_text(problem);
    }
}

/// `items` as an ordered list across the control column: each a bordered
/// row in the field fill, `cell`'s content (cut with "…" when too long),
/// then ↑, ↓ and × buttons, each saying what it does on hover and named for
/// assistive technology by what it does to the item's `name` ("Remove
/// Noto Sans"). ↑ is disabled on the first row and ↓ on the last, both
/// still drawn, so nothing moves. The op the user clicked.
pub(super) fn list_rows<T>(
    ui: &mut Ui,
    id_salt: impl Hash + Debug,
    items: &[T],
    chrome: &ChromeColors,
    name: impl Fn(&T) -> &str,
    mut cell: impl FnMut(&mut Ui, &T),
) -> Option<ListOp> {
    let mut op = None;
    let last = items.len().saturating_sub(1);
    ui.push_id(id_salt, |ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        for (i, item) in items.iter().enumerate() {
            Frame::new()
                .fill(ui.visuals().text_edit_bg_color())
                .stroke(Stroke::new(1.0, chrome.hint_edge))
                .corner_radius(RADIUS)
                .inner_margin(Margin::symmetric(8, 1))
                .show(ui, |ui| {
                    let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
                    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        ui.spacing_mut().button_padding.x = 4.0;
                        let item_name = name(item);
                        // Right to left: × first, so they read ↑ ↓ ×.
                        for ((glyph, says), enabled, row_op) in [
                            (REMOVE, true, ListOp::Remove(i)),
                            (DOWN, i < last, ListOp::Down(i)),
                            (UP, i > 0, ListOp::Up(i)),
                        ] {
                            let button = Button::new(glyph)
                                .frame_when_inactive(false)
                                .min_size(vec2(LIST_BUTTON_W, 0.0));
                            let resp = ui
                                .add_enabled(enabled, button)
                                .on_hover_text(says)
                                .on_disabled_hover_text(says);
                            // The glyph alone names nothing to a screen reader.
                            // On a click egui's Button has already sent its own
                            // `Clicked` ("×"); this one follows, and the
                            // accessibility node keeps the last label.
                            resp.widget_info(|| {
                                let label = format!("{says} {item_name}");
                                WidgetInfo::labeled(Role::Button, enabled, label)
                            });
                            if resp.clicked() {
                                op = Some(row_op);
                            }
                        }
                        ui.add_space(6.0);
                        let rest = vec2(ui.available_width(), ui.available_height());
                        ui.allocate_ui_with_layout(
                            rest,
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.style_mut().wrap_mode = Some(TextWrapMode::Truncate);
                                cell(ui, item);
                            },
                        );
                    });
                });
        }
    });
    op
}

/// The Fallback fonts row: `now` as a [`list_rows`] list, then "+ Add font",
/// which offers the installed families not yet listed whose names the
/// loader takes, and is disabled (saying why on hover) once `max` are
/// listed. A name not installed is shown as it is. The new list when the
/// user moved, removed or added a font.
pub(super) fn font_list(
    ui: &mut Ui,
    e: &'static Entry,
    now: &[String],
    max: usize,
    cx: &RowCtx<'_>,
) -> Option<SettingValue> {
    let chrome = cx.chrome;
    let moved = list_rows(ui, e.key, now, chrome, String::as_str, |ui, name| {
        ui.label(name.as_str());
    })
    .and_then(|op| {
        let mut next = now.to_vec();
        op.apply(&mut next).then_some(next)
    });
    let offered = cx
        .fonts
        .all
        .iter()
        .map(String::as_str)
        .filter(|n| n.len() <= MAX_FONT_FALLBACK_BYTES && !now.iter().any(|m| m == n));
    let full = now.len() >= max;
    let add = ui.add_enabled_ui(!full, |ui| pick_name(ui, e.key, ADD_FONT, offered, chrome));
    add.response.on_disabled_hover_ui(|ui| {
        ui.label(format!("At most {max} fonts"));
    });
    let added = add.inner.map(|name| {
        let mut next = now.to_vec();
        next.push(name);
        next
    });
    moved.or(added).map(SettingValue::List)
}
