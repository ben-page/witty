//! The chrome's look: the bundled Inter fonts, the egui style and the colours.
//!
//! Every chrome colour is derived from the active colour scheme, so the menu
//! bar and tab bar follow the terminal's background (dark or light) and the
//! rest of the scheme; a few keep a fixed hue (status words, errors), adjusted
//! to read on it. Controls have borders; areas such as the menu bar and
//! the tab bar differ by a perceptual lightness step, not a line. The lines
//! that are drawn (split panes' separators, the activity panel's edge, menu
//! separators) share one colour, `divider`.
//!
//! This file holds the fonts and the egui styles; the colours derived from a
//! scheme are the child `colors`, whose names the parent re-exports. The child
//! `roles` steps each fill and edge from the terminal's background in the
//! perceptual `OKLab` space, which the child `oklab` converts to and from. The
//! child `contrast` holds the colour helpers the others share: mixing, WCAG
//! contrast and the text guards. The child `segmented` draws the segmented
//! control.
//!
//! Painters read their colours from `ChromeColors` and never mix colours
//! themselves; a new surface is a new role (ADR-0058).

use egui::containers::menu::MenuConfig;
use egui::style::{ScrollStyle, StyleModifier};
use egui::{
    Color32, Context, FontData, FontDefinitions, FontFamily, FontId, Frame, Margin, Response,
    Stroke, Style, TextEdit, TextStyle, Ui, Vec2, Visuals, vec2,
};

use std::sync::{Arc, LazyLock};

mod colors;
mod contrast;
mod oklab;
mod roles;
pub(crate) mod segmented;

pub use self::colors::{ChromeColors, chrome_colors, link_colors};
pub(crate) use self::contrast::{MIN_CONTRAST, color32, contrast32};

/// The medium UI weight (selected tab and similar). Defaults to Inter Medium.
pub const MEDIUM: &str = "inter-medium";

/// The bundled fonts: Inter Regular first in `Proportional`, egui's defaults
/// after it (they carry the glyphs Inter lacks); [`MEDIUM`] holds Inter Medium
/// then the same fallbacks.
#[must_use]
pub fn fonts() -> FontDefinitions {
    let mut defs = FontDefinitions::default();
    defs.font_data.insert(
        "inter-regular".to_owned(),
        Arc::new(FontData::from_static(include_bytes!(
            "../../../assets/fonts/Inter-Regular.ttf"
        ))),
    );
    defs.font_data.insert(
        MEDIUM.to_owned(),
        Arc::new(FontData::from_static(include_bytes!(
            "../../../assets/fonts/Inter-Medium.ttf"
        ))),
    );
    // Inter lacks some symbols the chrome draws ("▾"); egui's proportional
    // fonts then its monospace ones (Hack has them) are the fallbacks.
    let mut fallbacks = defs
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    for name in defs
        .families
        .get(&FontFamily::Monospace)
        .cloned()
        .unwrap_or_default()
    {
        if !fallbacks.contains(&name) {
            fallbacks.push(name);
        }
    }
    let with = |first: &str| {
        let mut v = vec![first.to_owned()];
        v.extend(fallbacks.iter().cloned());
        v
    };
    let regular = with("inter-regular");
    let medium = with(MEDIUM);
    defs.families.insert(FontFamily::Proportional, regular);
    defs.families
        .insert(FontFamily::Name(MEDIUM.into()), medium);
    defs
}

/// Keeps Inter and the symbol fonts behind each selected UI weight.
pub(crate) fn with_ui_font([regular, medium]: [FontData; 2]) -> FontDefinitions {
    let mut defs = fonts();
    for (family, name, data) in [
        (FontFamily::Proportional, "ui-regular", regular),
        (FontFamily::Name(MEDIUM.into()), "ui-medium", medium),
    ] {
        defs.font_data.insert(name.to_owned(), Arc::new(data));
        defs.families
            .entry(family)
            .or_default()
            .insert(0, name.to_owned());
    }
    defs
}

