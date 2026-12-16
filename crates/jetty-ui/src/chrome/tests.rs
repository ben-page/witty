//! The chrome's egui styles: sizes, fills, borders and scroll bars.

use super::*;
use crate::test_frame::{Drawn, HeadlessUi};
use egui::epaint::RectShape;
use egui::{Color32, Event, FontId, Pos2, Rect, ScrollArea, Shape};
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
    for (what, st, hover, pressed) in [
        ("bar", &bar, c.hover, c.active),
        ("popup", &popup, c.menu_hover, c.menu_hover),
    ] {
        assert_eq!(st.spacing.button_padding, egui::vec2(10.0, 5.0), "{what}");
        let w = &st.visuals.widgets;
        assert_eq!(w.inactive.weak_bg_fill, Color32::TRANSPARENT, "{what}");
        assert_eq!(w.hovered.weak_bg_fill, hover, "{what}");
        assert_eq!(w.active.weak_bg_fill, pressed, "{what}");
        assert_eq!(w.open.weak_bg_fill, c.active, "{what}");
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
    let mut glyphs: Vec<String> = [
        "▾",
        "×",
        "+ New",
        "↑",
        "↓",
        "+ Add font",
        "‹ Profiles",
        "+ Add variable",
    ]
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

#[test]
fn framed_widgets_have_borders() {
    for name in SCHEME_NAMES {
        let c = chrome_colors(&scheme(name).unwrap());
        let mut st = egui::Style::default();
        apply_style_to(&mut st, &c);
        let edge = Stroke::new(1.0, c.button_edge);
        let w = &st.visuals.widgets;
        for (state, v) in [
            ("rest", w.inactive),
            ("hovered", w.hovered),
            ("pressed", w.active),
            ("open", w.open),
        ] {
            assert_eq!(
                v.bg_stroke, edge,
                "{name}: a framed widget's border, {state}"
            );
        }
        // Borders go around controls, not menu titles or a menu's rows.
        let mut bar = st.clone();
        menu_bar_style_to(&mut bar, &c);
        let mut popup = st.clone();
        popup_menu_style_to(&mut popup, &c);
        for (what, st) in [("menu title", &bar), ("menu row", &popup)] {
            let w = &st.visuals.widgets;
            for (state, v) in [
                ("rest", w.inactive),
                ("hovered", w.hovered),
                ("pressed", w.active),
                ("open", w.open),
            ] {
                assert_eq!(v.bg_stroke, Stroke::NONE, "{name}: {what}, {state}");
            }
        }
    }
}

/// A list of `rows` labels in a vertical scroll area 120 points tall, in
/// the `crisp-dark` chrome, drawn frame by frame.
struct List {
    h: HeadlessUi,
    colors: ChromeColors,
    rows: usize,
    /// The scroll area's viewport in the last frame.
    view: Rect,
}

impl List {
    fn new(rows: usize) -> Self {
        Self {
            h: HeadlessUi::new(egui::vec2(400.0, 400.0)),
            colors: chrome_colors(&scheme("crisp-dark").unwrap()),
            rows,
            view: Rect::NOTHING,
        }
    }

    /// Draws `frames` frames, the first with `events`; returns the last
    /// frame's filled rects.
    fn draw(&mut self, frames: usize, mut events: Vec<Event>) -> Vec<RectShape> {
        let (rows, mut view) = (self.rows, Rect::NOTHING);
        let mut out = Drawn::default();
        for _ in 0..frames {
            out = self.h.frame(std::mem::take(&mut events), |ui| {
                let area = ScrollArea::vertical()
                    .max_height(120.0)
                    .auto_shrink([false, true]);
                let shown = area.show(ui, |ui| {
                    for i in 0..rows {
                        ui.label(format!("row {i}"));
                    }
                });
                view = shown.inner_rect;
            });
        }
        self.view = view;
        out.shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                Shape::Rect(r) => Some(r),
                _ => None,
            })
            .collect()
    }

    /// The thumb and the track in `rects`, if drawn.
    fn bar(&self, rects: &[RectShape]) -> (Option<Rect>, Option<Rect>) {
        let find = |fill| rects.iter().find(|r| r.fill == fill).map(|r| r.rect);
        (
            find(self.colors.scroll_thumb),
            find(self.colors.scroll_track),
        )
    }
}

#[test]
fn a_list_that_overflows_shows_its_bar_at_rest() {
    let mut list = List::new(40);
    // No scroll input and no pointer, ever.
    let rects = list.draw(10, Vec::new());
    let (thumb, track) = list.bar(&rects);
    let (Some(thumb), Some(track)) = (thumb, track) else {
        panic!("a thumb and a track are painted at rest: {thumb:?} {track:?}");
    };
    assert!(thumb.width() >= 4.0, "a thumb that shows: {thumb:?}");
    assert!(track.contains_rect(thumb), "{thumb:?} on {track:?}");
    assert!(
        list.view.right() <= track.left(),
        "the rows keep clear of the bar: {:?} {track:?}",
        list.view
    );
}

#[test]
fn the_bar_widens_under_the_pointer() {
    let mut list = List::new(40);
    let rects = list.draw(10, Vec::new());
    let (Some(rest), _) = list.bar(&rects) else {
        panic!("a thumb at rest");
    };
    let over: Pos2 = rest.center();
    let rects = list.draw(30, vec![Event::PointerMoved(over)]);
    let (Some(hovered), _) = list.bar(&rects) else {
        panic!("a thumb under the pointer");
    };
    assert!(
        hovered.width() > rest.width(),
        "wider under the pointer: {rest:?} then {hovered:?}"
    );
}

