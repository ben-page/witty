//! The segmented control: a few names in one trough, one of them selected. The
//! settings dialog's short choices and the Overview's tabs are drawn by it.

use egui::{
    Align, Button, Frame, Layout, Margin, Rect, Response, Stroke, StrokeKind, Ui, UiBuilder,
};

use super::{ChromeColors, EDGE_W};
use crate::hover::Hover as _;

/// The trough's corner radius, in points.
const RADIUS: u8 = 6;

/// What [`segmented`] drew, and what was picked in it.
pub(crate) struct Segmented {
    /// The index of the segment clicked, the selected one included.
    pub(crate) picked: Option<usize>,
    /// The selected segment's rect.
    pub(crate) current: Option<Rect>,
    /// The selected segment's id, to give it the keyboard.
    pub(crate) current_id: Option<egui::Id>,
    /// The index of the segment with the keyboard focus.
    pub(crate) focused: Option<usize>,
}

/// A segmented control: each of `names` in a field's trough and border, the
/// selected one (the index `now`) filled in the accent with `accent_text`; a
/// hovered one is filled in `hover`. The segments have no border of their
/// own; the focused one has an edge ([`focus_edge`]). `disabled`: the index of
/// a segment drawn disabled, and what it says on hover. The segments read and
/// take the focus left to right ([`left_to_right`]).
pub(crate) fn segmented(
    ui: &mut Ui,
    names: &[&'static str],
    now: Option<usize>,
    disabled: Option<(usize, &str)>,
    colors: &ChromeColors,
) -> Segmented {
    Frame::new()
        .fill(colors.field)
        .stroke(Stroke::new(EDGE_W, colors.field_edge))
        .corner_radius(RADIUS)
        .inner_margin(Margin::same(2))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let v = ui.visuals_mut();
            v.selection.bg_fill = colors.accent;
            v.selection.stroke.color = colors.accent_text;
            v.widgets.hovered.weak_bg_fill = colors.hover;
            for w in [
                &mut v.widgets.inactive,
                &mut v.widgets.hovered,
                &mut v.widgets.active,
            ] {
                w.bg_stroke = Stroke::NONE;
            }
            left_to_right(ui, |ui| {
                let mut drawn = Segmented {
                    picked: None,
                    current: None,
                    focused: None,
                    current_id: None,
                };
                for (i, &name) in names.iter().enumerate() {
                    let selected = now == Some(i);
                    let off = disabled.filter(|(d, _)| *d == i);
                    let segment = Button::selectable(selected, name);
                    let resp = ui.add_enabled(off.is_none(), segment);
                    if selected {
                        drawn.current = Some(resp.rect);
                        drawn.current_id = Some(resp.id);
                    }
                    if resp.has_focus() {
                        drawn.focused = Some(i);
                        focus_edge(ui, &resp, selected, colors);
                    }
                    let resp = match off {
                        Some((_, why)) => resp.disabled_hover_text(why),
                        None => resp,
                    };
                    if resp.clicked() {
                        drawn.picked = Some(i);
                    }
                }
                drawn
            })
        })
        .inner
}

/// The keyboard focus's mark on a segment: an edge inside it, as the
/// primary button's, `accent_text` on the selected segment's accent fill
/// and the accent on the others.
fn focus_edge(ui: &Ui, resp: &Response, selected: bool, colors: &ChromeColors) {
    let color = if selected {
        colors.accent_text
    } else {
        colors.accent
    };
    let radius = ui.style().interact_selectable(resp, selected).corner_radius;
    ui.painter().rect_stroke(
        resp.rect,
        radius,
        Stroke::new(EDGE_W, color),
        StrokeKind::Inside,
    );
}

/// Shows `add` left to right where `ui`'s layout puts a control (the right
/// end of the settings dialog's right-to-left column), so the keyboard visits
/// it in reading order. It is measured first in an invisible child, which
/// takes no input or focus and gives no accessibility node.
pub(crate) fn left_to_right<R>(ui: &mut Ui, mut add: impl FnMut(&mut Ui) -> R) -> R {
    let layout = Layout::left_to_right(Align::Center);
    let mut measure = ui.new_child(UiBuilder::new().layout(layout).sizing_pass().invisible());
    add(&mut measure);
    let size = measure.min_rect().size();
    ui.allocate_ui_with_layout(size, layout, add).inner
}

#[cfg(test)]
mod tests;
