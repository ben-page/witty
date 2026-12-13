//! The chrome's look: the bundled Inter fonts, the egui style and the colours.
//!
//! Every chrome colour is derived from the active colour scheme, so the menu
//! bar and tab bar follow the terminal's background (dark or light) and the
//! rest of the scheme. The chrome draws no lines of its own to
//! separate the menu bar, tab bar and panes: surfaces differ by a shade.
//!
//! This file holds the fonts and the egui styles; the colours derived from a
//! scheme are the child `colors`, whose names the parent re-exports. The child
//! `oklab` converts between sRGB and the perceptual `OKLab` space the colours
//! are built in.

use egui::containers::menu::MenuConfig;
use egui::style::StyleModifier;
use egui::{
    Color32, Context, FontData, FontDefinitions, FontFamily, FontId, Frame, Margin, Stroke, Style,
    TextStyle, Vec2, Visuals, vec2,
};

use std::sync::{Arc, LazyLock};

mod colors;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the colour roles consume the conversion")
)]
mod oklab;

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
    v.panel_fill = colors.bg;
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

/// The menu bar's frame: the chrome fill, 10 horizontal by 6 vertical.
pub fn menu_frame(colors: &ChromeColors) -> Frame {
    Frame::new()
        .fill(colors.bg)
        .inner_margin(Margin::symmetric(10, 6))
}

/// The tab bar's frame: the chrome fill and the margin the panel's default
/// frame plus two points above and below gave.
pub fn bar_frame(colors: &ChromeColors) -> Frame {
    Frame::new()
        .fill(colors.bg)
        .inner_margin(Margin::symmetric(8, 4))
}

#[cfg(test)]
mod tests {
    use super::colors::{contrast, mix, outread};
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
    fn crisp_dark_chrome_is_a_shade_off_the_terminal() {
        let c = chrome_colors(&scheme("crisp-dark").unwrap());
        assert_eq!(c.bg, Color32::from_rgb(0x21, 0x22, 0x25));
        assert_eq!(c.active, Color32::from_rgb(0x2e, 0x2f, 0x32));
        assert_eq!(c.strong, Color32::from_rgb(0xda, 0xda, 0xda));
    }

