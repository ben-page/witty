//! The settings dialog's text fields: a field whose text is kept as typed
//! ([`FieldText`]), bordered in the error colour while the text has a
//! problem, and the message area under its row, always the same height so
//! nothing moves when a message comes or goes.

use std::fmt::Debug;
use std::hash::Hash;

use egui::text::LayoutJob;
use egui::{FontId, Role, Sense, Stroke, TextEdit, TextStyle, Ui, WidgetInfo, vec2};
use jetty_config::SettingValue;

use super::page::SMALL_PT;
use super::prompt::error_colour;
use crate::chrome::ChromeColors;
use crate::settings_dialog::field_text::FieldText;

/// The lines of `SMALL_PT` text kept under a text field for its message.
pub(super) const MESSAGE_LINES: u8 = 2;

/// A one-line monospace text field showing `field`'s text, as wide as the
/// control column, with `placeholder` while it is empty and a border in the
/// error colour while the text has a problem. When the user changed the
/// text, `parse` turns it into a value ([`FieldText::edit`]): the value if
/// it parsed, else `None` with the problem kept. Nothing is parsed in a
/// frame the text did not change.
pub(super) fn text_field(
    ui: &mut Ui,
    id_salt: impl Hash + Debug,
    field: &mut FieldText,
    placeholder: &str,
    parse: impl FnOnce(&str) -> Result<SettingValue, String>,
) -> Option<SettingValue> {
    let mut text = field.text().to_owned();
    let width = ui.available_width();
    let problem = field.problem().is_some();
    let changed = ui
        .scope(|ui| {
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
    if changed {
        field.edit(text, parse)
    } else {
        None
    }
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
