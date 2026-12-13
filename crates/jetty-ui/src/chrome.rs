//! The chrome's look: the bundled Inter fonts, the egui style and the colours.
//!
//! Every chrome colour is derived from the active colour scheme, so the menu
//! bar and tab bar follow the terminal's background (dark or light) and the
//! rest of the scheme. The chrome draws no lines of its own to
//! separate the menu bar, tab bar and panes: surfaces differ by a shade.
//!
//! This file holds the fonts and the egui styles; the colours derived from a
//! scheme are the child `colors`, whose names the parent re-exports. The child
//! `roles` steps each fill and edge from the terminal's background in the
//! perceptual `OKLab` space, which the child `oklab` converts to and from.

use egui::containers::menu::MenuConfig;
use egui::style::StyleModifier;
use egui::{
    Color32, Context, FontData, FontDefinitions, FontFamily, FontId, Frame, Margin, Stroke, Style,
    TextStyle, Vec2, Visuals, vec2,
};

use std::sync::{Arc, LazyLock};

mod colors;
mod oklab;
mod roles;

pub use self::colors::{ChromeColors, chrome_colors, link_colors};
pub(crate) use self::colors::{MIN_CONTRAST, color32, contrast32};

/// The named font family holding Inter Medium (selected tab and similar).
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

/// Inter Medium at `size` points. The context must have [`fonts`] installed.
#[must_use]
pub fn medium(size: f32) -> FontId {
    static FAMILY: LazyLock<Arc<str>> = LazyLock::new(|| MEDIUM.into());
    FontId::new(size, FontFamily::Name(Arc::clone(&FAMILY)))
}

/// Installs [`fonts`]; once, before the first frame.
pub fn install_fonts(ctx: &Context) {
    ctx.set_fonts(fonts());
}

/// Body and Button text size; Small and Heading keep egui's ratio to it.
const BODY_PT: f32 = 13.5;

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
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, colors.text);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, colors.text);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, colors.strong);
    v.widgets.active.fg_stroke = Stroke::new(1.0, colors.strong);
    v.widgets.open.fg_stroke = Stroke::new(1.0, colors.strong);
    // Framed buttons (dialogs, toasts, the Overview) show a quiet fill at
    // rest; menus stay frameless through `menu_styles`.
    v.widgets.inactive.weak_bg_fill = colors.button;
    v.widgets.hovered.weak_bg_fill = colors.button_hover;
    v.widgets.active.weak_bg_fill = colors.active;
    v.widgets.open.weak_bg_fill = colors.active;
    v.widgets.inactive.bg_stroke = Stroke::NONE;
    v.widgets.hovered.bg_stroke = Stroke::NONE;
    v.widgets.active.bg_stroke = Stroke::NONE;
    v.widgets.open.bg_stroke = Stroke::NONE;
    style.visuals = v;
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

/// The workspace switcher's style: its combo box rests without a fill
/// (only the active tab has one at rest) and takes `hover` under the pointer
/// and while its list is open, as the `[+ New | ▾]` button does.
pub fn switcher_style_to(style: &mut Style, colors: &ChromeColors) {
    let w = &mut style.visuals.widgets;
    w.inactive.weak_bg_fill = Color32::TRANSPARENT;
    w.hovered.weak_bg_fill = colors.hover;
    w.active.weak_bg_fill = colors.active;
    w.open.weak_bg_fill = colors.hover;
}

