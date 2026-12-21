//! Git keeps its tab-scoped modal IDs and draft lifetimes. Only the body scrolls.
//! Actions are offered by the form after validation, then drawn in the common footer.
use super::Intent;
use crate::{
    app::dialog_frame,
    chrome::{self, ChromeColors},
};
use egui::{Button, Modal, RichText, ScrollArea, Ui};
use std::borrow::Cow;

/// Mode choices stay recognizable as buttons even when another mode is active.
pub(in crate::app::git) fn mode<T: PartialEq>(
    ui: &mut Ui,
    current: &mut T,
    choice: T,
    title: &str,
) {
    if ui
        .add(Button::new(title).selected(*current == choice))
        .clicked()
    {
        *current = choice;
    }
}

pub(in crate::app::git) struct Footer<'a, T = Intent> {
    pub close: &'static str,
    primary: Option<(Cow<'a, str>, Option<T>)>,
    pub destructive: bool,
}

impl<'a, T> Footer<'a, T> {
    pub fn review(&mut self, label: impl Into<Cow<'a, str>>, action: Option<T>) {
        self.primary = Some((label.into(), action));
    }

    fn draw(self, ui: &mut Ui, c: &ChromeColors) -> (Option<T>, bool) {
        let dismiss = ui.button(self.close).clicked();
        let mut choice = None;
        if let Some((label, action)) = self.primary {
            let clicked = ui
                .add_enabled_ui(action.is_some(), |ui| {
                    if self.destructive {
                        ui.add(Button::new(
                            RichText::new(label.as_ref()).color(c.error_text),
                        ))
                    } else {
                        dialog_frame::primary_button(ui, &label, c)
                    }
                })
                .inner
                .clicked();
            if clicked {
                choice = action;
            }
        }
        (choice, dismiss)
    }
}

pub(in crate::app::git) fn modal<'a, T>(
    ui: &Ui,
    name: &'static str,
    c: &ChromeColors,
    cap: f32,
    contents: impl FnOnce(&mut Ui, &mut Footer<'a, T>) -> Option<T>,
) -> (Option<T>, bool) {
    let ctx = ui.ctx();
    let area = ctx.content_rect();
    let id = ui.scope_id().with(name);
    let frame = chrome::dialog_frame(ctx);
    let margin = frame.total_margin().sum();
    let width = (dialog_frame::max_width(cap, area.width()) - margin.x).max(1.);
    let key = id.with("actions");
    let height = ctx.data(|d| {
        d.get_temp::<f32>(key)
            .unwrap_or(dialog_frame::ACTION_HEIGHT)
    });
    let response = Modal::new(id).frame(frame).show(ctx, |ui| {
        ui.set_width(width);
        ui.set_max_height((area.height() - margin.y - 20.).max(40.));
        ui.spacing_mut().item_spacing = egui::vec2(12., 10.);
        ui.visuals_mut().widgets.noninteractive.fg_stroke.color = c.strong;
        ui.spacing_mut().text_edit_width = width.min(320.);
        ui.visuals_mut().extreme_bg_color = c.field;
        let mut footer = Footer {
            close: "Close",
            primary: None,
            destructive: false,
        };
        let body = ScrollArea::vertical()
            .max_height(
                (area.height() - 24. - margin.y - height - dialog_frame::BUTTON_GAP - 10.).max(40.),
            )
            .auto_shrink([false, true])
            .show(ui, |ui| contents(ui, &mut footer))
            .inner;
        // A lookup can replace a lone Close button with a longer review row.
        let row = key.with((
            footer.close,
            footer.primary.as_ref().map(|(label, _)| label.as_ref()),
        ));
        let remembered = ctx.data(|d| d.get_temp::<f32>(row).unwrap_or_default());
        let before = ui.cursor().min.y;
        let ((action, close), measured) =
            dialog_frame::actions(ui, width, remembered, width, |ui| footer.draw(ui, c));
        let size = (
            measured.unwrap_or(remembered),
            ui.min_rect().bottom() - before - dialog_frame::BUTTON_GAP,
        );
        if (size.0 - remembered).abs() > 0.5 || (size.1 - height).abs() > 0.5 {
            ctx.data_mut(|d| {
                d.insert_temp(row, size.0);
                d.insert_temp(key, size.1);
            });
            ctx.request_repaint();
        }
        (body.or(action), close)
    });
    let dismiss = response.should_close() || response.inner.1;
    if dismiss {
        ctx.request_repaint();
    }
    (response.inner.0, dismiss)
}
