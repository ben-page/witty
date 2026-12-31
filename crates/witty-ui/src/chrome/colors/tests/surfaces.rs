//! Fills, edges and pointer states keep their gaps and sides, on every scheme.

use super::*;

#[test]
fn git_panels_sit_between_the_terminal_and_tab_bar_on_bundled_schemes() {
    for name in SCHEME_NAMES {
        let scheme = scheme(name).unwrap();
        let c = chrome_colors(&scheme);
        let direction = if c.dark { 1.0 } else { -1.0 };
        let step = direction * (l(c.git_panel) - l(color32(scheme.background)));
        let bar = direction * (l(c.well) - l(c.git_panel));
        assert!(
            step >= MIN_SURFACE_GAP && bar >= MIN_SURFACE_GAP,
            "{name}: {step} {bar}"
        );
    }
}

#[test]
fn adjacent_surfaces_keep_their_gap() {
    let misses = |b: &Built| surface_misses(&b.name, &b.c, b.bg);
    assert_none(EVERY.iter().flat_map(misses));
}

#[test]
fn edges_stand_off_both_sides() {
    let misses = |b: &Built| edge_misses(&b.name, &b.c, b.bg);
    assert_none(EVERY.iter().flat_map(misses));
}

#[test]
fn the_bar_shade_follows_the_polarity() {
    // Lighter than the terminal on a dark scheme, darker on a light one, where
    // the step has room under white or over black. (On a mid grey the text's
    // lift moves every fill one way, so the shade's side is not held there.)
    let mut checked = 0;
    for (name, s) in all_schemes() {
        let c = chrome_colors(&s);
        let (lb, lw) = (lightness(s.background), l(c.well));
        if c.dark && lb < 0.9 {
            assert!(lw > lb + MIN_SURFACE_GAP, "{name}: well {lw:.3} on {lb:.3}");
        } else if !c.dark && lb > 0.15 {
            assert!(lw < lb - MIN_SURFACE_GAP, "{name}: well {lw:.3} on {lb:.3}");
        } else {
            continue;
        }
        checked += 1;
    }
    assert!(checked >= 12, "checked {checked} schemes");
}

#[test]
fn the_settings_pane_and_the_overview_cards_keep_their_depth() {
    // The settings pane (the bar shade) is a recess in its dialog, and an
    // Overview card is raised on its sheet (the bar shade), on every scheme.
    // On black the first greys are too coarse (#010101 is already L 0.067)
    // for the pane to fit between the terminal and the dialog: it takes the
    // next grey up, still clear of the dialog.
    for (name, s) in all_schemes() {
        let c = chrome_colors(&s);
        let (pane, dialog, card) = (l(c.well), l(c.popup), l(c.card));
        if lightness(s.background) > 0.05 {
            assert!(dialog > pane, "{name}: dialog {dialog:.3}, pane {pane:.3}");
        }
        assert!(card > pane, "{name}: card {card:.3}, sheet {pane:.3}");
    }
}

#[test]
fn the_overview_selection_keeps_its_colour() {
    // The Overview's selected header and rows: a step past the pill's
    // hover on the unpainted recess, so the bar shade never moves it;
    // pinned on two schemes.
    for (name, want) in [("crisp-dark", "#37383a"), ("crisp-light", "#ffffff")] {
        let c = chrome_colors(&scheme(name).unwrap());
        assert_eq!(c.selection, Color32::from_hex(want).unwrap(), "{name}");
    }
}

#[test]
fn the_activity_pill_keeps_its_colour() {
    // The "N commands" pill at rest and hovered: steps from the unpainted
    // recess, so the bar shade never moves them, and apart from the panel
    // (`menu_bar`); pinned on two schemes.
    for (name, rest, hover) in [
        ("crisp-dark", "#1f1f21", "#252527"),
        ("crisp-light", "#e5e5e4", "#ededec"),
    ] {
        let c = chrome_colors(&scheme(name).unwrap());
        assert_eq!(c.pill, Color32::from_hex(rest).unwrap(), "{name}");
        assert_eq!(c.pill_hover, Color32::from_hex(hover).unwrap(), "{name}");
    }
}

#[test]
fn raised_is_lighter_where_there_is_room() {
    // Room for the menu bar's raise (about 0.07) under 0.95, away from black. The bar shade
    // follows the polarity instead (`the_bar_shade_follows_the_polarity`).
    const RAISE_ROOM: f32 = 0.06;
    const RECESS_ROOM: f32 = 0.03;
    let mut checked = 0;
    for (name, s) in all_schemes() {
        let c = chrome_colors(&s);
        let bg = color32(s.background);
        let lb = l(bg);
        if lb + RAISE_ROOM > 0.95 || lb - RECESS_ROOM < 0.05 {
            continue;
        }
        checked += 1;
        assert!(l(c.menu_bar) > lb, "{name}: menu_bar is not raised");
        assert!(l(c.popup) > lb, "{name}: popup is not raised");
    }
    assert!(checked >= 8, "checked {checked} schemes");
}