/// A drop-down menu's style: the menu bar's, with rows hovered in
/// `menu_hover` (they sit on the darker `menu` fill, not on the bar), a deep
/// shadow and a faint 1 px edge.
pub fn popup_menu_style_to(style: &mut Style, colors: &ChromeColors) {
    menu_bar_style_to(style, colors);
    let v = &mut style.visuals;
    v.window_fill = colors.menu;
    v.widgets.hovered.weak_bg_fill = colors.menu_hover;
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
    let id = egui::Id::unique("jetty-menu-styles");
    if let Some((c, styles)) = ctx.data(|d| d.get_temp::<(ChromeColors, MenuStyles)>(id))
        && c == *colors
    {
        return styles;
    }
    let (bar, popup) = (*colors, *colors);
    let popup = StyleModifier::new(move |s| popup_menu_style_to(s, &popup));
    let styles = MenuStyles {
        bar: StyleModifier::new(move |s| menu_bar_style_to(s, &bar)),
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

/// The tab bar's frame: the recessed well and the margin the panel's default
/// frame plus two points above and below gave.
pub fn bar_frame(colors: &ChromeColors) -> Frame {
    Frame::new()
        .fill(colors.well)
        .inner_margin(Margin::symmetric(8, 4))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Color32, FontId};
    use jetty_config::{Rgb, SCHEME_NAMES, scheme};

    #[test]
    fn medium_shares_one_family_name() {
        let (FontFamily::Name(a), FontFamily::Name(b)) = (medium(10.0).family, medium(12.0).family)
        else {
            panic!("not a named family");
        };
        assert!(Arc::ptr_eq(&a, &b), "medium() must not allocate a name");
    }

    #[test]
    fn strong_and_text_tell_the_widget_states_apart() {
        for name in SCHEME_NAMES {
            let c = chrome_colors(&scheme(name).unwrap());
            assert_ne!(c.strong, c.text, "{name}");
            let mut style = Style::default();
            apply_style_to(&mut style, &c);
            let w = &style.visuals.widgets;
            assert_eq!(w.inactive.fg_stroke.color, c.text, "{name} inactive");
            for (state, stroke) in [
                ("hovered", w.hovered.fg_stroke),
                ("active", w.active.fg_stroke),
                ("open", w.open.fg_stroke),
            ] {
                assert_eq!(stroke.color, c.strong, "{name} {state}");
            }
        }
    }

    #[test]
    fn chrome_follows_a_light_scheme() {
        let c = chrome_colors(&scheme("crisp-light").unwrap());
        assert!(!c.dark);
        let mut st = egui::Style::default();
        apply_style_to(&mut st, &c);
        assert!(!st.visuals.dark_mode);
        let mut st = egui::Style::default();
        apply_style_to(&mut st, &chrome_colors(&scheme("crisp-dark").unwrap()));
        assert!(st.visuals.dark_mode);
    }

    #[test]
    fn the_popup_style_has_a_deep_shadow_and_a_faint_edge() {
        let c = chrome_colors(&scheme("crisp-dark").unwrap());
        let mut st = egui::Style::default();
        apply_style_to(&mut st, &c);
        popup_menu_style_to(&mut st, &c);
        let v = &st.visuals;
        assert_eq!(v.window_fill, c.menu);
        assert_eq!(v.widgets.hovered.weak_bg_fill, c.menu_hover);
        assert_eq!(v.popup_shadow.offset, [0, 8]);
        assert_eq!(v.popup_shadow.blur, 22);
        assert_eq!(v.popup_shadow.color, Color32::from_black_alpha(179));
        assert_eq!(v.window_stroke.width, 1.0);
        assert_eq!(
            v.window_stroke.color,
            Color32::from_rgba_unmultiplied(255, 255, 255, 10)
        );
    }

    #[test]
    fn menu_styles_have_the_chrome_padding_and_hover_fills() {
        let c = chrome_colors(&scheme("crisp-dark").unwrap());
        let mut bar = egui::Style::default();
        apply_style_to(&mut bar, &c);
        let mut popup = bar.clone();
        menu_bar_style_to(&mut bar, &c);
        popup_menu_style_to(&mut popup, &c);
        for (what, st, hover) in [("bar", &bar, c.hover), ("popup", &popup, c.menu_hover)] {
            assert_eq!(st.spacing.button_padding, egui::vec2(10.0, 5.0), "{what}");
            let w = &st.visuals.widgets;
            assert_eq!(w.inactive.weak_bg_fill, Color32::TRANSPARENT, "{what}");
            assert_eq!(w.hovered.weak_bg_fill, hover, "{what}");
        }
    }

    #[test]
    fn framed_buttons_have_a_resting_fill_that_shows_and_reads() {
        for name in SCHEME_NAMES {
            let c = chrome_colors(&scheme(name).unwrap());
            let mut st = egui::Style::default();
            apply_style_to(&mut st, &c);
            let w = &st.visuals.widgets;
            assert_ne!(w.inactive.weak_bg_fill, Color32::TRANSPARENT, "{name}");
            // As visible as a hovered title on the bar: on the bar, on a
            // dialog (popup), and when hovered.
            let step = contrast32(c.hover, c.menu_bar) - 0.005;
            let rest = w.inactive.weak_bg_fill;
            for (what, a, b) in [
                ("rest on menu_bar", rest, c.menu_bar),
                ("rest on popup", rest, c.popup),
                ("hover on rest", w.hovered.weak_bg_fill, rest),
            ] {
                let r = contrast32(a, b);
                assert!(r >= step, "{name}: {what} {r:.3} < {step:.3}");
            }
            for (state, v) in [
                ("rest", w.inactive),
                ("hover", w.hovered),
                ("pressed", w.active),
            ] {
                let r = contrast32(v.fg_stroke.color, v.weak_bg_fill);
                assert!(r >= 4.5, "{name}: button text at {state} is {r:.2}");
            }
        }
    }

    #[test]
    fn a_mid_grey_background_keeps_chrome_text_readable() {
        // #999999 has a luminance under 0.5, yet black text reads on it far
        // better than white: the chrome must count it as light.
        let mut s = scheme("crisp-dark").unwrap();
        s.background = Rgb(0x99, 0x99, 0x99);
        let c = chrome_colors(&s);
        let matrix = [
            ("strong", c.strong, vec![c.menu_bar, c.hover, c.active]),
            ("text", c.text, vec![c.menu_bar, c.hover, c.popup, c.active]),
            ("dim", c.dim, vec![c.menu_bar, c.popup]),
        ];
        for (what, text, fills) in matrix {
            for fill in fills {
                let r = contrast32(text, fill);
                assert!(r >= 4.5, "{what} on {fill:?} is {r:.2}");
            }
        }
        assert!(!c.dark, "a mid-grey chrome takes dark text");
        let mut st = egui::Style::default();
        apply_style_to(&mut st, &c);
        assert!(!st.visuals.dark_mode);
    }

    #[test]
    fn style_has_the_chrome_sizes_and_padding() {
        let mut st = egui::Style::default();
        apply_style_to(&mut st, &chrome_colors(&scheme("crisp-dark").unwrap()));
        assert_eq!(st.text_styles[&egui::TextStyle::Body].size, 13.5);
        assert_eq!(st.text_styles[&egui::TextStyle::Button].size, 13.5);
        assert_eq!(st.text_styles[&egui::TextStyle::Monospace].size, 13.0);
        assert_eq!(st.spacing.button_padding, egui::vec2(10.0, 5.0));
    }

    #[test]
    fn chrome_glyphs_render_with_jetty_fonts() {
        let mut h = crate::test_frame::HeadlessUi::unstyled(egui::Vec2::splat(100.0));
        h.frame(Vec::new(), |_| {});
        let ctx = &h.ctx;
        let mut glyphs: Vec<String> = ["▾", "×", "+ New", "↑", "↓", "+ Add font"]
            .map(str::to_owned)
            .into();
        glyphs.extend(
            jetty_config::default_profiles()
                .into_iter()
                .map(|p| p.icon.unwrap_or_default()),
        );
        for g in &glyphs {
            for font in [FontId::proportional(13.5), medium(13.5)] {
                assert!(
                    ctx.fonts_mut(|f| f.has_glyphs(&font, g)),
                    "{g:?} has no glyph in {font:?}"
                );
            }
        }
    }
}
