//! The one rule for when a tooltip may show, the tabs' hover cards included:
//! not while a dialog, a sheet or a menu is open over the widget it belongs
//! to ([`covered`]). egui closes a tooltip when a popup opens in its
//! widget's own layer, but keeps one that is already open while the pointer
//! stays where its widget is, whatever else opened on top.
//!
//! So every tooltip is shown through [`Hover`], [`tooltip`] or
//! [`may_show`]; `clippy.toml` refuses egui's own methods everywhere else.
#![allow(clippy::disallowed_methods)] // the one place that calls them

use egui::response::Flags;
use egui::{Order, Response, Tooltip, Ui, WidgetText};

use crate::menus;
use crate::overview::frame;

/// egui's `on_hover_*` methods, under the rule of [`covered`].
pub(crate) trait Hover: Sized {
    /// Shows `text` while the pointer rests on the enabled widget, and gives
    /// it to assistive technology as the widget's description either way.
    fn hover_text(self, text: impl Into<WidgetText>) -> Self;
    /// Shows `contents` while the pointer rests on the enabled widget.
    fn hover_ui(self, contents: impl FnOnce(&mut Ui)) -> Self;
    /// Shows `text` while the pointer rests on the disabled widget.
    fn disabled_hover_text(self, text: impl Into<WidgetText>) -> Self;
    /// Shows `contents` while the pointer rests on the disabled widget.
    fn disabled_hover_ui(self, contents: impl FnOnce(&mut Ui)) -> Self;
}

impl Hover for Response {
    fn hover_text(self, text: impl Into<WidgetText>) -> Self {
        if covered(&self) {
            // egui shows no such tooltip for a disabled widget, but still
            // describes it.
            let mut quiet = self.clone();
            quiet.flags.remove(Flags::ENABLED);
            quiet.on_hover_text(text);
            self
        } else {
            self.on_hover_text(text)
        }
    }

    fn hover_ui(self, contents: impl FnOnce(&mut Ui)) -> Self {
        if covered(&self) {
            self
        } else {
            self.on_hover_ui(contents)
        }
    }

    fn disabled_hover_text(self, text: impl Into<WidgetText>) -> Self {
        if covered(&self) {
            self
        } else {
            self.on_disabled_hover_text(text)
        }
    }

    fn disabled_hover_ui(self, contents: impl FnOnce(&mut Ui)) -> Self {
        if covered(&self) {
            self
        } else {
            self.on_disabled_hover_ui(contents)
        }
    }
}

/// The tooltip of the enabled widget `of`, to be shown now; `None` while it
/// should not show.
pub(crate) fn tooltip(of: &Response) -> Option<Tooltip<'_>> {
    (of.enabled() && may_show(of)).then(|| Tooltip::for_widget(of))
}

/// Whether a tooltip of `of`, disabled or not, should show now: egui's rule
/// and [`covered`].
pub(crate) fn may_show(of: &Response) -> bool {
    !covered(of) && Tooltip::should_show_tooltip(of, true)
}

/// Whether something open covers `of`, whose tooltip the pointer would show:
/// a dialog or a page of the Overview (egui's modal layer), a menu opened
/// from the panes, the bars or the Overview, the Overview itself, or another
/// surface at the pointer, as the overlay of an upgrade. `false` while the
/// pointer is elsewhere and no tooltip of `of` is open.
fn covered(of: &Response) -> bool {
    let ctx = &of.ctx;
    let Some(pointer) = ctx.pointer_hover_pos() else {
        return false;
    };
    // An open tooltip with a control in it stays open with the pointer on it.
    if !of.rect.contains(pointer) && !of.is_tooltip_open() {
        return false;
    }
    let layer = of.layer_id;
    if !ctx.memory(|m| m.is_above_modal_layer(layer)) {
        return true;
    }
    // A menu's rows, and a dialog's controls, are in the order of menus: egui
    // hides a dialog's tooltips while its own drop-down is open.
    if layer.order < Order::Foreground && menus::any_open(ctx) {
        return true;
    }
    // The pointer finds a new surface only once it has been sized; the
    // Overview counts from its first pass, so no frame shows both.
    let overview = frame::layer();
    if layer.order < overview.order && ctx.memory(|m| m.areas().is_visible(&overview)) {
        return true;
    }
    // A tooltip larger than the room beside its widget may cover it.
    ctx.layer_id_at(pointer)
        .is_some_and(|top| top != layer && top.order != Order::Tooltip)
}
