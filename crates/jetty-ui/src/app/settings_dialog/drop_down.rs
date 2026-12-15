//! The drop-down control: its shell, the drop-down of names (fonts,
//! profiles) and the name picker, whose popups lay out only the rows in view.

use std::fmt::Debug;
use std::hash::Hash;

use egui::emath::GuiRounding as _;
use egui::{Color32, ComboBox, FontSelection, Margin, TextStyle, Ui};
use jetty_config::SettingValue;

use crate::chrome::{ChromeColors, field_look, menu_styles};

/// A drop-down's width, in points.
const DROP_W: f32 = 190.0;

/// A drop-down showing `shown`, in a field's look, its id from `id_salt`
/// (a setting's key, or what names a profile's field); `add` fills its list
/// and returns a pick.
pub(super) fn drop_down<R>(
    ui: &mut Ui,
    id_salt: impl Hash + Debug,
    shown: &str,
    chrome: &ChromeColors,
    add: impl FnOnce(&mut Ui) -> Option<R>,
) -> Option<R> {
    let popup = menu_styles(ui.ctx(), chrome).popup;
    let combo = ComboBox::from_id_salt(("jetty-settings", id_salt))
        .selected_text(shown)
        .width(DROP_W)
        .truncate()
        .popup_style(popup);
    // The scope reaches the button only: the list is its own area.
    field_look(ui, chrome, |ui| combo.show_ui(ui, add).inner.flatten())
}

/// A drop-down of names: `empty` (the empty value) first, then the current
/// name when `list` lacks it (shown as it is, still selectable), then
/// `list` without `empty`'s name, which the first row stands for.
pub(super) fn names<'a>(
    ui: &mut Ui,
    key: &'static str,
    now: &str,
    empty: &str,
    list: impl Iterator<Item = &'a str> + Clone,
    chrome: &ChromeColors,
) -> Option<SettingValue> {
    let list = list.filter(move |n| *n != empty);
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

/// A drop-down labelled `shown` whose popup holds only `list`, none of it
/// selected; the name picked. Its rows are laid out as [`names`]'s are, only
/// those in view.
pub(super) fn pick_name<'a>(
    ui: &mut Ui,
    key: &'static str,
    shown: &str,
    list: impl Iterator<Item = &'a str> + Clone,
    chrome: &ChromeColors,
) -> Option<String> {
    drop_down(ui, key, shown, chrome, |ui| {
        let row_h = row_height(ui);
        name_rows(ui, list, "", row_h, false)
    })
}

/// The height of one row of a drop-down's popup, worked out from `ui`'s
/// style as egui sizes a one-line `selectable_label`: a row of the button
/// text (egui's button style sets it in the body style unless the style
/// overrides every font; the text's layout rounds a row to whole pixels),
/// the button padding above and below it, and at least the interact
/// height.
pub(super) fn row_height(ui: &Ui) -> f32 {
    let style = ui.style();
    let font = row_font(style);
    let ppp = ui.ctx().pixels_per_point();
    let text = ui.fonts_mut(|f| f.row_height(&font)).round_to_pixels(ppp);
    let padding = Margin::from(style.spacing.button_padding).sum().y;
    (text + padding).max(style.spacing.interact_size.y)
}

/// The font a popup row's text is laid out in: the body font, unless the
/// style overrides every font.
fn row_font(style: &egui::Style) -> egui::FontId {
    let font = FontSelection::from(TextStyle::Body).resolve(style);
    style.override_font_id.clone().unwrap_or(font)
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

/// The row of `list` with the widest name in the rows' font ([`row_font`]),
/// remembered for the list, font and scale it was measured for.
fn widest_row<'a>(ui: &Ui, list: impl Iterator<Item = &'a str> + Clone) -> Option<usize> {
    use std::hash::{Hash, Hasher};
    let id = ui.scope_id().with("jetty-widest-row");
    let font = row_font(ui.style());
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
