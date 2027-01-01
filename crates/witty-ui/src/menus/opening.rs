//! Where the menu bar's drop-downs and their submenus open: downward from a
//! bar at the window's top, upward from one in its lower half. The context
//! menus open as from a top bar ([`Opening::DOWN`]). [`popup_wanted`] says
//! whether a popup need be built this frame, and [`any_open`] whether any menu
//! is open in the window.

use egui::{Context, LayerId, Order, Popup, PopupAnchor, Rect, RectAlign, Response, Ui};

use super::bar::menu_popup_id;
use super::tree::TOP_MENUS;
use crate::overview::row_menu_id;

/// Whether the popup `id` of `response` is open, or this frame's click or
/// secondary click (a long touch too) may open it. A closed popup costs egui
/// an allocation to describe, so its caller builds it only when this holds.
/// An open one must be built every frame, or egui closes it.
pub(crate) fn popup_wanted(response: &Response, id: egui::Id) -> bool {
    Popup::is_id_open(&response.ctx, id) || response.clicked() || response.secondary_clicked()
}

/// Whether a menu is open in the window, however it was opened: one of egui's
/// popups (the bar's menus, the context menus, the drop-down lists), menu
/// mode's drop-down or the Overview's row menu.
pub(crate) fn any_open(ctx: &Context) -> bool {
    // The last two are no popups of egui's memory: they are open while drawn.
    let drawn = |id| ctx.memory(|m| m.areas().is_visible(&LayerId::new(Order::Foreground, id)));
    Popup::is_any_open(ctx)
        || (0..TOP_MENUS.len()).any(|i| drawn(menu_popup_id(&[i])))
        || drawn(row_menu_id())
}

/// Whether a bar at `bar` in `window` opens its menus upward: when its
/// centre is below the window's. The menu bar's drop-downs and the tab
/// bar's workspace switcher both ask it.
pub(crate) fn opens_upward(bar: Rect, window: Rect) -> bool {
    bar.center().y > window.center().y
}

/// Where the bar's drop-downs open: under their titles, as egui opens them,
/// or, from a bar in the window's lower half, above them, each drop-down's
/// bottom edge on the bar's top and its rows in their usual order. A
/// submenu then opens upward from its entry too, in menu mode and with the
/// mouse (see `submenu.rs`), so a list fits above the entry and none covers
/// the bar, unless the window has under about two rows of room above the
/// entry, when egui moves the submenu down into the window, over the bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Opening {
    /// When the bar opens its menus upward: the lowest a drop-down at this
    /// level may reach (the bar's top, then each open entry's).
    upward_from: Option<f32>,
}

impl Opening {
    /// Where the bar drawn in `ui` opens its menus. The bar's panel clips
    /// its contents to its own rect, so `ui`'s clip rect is the bar.
    pub(super) fn of(ui: &Ui) -> Self {
        let bar = ui.clip_rect();
        Self {
            upward_from: opens_upward(bar, ui.ctx().content_rect()).then_some(bar.min.y),
        }
    }

    /// A drop-down opened downward, from a bar at the window's top: where
    /// the context menus open too.
    pub(super) const DOWN: Self = Self { upward_from: None };

    /// Whether the menus open upward, from a bar in the window's lower half.
    pub(super) fn is_upward(self) -> bool {
        self.upward_from.is_some()
    }

    /// The rect a top menu's drop-down opens against: its title's, reaching
    /// up to the bar's top when it opens upward.
    pub(super) fn anchor(self, title: &Response) -> PopupAnchor {
        let r = title.interact_rect;
        match self.upward_from {
            Some(top) => PopupAnchor::from(Rect::from_min_max(egui::pos2(r.min.x, top), r.max)),
            None => PopupAnchor::from(title),
        }
    }

    /// How a top menu's drop-down is aligned to [`Self::anchor`].
    pub(super) fn align(self) -> RectAlign {
        match self.upward_from {
            Some(_) => RectAlign::TOP_START,
            None => RectAlign::BOTTOM_START,
        }
    }

    /// How a submenu is aligned to its entry: beside it, its top on the
    /// entry's, or, opening upward, its bottom on the entry's.
    pub(super) fn submenu_align(self) -> RectAlign {
        match self.upward_from {
            Some(_) => RectAlign::RIGHT_END,
            None => RectAlign::RIGHT_START,
        }
    }

    /// Where a submenu opened from an entry reaching down to `entry_bottom`
    /// opens: opening upward, no lower than that entry.
    pub(super) fn beside(self, entry_bottom: f32) -> Self {
        Self {
            upward_from: self.upward_from.map(|y| y.min(entry_bottom)),
        }
    }

    /// The lowest a list's drop-down may reach: [`Self::beside`]'s entry or
    /// the bar's top when it opens upward, else the window's bottom.
    pub(super) fn floor(self, window: Rect) -> f32 {
        self.upward_from.unwrap_or(window.max.y)
    }
}
