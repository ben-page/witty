//! A submenu of a drop-down opened with the mouse from a menu bar that
//! opens upward. It opens beside its entry, on the left when the window has
//! no room on the right, and upward: its last row on the entry's line and
//! its frame ending one frame margin below the entry's row, level with its
//! parent's frame. So it stays above the bar, unless it is taller than the
//! room above its entry (a fixed submenu taller than that, which none is,
//! or a list in a window with under about two rows of room above the
//! entry, since `list_scroll` keeps a list at least one row tall); egui then
//! moves it down into the window, over the bar. With no room on either side
//! it stays on its entry's line and egui moves it sideways into the window,
//! over its parent.
//!
//! egui's `SubMenu` places a submenu with `RIGHT_START` first (its top on
//! the entry's top) and falls back to alignments that reach down, so it is
//! built again here on egui's public menu API, with the same ids, state,
//! gap and pointer behaviour: hovering the entry opens it when no sibling
//! submenu is open, and a click opens it too; hovering another entry of the
//! same menu closes it, unless the pointer is moving towards it; one
//! submenu is open per menu level; a click on a command inside closes every
//! level, and a click outside them all closes them all.
//!
//! Of egui's keyboard handling it keeps what its public API reaches: an
//! arrow right, or Enter or Space, on the focused entry opens the submenu,
//! and a pointer at rest does not close a submenu opened so. It cannot move
//! the focus into the submenu on opening, open the submenu when the arrows
//! focus its entry, or close it when the arrows move away: egui keeps the
//! state for those private. In the window the terminal keeps the keyboard
//! focus and takes the arrows, so the arrows never reach a menu opened with
//! the mouse; menu mode is the menus' keyboard path.

use egui::containers::menu::{MenuConfig, MenuState, SubMenu, SubMenuButton};
use egui::{
    Align, Button, FocusDirection, Frame, Id, IntoAtoms, Key, Layout, PointerButton, Popup,
    PopupCloseBehavior, PopupKind, Response, Ui, UiKind, UiStackInfo, Vec2, Widget as _,
};

use super::opening::Opening;

/// Draws a submenu entry showing `atoms` (with egui's submenu arrow, as
/// `Ui::menu_button` draws one inside a menu) and, while it is open, its
/// submenu placed by `opening` (a bar that opens upward), its rows drawn by
/// `add_contents` with where the submenu's own submenus open. Returns what
/// `add_contents` returned, when the submenu was shown.
///
/// It must be drawn inside a drop-down (a popup menu whose `MenuConfig` is
/// not a bar's): the submenu takes on that config as it is, and egui keeps
/// the field that marks a bar private, so it cannot clear it as egui's
/// `SubMenu` does. Inside a `MenuBar` row the submenu would count as a bar.
pub(super) fn upward_submenu<'a, R>(
    ui: &mut Ui,
    atoms: impl IntoAtoms<'a>,
    opening: Opening,
    add_contents: impl FnOnce(&mut Ui, Opening) -> R,
) -> Option<R> {
    let widget_id = ui.next_auto_id();
    let id = SubMenu::id_from_widget_id(widget_id);
    let open = MenuState::from_ui(ui, |state, _| state.open_item == Some(id));
    // An open submenu's entry looks open, as `SubMenuButton` draws it.
    let inactive = ui.style().visuals.widgets.inactive;
    if open {
        ui.style_mut().visuals.widgets.inactive = ui.style().visuals.widgets.open;
    }
    let button = Button::new(atoms.into_atoms())
        .right_text(SubMenuButton::arrow_atom(None))
        .ui(ui);
    ui.style_mut().visuals.widgets.inactive = inactive;
    let inner = opening.beside(button.interact_rect.max.y);
    show(ui, &button, id, opening, |ui| add_contents(ui, inner))
}

/// Where a submenu entry opened from the keyboard keeps that it was: a
/// pointer at rest does not close it then.
fn ignore_hover_id(id: Id) -> Id {
    id.with("witty-submenu-ignore-hover")
}

