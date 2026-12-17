//! The tab fills, the workspace picker and the tab edges step in order.

use super::*;

/// Whether the selected tab folded on `s`: the roles were shifted for
/// their text (a mid tone) and it lies under every other tab fill and the
/// bar (see `the_active_tab_is_the_brightest_tab`).
fn active_tab_folds(s: &ColorScheme, c: &ChromeColors) -> bool {
    let lowest = [c.tab, c.tab_hover, c.well]
        .map(l)
        .into_iter()
        .fold(f32::INFINITY, f32::min);
    roles::shifts(s.background) && l(c.tab_active) < lowest
}

#[test]
fn the_picker_is_the_strongest_fill_on_the_bar() {
    // Lighter than the selected tab, and lighter again hovered or open, on
    // dark and light schemes alike: where white leaves no room on a light
    // scheme, the tab fills step down instead. Only where the selected tab
    // folds (a few dark mid tones) may the picker fold too.
    let (mut checked, mut folds, mut misses) = (0, 0, Vec::new());
    for (name, s) in all_schemes().into_iter().chain(greys()) {
        let c = chrome_colors(&s);
        let [active, picker, hover] = [c.tab_active, c.picker, c.picker_hover].map(l);
        let (rest, hot) = (picker - active, hover - picker);
        if rest >= MIN_SURFACE_GAP && hot >= MIN_SURFACE_GAP {
            checked += 1;
        } else if c.dark && active_tab_folds(&s, &c) {
            folds += 1;
        } else {
            misses.push(format!(
                "{name}: picker {rest:+.4} off tab_active, picker_hover {hot:+.4} off picker"
            ));
        }
    }
    assert!(misses.is_empty(), "{} misses: {misses:#?}", misses.len());
    assert!(folds <= MOST_FOLDS, "{folds} folds");
    assert!(checked >= 230, "checked {checked} schemes");
}

/// The most schemes the active tab may fold on: the synthetic blue and the
/// dark mid greys #545454 to #757575 (34), where its text has no room past
/// the hovered tab before the mid-tone shift.
const MOST_FOLDS: usize = 35;

#[test]
fn the_active_tab_is_the_brightest_tab() {
    // A step lighter than a hovered tab, on dark and light schemes alike,
    // where there is room past the hovered tab: under white, and for its
    // text. A mid tone whose text the roles were shifted for may have none:
    // there the step folds, darker than every other tab fill and the bar on
    // both polarities, never between them. Never the terminal's colour on a
    // bundled scheme.
    let (mut checked, mut folds, mut misses) = (0, Vec::new(), Vec::new());
    for (name, s) in all_schemes().into_iter().chain(greys()) {
        let c = chrome_colors(&s);
        let (active, hover) = (l(c.tab_active), l(c.tab_hover));
        let under_white = hover + MIN_SURFACE_GAP < 1.0 - 0.005;
        if !under_white {
            continue;
        }
        let others = [c.tab, c.tab_hover, c.well].map(l);
        let lowest = others.iter().copied().fold(f32::INFINITY, f32::min);
        let highest = others.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        if roles::shifts(s.background) && active < lowest {
            folds.push(name);
            continue;
        }
        checked += 1;
        if active <= highest {
            misses.push(format!(
                "{name}: tab_active {active:.3}, the other tab fills and the bar {others:.3?}"
            ));
        }
    }
    assert!(checked >= 170, "checked {checked} schemes");
    assert!(misses.is_empty(), "{} misses: {misses:#?}", misses.len());
    assert!(
        folds.len() <= MOST_FOLDS,
        "{} folds: {folds:?}",
        folds.len()
    );
    for name in SCHEME_NAMES {
        let s = scheme(name).unwrap();
        let c = chrome_colors(&s);
        assert_ne!(c.tab_active, color32(s.background), "{name}");
    }
}

#[test]
fn the_tab_edges_strengthen_from_rest_to_active() {
    // Toward the text: lighter on a dark scheme, darker on a light one.
    for (name, s) in all_schemes() {
        let c = chrome_colors(&s);
        let side = if c.dark { 1.0 } else { -1.0 };
        let [rest, hover, active] = [c.tab_edge, c.tab_hover_edge, c.tab_active_edge].map(l);
        assert!(
            side * (hover - rest) > 0.0 && side * (active - hover) > 0.0,
            "{name}: {rest:.3} {hover:.3} {active:.3}"
        );
    }
}

#[test]
fn tab_fills_step_away_from_the_well_in_order() {
    // A resting tab, then a hovered one, then the selected one; the picker
    // past a hovered tab.
    for name in SCHEME_NAMES {
        let c = chrome_colors(&scheme(name).unwrap());
        let [rest, hover, active, picker] =
            [c.tab, c.tab_hover, c.tab_active, c.picker].map(|f| contrast32(f, c.well));
        assert!(
            rest < hover && hover < active && hover < picker,
            "{name}: {rest} {hover} {active} {picker}"
        );
    }
}

#[test]
fn mid_tones_keep_their_order() {
    // The tabs, the Overview cards and the dialogs are raised on the bar shade
    // on every background, the mid tones whose roles are shifted for their
    // text included. On black the first greys are too coarse for the bar shade
    // to fit under the dialog (`the_settings_pane_and_the_overview_cards_keep_their_depth`).
    let mut misses = Vec::new();
    for Built { name, bg, c } in EVERY.iter() {
        let [well, tab, tab_hover, card, popup] =
            [c.well, c.tab, c.tab_hover, c.card, c.popup].map(l);
        for (what, kept, by) in [
            ("tab over well", tab > well, tab - well),
            ("tab_hover over tab", tab_hover > tab, tab_hover - tab),
            ("card over well", card > well, card - well),
            (
                "popup over well",
                popup >= well || l(*bg) <= 0.05,
                popup - well,
            ),
        ] {
            if !kept {
                misses.push(format!("{name}: {what} {by:+.4}"));
            }
        }
    }
    assert_none(misses);
}