#[test]
fn the_card_header_steps_toward_the_text_from_the_card() {
    // As in the mockups: lighter than the card on a dark scheme, darker on a light one,
    // wherever the card leaves room that way.
    let mut checked = 0;
    for (name, s) in all_schemes() {
        let c = chrome_colors(&s);
        let (card, header) = (l(c.card), l(c.card_header));
        if c.dark && card < 0.95 {
            assert!(
                header > card,
                "{name}: header {header:.3} not above card {card:.3}"
            );
        } else if !c.dark && card > 0.05 {
            assert!(
                header < card,
                "{name}: header {header:.3} not below card {card:.3}"
            );
        } else {
            continue;
        }
        checked += 1;
    }
    assert!(checked >= 12, "checked {checked} schemes");
}

#[test]
fn pointer_states_keep_their_gap_from_the_rest_fill() {
    let misses = |Built { name, c, .. }: &Built| {
        let states = vec![
            ("hover/menu_bar", c.hover, c.menu_bar),
            // A hovered Overview row off a card, on the sheet.
            ("hover/well", c.hover, c.well),
            ("active/hover", c.active, c.hover),
            ("popup_hover/popup", c.popup_hover, c.popup),
            ("button_hover/button", c.button_hover, c.button),
            ("menu_hover/menu", c.menu_hover, c.menu),
            ("picker_hover/picker", c.picker_hover, c.picker),
            ("pill_hover/pill", c.pill_hover, c.pill),
            ("card_hover/card", c.card_hover, c.card),
        ];
        gap_misses(name, states, MIN_SURFACE_GAP).collect::<Vec<_>>()
    };
    assert_none(EVERY.iter().flat_map(misses));
}

#[test]
fn roles_hold_on_synthetic_extremes() {
    for (name, bg) in EXTREMES {
        let s = on(bg);
        let c = chrome_colors(&s);
        assert_eq!(c, chrome_colors(&s), "{name}: not deterministic");
        let bg = color32(bg);
        assert_none(surface_misses(name, &c, bg));
        assert_none(edge_misses(name, &c, bg));
        assert_none(text_misses(name, &c));
    }
}

#[test]
fn the_accent_reads_when_the_blues_are_the_background() {
    for (name, mut s) in all_schemes() {
        s.palette[4] = s.background;
        s.palette[12] = s.background;
        let c = chrome_colors(&s);
        let d = gap(c.accent, c.popup);
        assert!(d >= MIN_SURFACE_GAP, "{name}: accent/popup ΔL {d:.4}");
        let r = contrast32(c.accent_text, c.accent);
        assert!(r >= MIN_CONTRAST, "{name}: accent_text is {r:.2}");
    }
}

#[test]
fn the_accent_is_the_schemes_blue_where_it_reads() {
    // crisp-dark's blue already carries black text at 4.5 and stands off the dialog fill.
    let s = scheme("crisp-dark").unwrap();
    let c = chrome_colors(&s);
    assert_eq!(c.accent, color32(s.palette[4]));
    assert_eq!(c.accent_text, Color32::BLACK);
}

#[test]
fn chrome_follows_an_overridden_background() {
    let s = on(Rgb(0, 0, 0));
    let c = chrome_colors(&s);
    assert_ne!(c, chrome_colors(&scheme("crisp-dark").unwrap()));
    let d = l(c.menu_bar) - lightness(Rgb(0, 0, 0));
    assert!(
        (MIN_SURFACE_GAP..0.1).contains(&d),
        "menu_bar sits {d:.4} off black"
    );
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
            contrast32(c.menu, c.text) >= contrast32(c.menu_bar, c.text),
            "{name}"
        );
        assert_ne!(c.menu_hover, c.menu, "{name}");
        // Further from the text is darker on a dark scheme, lighter on a light one.
        if c.dark {
            assert!(l(c.menu) <= l(c.menu_bar), "{name}: the menu is not darker");
        } else {
            assert!(
                l(c.menu) >= l(c.menu_bar),
                "{name}: the menu is not lighter"
            );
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
            ("hint_edge on menu_bar", c.hint_edge, c.menu_bar),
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
fn a_hovered_menu_row_and_title_stand_out() {
    for name in SCHEME_NAMES {
        let c = chrome_colors(&scheme(name).unwrap());
        for (what, a, b) in [
            ("row", c.menu_hover, c.menu),
            ("title", c.hover, c.menu_bar),
        ] {
            let r = contrast32(a, b);
            assert!(r >= MIN_FILL_STEP, "{name}: {what} {r:.3}");
        }
    }
}