/// `SubMenu::show` with the submenu `id` of the entry `button` placed by
/// `opening`: see the module's doc for what it does as egui's does and
/// what it cannot.
fn show<R>(
    ui: &Ui,
    button: &Response,
    id: Id,
    opening: Opening,
    content: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    // Measures the gap and the entry's expansion, as egui's does.
    let frame = Frame::menu(ui.style());
    let parent = Parent::of(ui, &frame);
    let mut open = Decision::decide(ui, button, id, &parent);

    // Half the frame's margin brings the frames edge to edge; then the gap.
    let gap = frame.total_margin().sum().x * 0.5 + parent.config.submenu_gap;
    // The entry grows by half the frame's margin above and below, so the
    // submenu's last row lines up with it.
    let mut anchor = button.clone();
    anchor.interact_rect = anchor
        .interact_rect
        .expand2(Vec2::new(0.0, frame.total_margin().sum().y * 0.5));
    let align = opening.submenu_align();
    // Only the mirror image: egui's other alignments reach below the entry.
    let mirror = [align.flipped_x()];
    let mut popup = Popup::from_response(&anchor)
        .id(id)
        .kind(PopupKind::Menu)
        .open(open.is_open)
        .align(align)
        .align_alternatives(&mirror)
        .layout(Layout::top_down_justified(Align::Min))
        .gap(gap)
        .style(parent.config.style.clone())
        // The clicks are handled in `Decision::closes`, as egui's are.
        .close_behavior(PopupCloseBehavior::IgnoreClicks);
    // Built only while open: a closed popup never uses it, and it is a map
    // insert for every submenu entry of an open drop-down each frame.
    if open.is_open {
        popup = popup.info(
            UiStackInfo::new(UiKind::Menu)
                .with_tag_value(MenuConfig::MENU_CONFIG_TAG, parent.config.clone()),
        );
    }
    let shown = popup.show(|ui| {
        // A click on the entry keeps the submenu on top.
        if button.clicked() || button.is_pointer_button_down_on() {
            ui.ctx().move_to_top(ui.layer_id());
        }
        content(ui)
    });

    if let Some(popup) = &shown
        && open.closes(ui, button, id, &parent, &popup.response)
    {
        open.set_open = Some(false);
    }
    if let Some(set_open) = open.set_open {
        MenuState::from_id(ui.ctx(), parent.menu_id, |state| {
            state.open_item = set_open.then_some(id);
        });
    }
    shown.map(|r| r.inner)
}

/// The menu a submenu entry is in, read before the submenu is drawn.
struct Parent {
    /// The menu's id, under which egui keeps its [`MenuState`].
    menu_id: Id,
    /// The submenu open in it, if any.
    open_item: Option<Id>,
    /// The menu as drawn last pass; always there for an entry drawn inside
    /// it.
    root: Option<Response>,
    /// Its config, which its submenus take on.
    config: MenuConfig,
    /// The pointer is over the menu's rows (not its border).
    hovered: bool,
}

impl Parent {
    /// The menu `ui` is in, marked shown for this pass, as egui's
    /// `SubMenu` marks it.
    fn of(ui: &Ui, frame: &Frame) -> Self {
        let ctx = ui.ctx();
        let (open_item, menu_id) =
            MenuState::from_ui(ui, |state, stack| (state.open_item, stack.unique_id));
        MenuState::mark_shown(ctx, menu_id);
        let root = ctx.read_response(menu_id);
        let hovered = root.as_ref().is_some_and(|root| {
            let rows = root.rect - frame.total_margin();
            ctx.pointer_hover_pos().is_some_and(|pos| {
                ctx.layer_id_at(pos) == Some(root.layer_id) && rows.contains(pos)
            })
        });
        Self {
            menu_id,
            open_item,
            root,
            config: MenuConfig::find(ui),
            hovered,
        }
    }
}

/// Whether a submenu is open this pass, and what it tells its menu.
struct Decision {
    /// It is shown this pass.
    is_open: bool,
    /// The open state to store in the menu, when it changes.
    set_open: Option<bool>,
    /// The pointer is over the entry or the spacing around it.
    entry_hovered: bool,
    /// It was opened from the keyboard and the pointer has not moved since:
    /// hovering another entry does not close it.
    ignore_hover: bool,
}