/// The medium UI weight at `size` points. The context must have [`fonts`] installed.
#[must_use]
pub fn medium(size: f32) -> FontId {
    static FAMILY: LazyLock<Arc<str>> = LazyLock::new(|| MEDIUM.into());
    FontId::new(size, FontFamily::Name(Arc::clone(&FAMILY)))
}

/// Installs [`fonts`]; once, before the first frame.
pub fn install_fonts(ctx: &Context) {
    ctx.set_fonts(fonts());
}

/// Padding and corners shared by dialogs, including the command palette.
pub(crate) const DIALOG_PAD: f32 = 20.;

pub(crate) fn dialog_frame(ctx: &Context) -> egui::Frame {
    let style = ctx.global_style();
    egui::Frame::popup(&style)
        .stroke(Stroke::new(
            EDGE_W,
            style.visuals.widgets.inactive.bg_stroke.color,
        ))
        .inner_margin(DIALOG_PAD)
        .corner_radius(8.)
}

/// Body and Button text size; Small and Heading keep egui's ratio to it.
const BODY_PT: f32 = witty_config::DEFAULT_UI_FONT_SIZE;

/// The zoom at which the interface's body text is `size_px` logical pixels. Everything egui draws in points
/// takes it, so rows and icons keep fitting their text.
pub fn ui_zoom(size_px: f32) -> f32 {
    size_px / BODY_PT
}

/// Button padding, in the menu bar and its drop-downs too.
pub const BUTTON_PADDING: Vec2 = vec2(10.0, 5.0);

/// Sets `style`'s text sizes, spacing and visuals from `colors`. Monospace
/// keeps its size.
pub fn apply_style_to(style: &mut Style, colors: &ChromeColors) {
    let scale = BODY_PT / 13.0;
    for (ts, size) in [
        (TextStyle::Small, 9.0 * scale),
        (TextStyle::Body, BODY_PT),
        (TextStyle::Button, BODY_PT),
        (TextStyle::Heading, 18.0 * scale),
    ] {
        style.text_styles.insert(ts, FontId::proportional(size));
    }
    style.spacing.button_padding = BUTTON_PADDING;

    let mut v = if colors.dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    v.panel_fill = colors.menu_bar;
    v.window_fill = colors.popup;
    v.window_stroke = Stroke::NONE;
    v.menu_corner_radius = egui::CornerRadius::same(6);
    // Text egui would draw in a colour of its own: hints and shortcuts,
    // warnings, errors, links, and a highlighted row or selected text.
    v.weak_text_color = Some(colors.dim);
    v.warn_fg_color = colors.warn_text;
    v.error_fg_color = colors.error_text;
    v.hyperlink_color = colors.link_text;
    v.selection.bg_fill = colors.highlight;
    v.selection.stroke.color = colors.highlight_text;
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, colors.text);
    // Separators, and a group's outline.
    v.widgets.noninteractive.bg_stroke = Stroke::new(EDGE_W, colors.divider);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, colors.text);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, colors.strong);
    v.widgets.active.fg_stroke = Stroke::new(1.0, colors.strong);
    v.widgets.open.fg_stroke = Stroke::new(1.0, colors.strong);
    // Framed buttons (dialogs, toasts, the Overview) show a quiet fill at
    // rest and a border in every state;
    // menu titles and rows stay frameless through `menu_styles`.
    v.widgets.inactive.weak_bg_fill = colors.button;
    v.widgets.hovered.weak_bg_fill = colors.button_hover;
    v.widgets.active.weak_bg_fill = colors.active;
    v.widgets.open.weak_bg_fill = colors.active;
    let edge = Stroke::new(EDGE_W, colors.button_edge);
    for w in [
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.bg_stroke = edge;
    }
    style.visuals = v;
    scroll_style_to(style, colors);
}

/// Width of a framed control's border, in points.
pub const EDGE_W: f32 = 1.0;

/// A scroll bar's width at rest, in points.
const BAR_REST: f32 = 6.0;
/// A scroll bar's width under the pointer, in points.
const BAR_HOVER: f32 = 10.0;
/// The room a scroll area keeps beside its content for the bar while the
/// content overflows: the bar at its widest and a gap, in points.
const BAR_ROOM: f32 = 12.0;