#[test]
fn a_fitting_list_shows_no_bar() {
    let mut list = List::new(3);
    let rects = list.draw(10, Vec::new());
    assert_eq!(list.bar(&rects), (None, None), "no bar when the rows fit");
}

/// Every bundled scheme, then the synthetic extremes (crisp-dark on each
/// background).
fn schemes_and_extremes() -> Vec<(String, jetty_config::ColorScheme)> {
    let mut all: Vec<_> = SCHEME_NAMES
        .iter()
        .map(|n| ((*n).to_owned(), scheme(n).unwrap()))
        .collect();
    for bg in [
        Rgb(0, 0, 0),
        Rgb(255, 255, 255),
        Rgb(0x80, 0x80, 0x80),
        Rgb(0x99, 0x99, 0x99),
        Rgb(255, 0, 0),
        Rgb(0, 0, 255),
    ] {
        let mut s = scheme("crisp-dark").unwrap();
        s.background = bg;
        all.push((format!("{bg:?}"), s));
    }
    all
}

#[test]
fn a_menu_check_box_s_mark_reads_on_its_box() {
    // egui fills a check box's box with the widgets' `bg_fill` (the scroll
    // thumb's colour in the chrome) and draws its mark in `fg_stroke`.
    for (name, s) in schemes_and_extremes() {
        let c = chrome_colors(&s);
        let mut st = egui::Style::default();
        apply_style_to(&mut st, &c);
        popup_menu_style_to(&mut st, &c);
        check_box_style_to(&mut st, &c);
        let menu = st.visuals.window_fill;
        let w = &st.visuals.widgets;
        for (state, v) in [
            ("rest", w.inactive),
            ("hovered", w.hovered),
            ("pressed", w.active),
        ] {
            let r = contrast32(v.fg_stroke.color, v.bg_fill);
            assert!(
                r >= MIN_CONTRAST,
                "{name}: the mark at {state} reads {r:.2}"
            );
            let d = (super::oklab::lightness(rgb(v.bg_fill)) - super::oklab::lightness(rgb(menu)))
                .abs();
            assert!(
                d >= super::roles::MIN_SURFACE_GAP,
                "{name}: the box at {state} shows on the menu, ΔL {d:.4}"
            );
        }
    }
}

fn rgb(c: Color32) -> Rgb {
    Rgb(c.r(), c.g(), c.b())
}

#[test]
fn a_text_field_takes_the_field_fill_and_edge() {
    let mut h = HeadlessUi::new(egui::vec2(400.0, 200.0));
    let c = chrome_colors(&scheme("crisp-dark").unwrap());
    let mut text = "name".to_owned();
    let mut rects = Vec::new();
    for _ in 0..2 {
        let out = h.frame(Vec::new(), |ui| {
            let _ = text_field(ui, &c, egui::TextEdit::singleline(&mut text));
        });
        rects = out
            .shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                Shape::Rect(r) if r.fill == c.field => Some(r.stroke),
                _ => None,
            })
            .collect();
    }
    assert_eq!(
        rects,
        vec![Stroke::new(EDGE_W, c.field_edge)],
        "the field's frame at rest"
    );
}

#[test]
fn egui_reads_no_colour_of_its_own_for_text() {
    for name in SCHEME_NAMES {
        let c = chrome_colors(&scheme(name).unwrap());
        let mut st = egui::Style::default();
        apply_style_to(&mut st, &c);
        let v = &st.visuals;
        for (what, drawn, field) in [
            ("weak text", v.weak_text_color(), c.dim),
            ("warnings", v.warn_fg_color, c.warn_text),
            ("errors", v.error_fg_color, c.error_text),
            ("links", v.hyperlink_color, c.link_text),
            ("the selection", v.selection.bg_fill, c.highlight),
            ("text on it", v.selection.stroke.color, c.highlight_text),
        ] {
            assert_eq!(drawn, field, "{name}: {what}");
        }
    }
}

#[test]
fn restyling_replaces_every_visual() {
    let [dark, light] =
        ["crisp-dark", "crisp-light"].map(|name| chrome_colors(&scheme(name).unwrap()));
    // One style to start from: two of egui's defaults are never equal (each
    // has a number formatter of its own).
    let mut fresh = egui::Style::default();
    let mut restyled = fresh.clone();
    apply_style_to(&mut restyled, &dark);
    apply_style_to(&mut restyled, &light);
    apply_style_to(&mut fresh, &light);
    assert!(restyled == fresh, "a visual of crisp-dark stayed");

    // The menus' styles, which the context keeps, follow the scheme too.
    let ctx = Context::default();
    let _ = menu_styles(&ctx, &dark);
    let kept = menu_styles(&ctx, &light);
    let built = menu_styles(&Context::default(), &light);
    for (what, kept, built) in [
        ("bar", kept.bar, built.bar),
        ("popup", kept.popup, built.popup),
        ("check", kept.check, built.check),
    ] {
        let styled = |m: StyleModifier| {
            let mut st = fresh.clone();
            m.apply(&mut st);
            st
        };
        assert!(styled(kept) == styled(built), "{what}");
    }
}