impl Decision {
    /// Opens or closes the submenu `id` of `button` on the entry's input,
    /// as egui's `SubMenu` does before drawing it.
    fn decide(ui: &Ui, button: &Response, id: Id, parent: &Parent) -> Self {
        let was_open = parent.open_item == Some(id);
        // The entry and half the spacing around it, so no gap between
        // entries leaves the pointer over none.
        let entry_rect = button.rect.expand2(ui.style().spacing.item_spacing / 2.0);
        let entry_hovered = ui
            .ctx()
            .pointer_hover_pos()
            .is_some_and(|pos| entry_rect.contains(pos));

        // `clicked` includes Enter, Space and accessibility clicks.
        let clicked = button.clicked();
        let by_keyboard = clicked && !button.clicked_by(PointerButton::Primary);
        let focused = button.enabled() && button.has_focus();
        // An arrow right on the focused entry moves no focus: it opens the
        // submenu (egui reads its focus direction, which it keeps private).
        let arrow_right =
            focused && ui.input(|i| i.key_pressed(Key::ArrowRight) && i.modifiers.is_none());
        if arrow_right {
            ui.memory_mut(|mem| mem.move_focus(FocusDirection::None));
        }
        let enter = arrow_right || (focused && by_keyboard);
        let keyboard_open = enter || (!was_open && by_keyboard);
        let pointer_changed =
            ui.input(|i| i.pointer.delta() != Vec2::ZERO || i.pointer.any_click());
        let at = ignore_hover_id(id);
        let ignore_hover = if keyboard_open {
            ui.data_mut(|d| d.insert_temp(at, true));
            true
        } else if !was_open || pointer_changed {
            ui.data_mut(|d| d.remove::<bool>(at));
            false
        } else {
            ui.data(|d| d.get_temp::<bool>(at).unwrap_or(false))
        };

        let mut open = Self {
            is_open: was_open,
            set_open: None,
            entry_hovered,
            ignore_hover,
        };
        // An accessibility click on the open entry closes it.
        if was_open && by_keyboard && !enter {
            open.set_open = Some(false);
            open.is_open = false;
        }
        let hover_open = entry_hovered && parent.open_item.is_none();
        if button.enabled() && (enter || (!was_open && clicked) || hover_open) {
            open.set_open = Some(true);
            open.is_open = true;
            // One submenu open per menu level.
            MenuState::from_id(ui.ctx(), parent.menu_id, |state| state.open_item = None);
        }
        open
    }

    /// Whether the shown submenu `popup` of `button` closes after this
    /// pass, as egui's `SubMenu` decides: on a click inside or outside
    /// every level (as the menu's config says), or on the pointer resting
    /// on another entry of its menu. A command picked inside closes the
    /// levels above it too.
    fn closes(
        &self,
        ui: &Ui,
        button: &Response,
        id: Id,
        parent: &Parent,
        popup: &Response,
    ) -> bool {
        let ctx = ui.ctx();
        let is_deepest = MenuState::is_deepest_open_sub_menu(ctx, id);
        // A click in neither this submenu nor its menu (whose other entries
        // would have closed it) closes every level.
        let clicked_outside = is_deepest
            && popup.clicked_elsewhere()
            && parent
                .root
                .as_ref()
                .is_some_and(Response::clicked_elsewhere);
        // A click on the entry never closes its submenu.
        let clicked_inside = is_deepest
            && !button.clicked()
            && ctx.input(|i| i.pointer.any_click())
            && ctx
                .pointer_hover_pos()
                .is_some_and(|pos| popup.interact_rect.contains(pos));
        let click_close = match parent.config.close_behavior {
            PopupCloseBehavior::CloseOnClick => clicked_outside || clicked_inside,
            PopupCloseBehavior::CloseOnClickOutside => clicked_outside,
            PopupCloseBehavior::IgnoreClicks => false,
        };
        if click_close {
            ui.close();
        }

        let moving_towards = ui.input(|i| i.pointer.is_moving_towards_rect(&popup.rect));
        if moving_towards {
            // Again next frame, to see when it stops moving towards it.
            ui.request_repaint();
        }
        let hovering_other_entry = self.is_open
            && !self.ignore_hover
            && !self.entry_hovered
            && !popup.contains_pointer()
            && !moving_towards
            && parent.hovered;

        if popup.should_close() {
            ui.close();
        }
        if ui.will_parent_close() {
            ui.data_mut(egui::util::IdTypeMap::remove_by_type::<MenuState>);
        }
        click_close || hovering_other_entry
    }
}