/// The chrome's scroll bars, one style for every scroll area
/// ([`apply_style_to`] applies it): a bar shows whenever the content
/// overflows, and only then; a quiet track (`scroll_track`) and a thumb
/// (`scroll_thumb`), both opaque at rest, so the thumb can be grabbed
/// without scrolling first; [`BAR_REST`] wide, [`BAR_HOVER`] under the
/// pointer. The content keeps clear of the bar: the area keeps
/// [`BAR_ROOM`] beside it while it overflows.
///
/// egui paints the track in `extreme_bg_color` and the thumb in the
/// widgets' `bg_fill` (at rest, hovered, pressed), so those take the bar's
/// colours here; text fields, which egui would fill with
/// `extreme_bg_color` too, take `field`. A check box (in a context menu) fills
/// its box with `bg_fill`, the thumb's colour.
pub fn scroll_style_to(style: &mut Style, colors: &ChromeColors) {
    style.spacing.scroll = ScrollStyle {
        floating: true,
        bar_width: BAR_HOVER,
        floating_width: BAR_REST,
        floating_allocated_width: BAR_ROOM,
        foreground_color: false,
        dormant_background_opacity: 1.0,
        active_background_opacity: 1.0,
        interact_background_opacity: 1.0,
        dormant_handle_opacity: 1.0,
        active_handle_opacity: 1.0,
        interact_handle_opacity: 1.0,
        ..ScrollStyle::solid()
    };
    let v = &mut style.visuals;
    v.extreme_bg_color = colors.scroll_track;
    v.text_edit_bg_color = Some(colors.field);
    for w in [
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
    ] {
        w.bg_fill = colors.scroll_thumb;
    }
}

/// A check box's style in a menu: egui fills its box with the widgets'
/// `bg_fill` (the scroll thumb's colour, [`scroll_style_to`]) and draws its
/// mark in `fg_stroke` (`text`, `strong` under the pointer); the box takes
/// `menu_hover` instead, which both read on and which shows on the menu.
/// Scoped to the check box: the menu's own list scroll keeps its thumb.
pub fn check_box_style_to(style: &mut Style, colors: &ChromeColors) {
    let w = &mut style.visuals.widgets;
    for v in [&mut w.inactive, &mut w.hovered, &mut w.active] {
        v.bg_fill = colors.menu_hover;
    }
}

/// A field's look on `visuals`: text fields, drop-downs and numbers are
/// filled in `field` and bordered in `field_edge` at rest and under the
/// pointer. egui draws a drop-down or a number like a framed button
/// (`button`, `button_edge`, [`apply_style_to`]) and borders a text field
/// with the same `bg_stroke`; a pressed field or an open drop-down keeps the
/// framed button's `active` look, and egui outlines a focused text field (a
/// number being typed into too) in the selection's colour.
fn field_visuals_to(visuals: &mut Visuals, colors: &ChromeColors) {
    let edge = Stroke::new(EDGE_W, colors.field_edge);
    let w = &mut visuals.widgets;
    for v in [&mut w.inactive, &mut w.hovered] {
        v.weak_bg_fill = colors.field;
        v.bg_stroke = edge;
    }
}

/// Runs `add` in a field's look ([`field_visuals_to`]), scoped to what it
/// adds: every chrome text field, drop-down and number is added through it.
pub fn field_look<R>(ui: &mut Ui, colors: &ChromeColors, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.scope(|ui| {
        field_visuals_to(ui.visuals_mut(), colors);
        add(ui)
    })
    .inner
}

/// Adds `edit`, a text field, in a field's look ([`field_look`]).
pub fn text_field(ui: &mut Ui, colors: &ChromeColors, edit: TextEdit<'_>) -> Response {
    field_look(ui, colors, |ui| ui.add(edit))
}

