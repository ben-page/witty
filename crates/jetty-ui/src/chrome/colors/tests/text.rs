//! Chrome text reads on every fill it is drawn on, and the text roles keep their order.

use super::*;

#[test]
fn chrome_text_is_readable_on_every_fill() {
    let misses = |b: &Built| text_misses(&b.name, &b.c);
    assert_none(EVERY.iter().flat_map(misses));
}

#[test]
fn every_ink_reads_on_its_fills() {
    let misses = |b: &Built| misses_of(&b.name, ink_matrix(&b.c));
    assert_none(EVERY.iter().flat_map(misses));
}

#[test]
fn the_highlight_stands_off_its_surfaces() {
    // The palette and selected text in a dialog, menus, fields and the menu
    // bar's titles.
    let pairs = |c: &ChromeColors| {
        vec![
            ("highlight/popup", c.highlight, c.popup),
            ("highlight/menu", c.highlight, c.menu),
            ("highlight/field", c.highlight, c.field),
            ("highlight/menu_bar", c.highlight, c.menu_bar),
        ]
    };
    assert_none(
        EVERY
            .iter()
            .flat_map(|b| gap_misses(&b.name, pairs(&b.c), MIN_SURFACE_GAP)),
    );
    // egui's own pair already stands off and reads on every bundled scheme.
    for name in SCHEME_NAMES {
        let c = chrome_colors(&scheme(name).unwrap());
        let egui = egui_visuals(c.dark).selection;
        let pair = (c.highlight, c.highlight_text);
        assert_eq!(pair, (egui.bg_fill, egui.stroke.color), "{name}");
    }
}

#[test]
fn an_armed_link_reads_on_the_terminal() {
    let armed = |c: &ChromeColors, bg: Color32| color32(link_colors(c, rgb(bg)).1);
    let misses = |b: &Built| {
        let link = ("armed link", armed(&b.c, b.bg), vec![b.bg]);
        misses_of(&b.name, vec![link])
    };
    assert_none(EVERY.iter().flat_map(misses));
    // egui's colour already reads on every bundled scheme.
    for name in SCHEME_NAMES {
        let s = scheme(name).unwrap();
        let c = chrome_colors(&s);
        let egui = egui_visuals(c.dark).selection.stroke.color;
        assert_eq!(armed(&c, color32(s.background)), egui, "{name}");
    }
}

#[test]
fn tab_and_card_text_is_readable_on_every_scheme() {
    for name in SCHEME_NAMES {
        let c = chrome_colors(&scheme(name).unwrap());
        for fill in [c.tab, c.tab_hover, c.pill, c.pill_hover] {
            assert!(
                contrast32(c.tab_text, fill) >= MIN_CONTRAST,
                "{name} tab_text"
            );
        }
        for fill in [c.tab_active, c.selection, c.card, c.card_header] {
            assert!(contrast32(c.strong, fill) >= MIN_CONTRAST, "{name} strong");
        }
        for fill in [c.selection, c.card, c.card_header] {
            assert!(contrast32(c.text, fill) >= MIN_CONTRAST, "{name} text");
        }
        // The selected tab's secondary text is `text`, moved only where
        // `text` would not read on the selected tab.
        let ratio = contrast32(c.tab_active_text, c.tab_active);
        assert!(ratio >= MIN_CONTRAST, "{name} tab_active_text {ratio:.2}");
        if contrast32(c.text, c.tab_active) >= MIN_CONTRAST {
            assert_eq!(c.tab_active_text, c.text, "{name}");
        }
        for fill in [c.card, c.card_header, c.card_hover, c.selection] {
            let ratio = contrast32(c.card_dim, fill);
            assert!(ratio >= MIN_CONTRAST, "{name} card_dim {ratio:.2}");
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
fn chrome_text_is_readable_on_every_grey_background() {
    // The text matrix of `chrome_text_is_readable_on_every_fill`, for each of
    // the 256 greys from #000000 to #ffffff.
    for g in 0..=255_u8 {
        let c = chrome_colors(&on(Rgb(g, g, g)));
        let name = format!("#{g:02x}{g:02x}{g:02x}");
        // Each state steps the same way from the fill it changes.
        let same_way = |w: &[Color32]| {
            let up = w.windows(2).all(|p| l(p[1]) >= l(p[0]));
            let down = w.windows(2).all(|p| l(p[1]) <= l(p[0]));
            up || down
        };
        for steps in [
            &[c.menu_bar, c.hover, c.active][..],
            &[c.popup, c.popup_hover],
            &[c.button, c.button_hover],
            &[c.menu, c.menu_hover],
        ] {
            assert!(same_way(steps), "{name}: states out of order {steps:?}");
        }
        assert_none(text_misses(&name, &c));
    }
}

#[test]
fn the_text_roles_read_in_order_on_every_scheme() {
    // `card_dim` is guarded on `selection`, where `text` already sits at MIN_CONTRAST, so it
    // reads level with `text` in a card: card_dim/text measures 0.994 to 1.000 on crisp-dark,
    // crisp-light, jetty-dark and gruvbox-dark. 2% keeps them while failing a card_dim that
    // reads clearly stronger than the text beside it.
    const CARD_DIM_SLACK: f32 = 1.02;
    for name in SCHEME_NAMES {
        let c = chrome_colors(&scheme(name).unwrap());
        for fill in [c.menu_bar, c.well, c.popup, c.menu] {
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
        for fill in [c.card, c.card_header, c.card_hover, c.selection] {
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
fn the_guard_lifts_a_dim_colour_that_is_the_background() {
    let s = scheme("solarized-dark").unwrap();
    let c = chrome_colors(&s);
    assert!(contrast32(color32(s.palette[8]), c.menu_bar) < MIN_CONTRAST);
    assert_ne!(c.dim, color32(s.palette[8]));
}

#[test]
fn the_text_roles_are_pinned_on_four_schemes() {
    // (dim, text, strong, card_dim). crisp-dark, jetty-dark and gruvbox-dark guard their bright
    // black up to the raised menu bar; crisp-light's bright black outreads its text, so its dim
    // is the text moved toward the background, as far as the bar shade and the card header
    // allow. gruvbox-dark's strong is its foreground lightened to read on the hovered picker.
    let hex = |c: Color32| format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b());
    for (name, roles) in [
        ("crisp-dark", ["#91939b", "#aaabab", "#dadada", "#9fa0a8"]),
        ("crisp-light", ["#565759", "#515254", "#1c1e22", "#646566"]),
        ("jetty-dark", ["#8e8e8e", "#a8a8a8", "#d8d8d8", "#9c9c9c"]),
        ("gruvbox-dark", ["#aba094", "#c6bda4", "#eddeb8", "#bab1a7"]),
    ] {
        let c = chrome_colors(&scheme(name).unwrap());
        let got = [c.dim, c.text, c.strong, c.card_dim].map(hex);
        assert_eq!(got, roles, "{name}");
    }
}

#[test]
fn the_guard_leaves_a_readable_dim_colour_alone() {
    // crisp-dark's bright black reads on the fills of a black terminal.
    let s = on(Rgb(0, 0, 0));
    assert_eq!(chrome_colors(&s).dim, color32(s.palette[8]));
}