    #[test]
    fn crisp_dark_tab_and_card_fills() {
        let c = chrome_colors(&scheme("crisp-dark").unwrap());
        let rgb = |c: Color32| (c.r(), c.g(), c.b());
        assert_eq!(rgb(c.tab), (0x2a, 0x2b, 0x2e));
        assert_eq!(rgb(c.tab_hover), (0x32, 0x33, 0x35));
        assert_eq!(rgb(c.tab_active), (0x45, 0x46, 0x48));
        assert_eq!(rgb(c.card), (0x2e, 0x2f, 0x32));
        assert_eq!(rgb(c.card_header), (0x3a, 0x3a, 0x3d));
        assert_eq!(rgb(c.tab_text), (0xc7, 0xc7, 0xc7));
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
    fn tab_and_card_text_is_readable_on_every_scheme() {
        for name in SCHEME_NAMES {
            let c = chrome_colors(&scheme(name).unwrap());
            for fill in [c.tab, c.tab_hover] {
                assert!(
                    contrast32(c.tab_text, fill) >= MIN_CONTRAST,
                    "{name} tab_text"
                );
            }
            for fill in [c.tab_active, c.card, c.card_header] {
                assert!(contrast32(c.strong, fill) >= MIN_CONTRAST, "{name} strong");
                assert!(contrast32(c.text, fill) >= MIN_CONTRAST, "{name} text");
            }
            for fill in [c.card, c.card_header, c.tab_hover, c.tab_active] {
                let ratio = contrast32(c.card_dim, fill);
                assert!(ratio >= MIN_CONTRAST, "{name} card_dim {ratio:.2}");
            }
        }
    }

    #[test]
    fn fills_step_away_from_the_bar_in_order() {
        for name in SCHEME_NAMES {
            let c = chrome_colors(&scheme(name).unwrap());
            let (a, b, d) = (
                contrast32(c.tab, c.bg),
                contrast32(c.tab_hover, c.bg),
                contrast32(c.tab_active, c.bg),
            );
            assert!(a < b && b < d, "{name}: {a} {b} {d}");
        }
    }

    #[test]
    fn chrome_follows_an_overridden_background() {
        let mut s = scheme("crisp-dark").unwrap();
        s.background = Rgb(0, 0, 0);
        let c = chrome_colors(&s);
        assert_eq!(c.bg, color32(mix(Rgb(0, 0, 0), s.foreground, 0.03)));
        assert_eq!(c.bg, Color32::from_rgb(7, 7, 7));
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
    fn chrome_text_is_readable_on_every_scheme() {
        // Fill matrix: strong on bg, hover, active, popup_hover, button,
        // button_hover; text on bg, hover, popup, active, popup_hover,
        // button; dim on bg and popup only (never on a hover or active fill).
        for name in SCHEME_NAMES {
            let c = chrome_colors(&scheme(name).unwrap());
            let matrix = [
                (
                    "strong",
                    c.strong,
                    vec![
                        c.bg,
                        c.hover,
                        c.active,
                        c.popup_hover,
                        c.button,
                        c.button_hover,
                    ],
                ),
                (
                    "text",
                    c.text,
                    vec![c.bg, c.hover, c.popup, c.active, c.popup_hover, c.button],
                ),
                ("dim", c.dim, vec![c.bg, c.popup]),
            ];
            for (what, text, fills) in matrix {
                for fill in fills {
                    let r = contrast32(text, fill);
                    assert!(r >= 4.5, "{name}: {what} on {fill:?} is {r:.2}");
                }
            }
        }
    }

    #[test]
    fn menu_hint_and_pill_text_is_readable_on_every_scheme() {
        for name in SCHEME_NAMES {
            let c = chrome_colors(&scheme(name).unwrap());
            let matrix = [
                ("strong", c.strong, vec![c.menu, c.menu_hover, c.hint_lit]),
                ("text", c.text, vec![c.menu, c.menu_hover, c.pill_on]),
                ("dim", c.dim, vec![c.menu]),
            ];
            for (what, text, fills) in matrix {
                for fill in fills {
                    let r = contrast32(text, fill);
                    assert!(r >= MIN_CONTRAST, "{name}: {what} on {fill:?} is {r:.2}");
                }
            }
        }
    }

    #[test]
    fn the_lit_and_on_fills_tint_blue_on_the_default_scheme() {
        let c = chrome_colors(&scheme("crisp-dark").unwrap());
        for (what, f) in [("hint_lit", c.hint_lit), ("pill_on", c.pill_on)] {
            assert!(
                i16::from(f.b()) - i16::from(f.r()) >= 12,
                "{what} {f:?} is not tinted"
            );
        }
    }

    #[test]
    fn menus_sit_further_from_the_text_than_the_bar() {
        for name in SCHEME_NAMES {
            let c = chrome_colors(&scheme(name).unwrap());
            assert!(
                contrast32(c.menu, c.text) >= contrast32(c.bg, c.text),
                "{name}"
            );
            assert_ne!(c.menu_hover, c.menu, "{name}");
            // Further from the text is darker on a dark scheme, lighter on a light one.
            let lum = |x: Color32| i32::from(x.r()) + i32::from(x.g()) + i32::from(x.b());
            if c.dark {
                assert!(lum(c.menu) <= lum(c.bg), "{name}: the menu is not darker");
            } else {
                assert!(lum(c.menu) >= lum(c.bg), "{name}: the menu is not lighter");
            }
        }
    }

    #[test]
    fn the_hint_edges_show_against_what_they_outline() {
        // A stroke is not text, so it needs no 4.5; it needs to be seen. The faintest edge today
        // (solarized-light) measures 1.18; 1.15 keeps that look while failing an edge that has
        // sunk toward its fill (a one-pixel line is lost near 1.05).
        const MIN_EDGE: f32 = 1.15;
        for name in SCHEME_NAMES {
            let c = chrome_colors(&scheme(name).unwrap());
            // The faint badge and the off pill outline sit on the bar and the menus; the lit
            // badge's border sits on its own fill.
            for (what, edge, fill) in [
                ("hint_edge on bg", c.hint_edge, c.bg),
                ("hint_edge on menu", c.hint_edge, c.menu),
                ("hint_edge on menu_hover", c.hint_edge, c.menu_hover),
                ("hint_lit_edge on hint_lit", c.hint_lit_edge, c.hint_lit),
            ] {
                let r = contrast32(edge, fill);
                assert!(r >= MIN_EDGE, "{name}: {what} is {r:.2}");
            }
        }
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
    fn a_hovered_menu_row_stands_out_like_a_hovered_title() {
        for name in SCHEME_NAMES {
            let c = chrome_colors(&scheme(name).unwrap());
            let row = contrast32(c.menu_hover, c.menu);
            let title = contrast32(c.hover, c.bg);
            assert!(row >= title, "{name}: row {row:.3} < title {title:.3}");
        }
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
            let step = contrast32(c.hover, c.bg) - 0.005;
            let rest = w.inactive.weak_bg_fill;
            for (what, a, b) in [
                ("rest on bg", rest, c.bg),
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
            ("strong", c.strong, vec![c.bg, c.hover, c.active]),
            ("text", c.text, vec![c.bg, c.hover, c.popup, c.active]),
            ("dim", c.dim, vec![c.bg, c.popup]),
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
    fn chrome_text_is_readable_on_every_grey_background() {
        // The same fill matrix as `chrome_text_is_readable_on_every_scheme`,
        // for each of the 256 greys from #000000 to #ffffff.
        for g in 0..=255_u8 {
            let mut s = scheme("crisp-dark").unwrap();
            s.background = Rgb(g, g, g);
            let c = chrome_colors(&s);
            // The fills keep their order: each a step further from the bar, all
            // on the same side of it.
            let steps = [
                c.bg,
                c.popup,
                c.hover,
                c.active,
                c.popup_hover,
                c.button,
                c.button_hover,
            ];
            let lum = |x: Color32| i32::from(x.r()) + i32::from(x.g()) + i32::from(x.b());
            let up = steps.windows(2).all(|w| lum(w[1]) >= lum(w[0]));
            let down = steps.windows(2).all(|w| lum(w[1]) <= lum(w[0]));
            assert!(
                up || down,
                "#{g:02x}{g:02x}{g:02x}: fills out of order {steps:?}"
            );
            let matrix = [
                (
                    "strong",
                    c.strong,
                    vec![
                        c.bg,
                        c.hover,
                        c.active,
                        c.popup_hover,
                        c.button,
                        c.button_hover,
                        c.menu,
                        c.menu_hover,
                        c.hint_lit,
                    ],
                ),
                (
                    "text",
                    c.text,
                    vec![
                        c.bg,
                        c.hover,
                        c.popup,
                        c.active,
                        c.popup_hover,
                        c.button,
                        c.menu,
                        c.menu_hover,
                        c.pill_on,
                    ],
                ),
                ("dim", c.dim, vec![c.bg, c.popup, c.menu]),
            ];
            for (what, text, fills) in matrix {
                for fill in fills {
                    let r = contrast32(text, fill);
                    assert!(
                        r >= 4.5,
                        "#{g:02x}{g:02x}{g:02x}: {what} on {fill:?} is {r:.2}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_text_roles_read_in_order_on_every_scheme() {
        // `card_dim` is guarded on `tab_active`, where `text` already sits at MIN_CONTRAST, so it
        // reads level with `text` in a card: card_dim/text measures 0.994 to 1.000 on crisp-dark,
        // crisp-light, jetty-dark and gruvbox-dark. 2% keeps them while failing a card_dim that
        // reads clearly stronger than the text beside it.
        const CARD_DIM_SLACK: f32 = 1.02;
        for name in SCHEME_NAMES {
            let c = chrome_colors(&scheme(name).unwrap());
            for fill in [c.bg, c.popup, c.menu] {
                let (d, t, s) = (
                    contrast32(c.dim, fill),
                    contrast32(c.text, fill),
                    contrast32(c.strong, fill),
                );
                assert!(d >= MIN_CONTRAST, "{name}: dim on {fill:?} is {d:.2}");
                assert!(
                    d <= t,
                    "{name}: dim {d:.2} outreads text {t:.2} on {fill:?}"
                );
                assert!(
                    t <= s,
                    "{name}: text {t:.2} outreads strong {s:.2} on {fill:?}"
                );
            }
            for fill in [c.card, c.card_header, c.tab_hover, c.tab_active] {
                let (d, t) = (contrast32(c.card_dim, fill), contrast32(c.text, fill));
                assert!(
                    d / t <= CARD_DIM_SLACK,
                    "{name}: card_dim {d:.2} outreads text {t:.2} on {fill:?}"
                );
            }
        }
    }

    #[test]
    fn strong_moves_until_it_reads_at_least_as_strongly_as_text() {
        // No bundled scheme needs it (their strong already outreads their text), so the rule is
        // checked on its own: a dark chrome whose strong is greyer than its text.
        let (fills, text) = ([Rgb(30, 30, 30), Rgb(20, 20, 20)], Rgb(200, 200, 200));
        let strong = outread(Rgb(150, 150, 150), text, &fills, true);
        for f in fills {
            assert!(
                contrast(strong, f) >= contrast(text, f),
                "{strong:?} on {f:?}"
            );
        }
        let already = Rgb(230, 230, 230);
        assert_eq!(outread(already, text, &fills, true), already);
    }

    #[test]
    fn the_ordered_schemes_keep_their_text_roles() {
        // (dim, text, strong, card_dim): these schemes' bright black already reads weaker than
        // their text, so the ordering leaves them as they were.
        let hex = |c: Color32| format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b());
        for (name, roles) in [
            ("crisp-dark", ["#8b8d96", "#b3b3b3", "#dadada", "#b1b3b9"]),
            ("crisp-light", ["#4e5157", "#4e4f51", "#1c1e22", "#4c4f55"]),
            ("jetty-dark", ["#8b8b8b", "#aeaeae", "#d8d8d8", "#aeaeae"]),
            ("gruvbox-dark", ["#a6998d", "#c9c0a8", "#ebdbb2", "#c7c0b8"]),
        ] {
            let c = chrome_colors(&scheme(name).unwrap());
            let got = [c.dim, c.text, c.strong, c.card_dim].map(hex);
            assert_eq!(got, roles, "{name}");
        }
    }

    #[test]
    fn the_guard_lifts_a_dim_colour_that_is_the_background() {
        let s = scheme("solarized-dark").unwrap();
        let c = chrome_colors(&s);
        assert!(contrast32(color32(s.palette[8]), c.bg) < 4.5);
        assert_ne!(c.dim, color32(s.palette[8]));
    }

    #[test]
    fn the_guard_leaves_a_readable_dim_colour_alone() {
        let c = chrome_colors(&scheme("crisp-dark").unwrap());
        assert_eq!(c.dim, Color32::from_rgb(0x8b, 0x8d, 0x96));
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