/// The menu bar's style: egui's menu style (frameless buttons) with the
/// chrome's button padding and fills.
pub fn menu_bar_style_to(style: &mut Style, colors: &ChromeColors) {
    egui::containers::menu::menu_style(style);
    style.spacing.button_padding = BUTTON_PADDING;
    let w = &mut style.visuals.widgets;
    w.hovered.weak_bg_fill = colors.hover;
    w.active.weak_bg_fill = colors.active;
    w.open.weak_bg_fill = colors.active;
}

/// A drop-down menu's style: the menu bar's, with rows hovered, pressed or
/// with egui's focus in `menu_hover` (they sit on the darker `menu` fill, not
/// on the bar, and a row's weak shortcut does not read on `active`), a deep
/// shadow and a faint 1 px edge. A row whose submenu is open keeps `active`:
/// its arrow is in the row's own text colour.
pub fn popup_menu_style_to(style: &mut Style, colors: &ChromeColors) {
    menu_bar_style_to(style, colors);
    let v = &mut style.visuals;
    v.window_fill = colors.menu;
    v.widgets.hovered.weak_bg_fill = colors.menu_hover;
    v.widgets.active.weak_bg_fill = colors.menu_hover;
    v.popup_shadow = egui::Shadow {
        offset: [0, 8],
        blur: 22,
        spread: 0,
        color: Color32::from_black_alpha(179),
    };
    let extreme = if colors.dark { 255 } else { 0 };
    v.window_stroke = Stroke::new(
        1.0,
        Color32::from_rgba_unmultiplied(extreme, extreme, extreme, 10),
    );
}

/// The styles for egui's menus, which otherwise apply egui's own
/// [`menu_style`](egui::containers::menu::menu_style) (2×0 padding, the
/// global hover fill) over the chrome's.
#[derive(Clone)]
pub struct MenuStyles {
    /// The menu bar's titles ([`menu_bar_style_to`]).
    pub bar: StyleModifier,
    /// Drop-downs, context menus and their submenus ([`popup_menu_style_to`]).
    pub popup: StyleModifier,
    /// A check box in a menu ([`check_box_style_to`]), over `popup`.
    pub check: StyleModifier,
    /// A menu config carrying `popup`.
    config: MenuConfig,
}

impl MenuStyles {
    /// The menu config for drop-downs: their style, passed on to submenus.
    #[must_use]
    pub fn config(&self) -> MenuConfig {
        self.config.clone()
    }
}

/// The [`MenuStyles`] for `colors`. Built once per set of colours and kept
/// in the context, so a frame only clones `Arc`s.
#[must_use]
pub fn menu_styles(ctx: &Context, colors: &ChromeColors) -> MenuStyles {
    let id = egui::Id::unique("witty-menu-styles");
    if let Some((c, styles)) = ctx.data(|d| d.get_temp::<(ChromeColors, MenuStyles)>(id))
        && c == *colors
    {
        return styles;
    }
    let (bar, popup, check) = (*colors, *colors, *colors);
    let popup = StyleModifier::new(move |s| popup_menu_style_to(s, &popup));
    let styles = MenuStyles {
        bar: StyleModifier::new(move |s| menu_bar_style_to(s, &bar)),
        check: StyleModifier::new(move |s| check_box_style_to(s, &check)),
        config: MenuConfig::new().style(popup.clone()),
        popup,
    };
    ctx.data_mut(|d| d.insert_temp(id, (*colors, styles.clone())));
    styles
}

/// [`apply_style_to`] on every style the context holds.
pub fn apply_style(ctx: &Context, colors: &ChromeColors) {
    ctx.all_styles_mut(|s| apply_style_to(s, colors));
}

/// The menu bar's frame: the raised bar fill, 10 horizontal by 6 vertical.
pub fn menu_frame(colors: &ChromeColors) -> Frame {
    Frame::new()
        .fill(colors.menu_bar)
        .inner_margin(Margin::symmetric(10, 6))
}

/// The tab bar's frame: the bar shade (`well`) and the margin the panel's default
/// frame plus two points above and below gave.
pub fn bar_frame(colors: &ChromeColors) -> Frame {
    Frame::new()
        .fill(colors.well)
        .inner_margin(Margin::symmetric(8, 4))
}

#[cfg(test)]
mod tests;
