use super::super::oklab::lightness;
use super::super::roles::{MIN_EDGE_GAP, MIN_SURFACE_GAP, QUIET_EDGE_GAP};
use super::*;
use jetty_config::{SCHEME_NAMES, scheme};

/// The synthetic backgrounds every role property also holds on: the ends of
/// the range, two mid greys and two saturated hues.
const EXTREMES: [(&str, Rgb); 6] = [
    ("black", Rgb(0, 0, 0)),
    ("white", Rgb(255, 255, 255)),
    ("#808080", Rgb(0x80, 0x80, 0x80)),
    ("#999999", Rgb(0x99, 0x99, 0x99)),
    ("red", Rgb(255, 0, 0)),
    ("blue", Rgb(0, 0, 255)),
];

/// crisp-dark with its background replaced by `bg`.
fn on(bg: Rgb) -> ColorScheme {
    let mut s = scheme("crisp-dark").unwrap();
    s.background = bg;
    s
}

/// Every bundled scheme, then every synthetic extreme.
fn all_schemes() -> Vec<(String, ColorScheme)> {
    let bundled = SCHEME_NAMES
        .iter()
        .map(|n| ((*n).to_owned(), scheme(n).unwrap()));
    let extremes = EXTREMES.iter().map(|&(n, bg)| (n.to_owned(), on(bg)));
    bundled.chain(extremes).collect()
}

fn l(c: Color32) -> f32 {
    lightness(Rgb(c.r(), c.g(), c.b()))
}

fn gap(a: Color32, b: Color32) -> f32 {
    (l(a) - l(b)).abs()
}

/// The surfaces that touch, each pair `(what, a, b)`.
fn surface_pairs(c: &ChromeColors, bg: Color32) -> Vec<(&'static str, Color32, Color32)> {
    vec![
        ("menu_bar/terminal", c.menu_bar, bg),
        // Also the Overview's live preview (the terminal's background) on
        // its sheet (the well).
        ("well/terminal", c.well, bg),
        ("menu_bar/well", c.menu_bar, c.well),
        ("tab/well", c.tab, c.well),
        ("tab_hover/tab", c.tab_hover, c.tab),
        ("tab_active/tab_hover", c.tab_active, c.tab_hover),
        ("tab_active/tab", c.tab_active, c.tab),
        ("tab_active/well", c.tab_active, c.well),
        // The workspace picker on the tab bar, beside a resting tab.
        ("picker/well", c.picker, c.well),
        ("picker/tab", c.picker, c.tab),
        // The picker hovered or open, on the bar beside the tabs.
        ("picker_hover/well", c.picker_hover, c.well),
        ("picker_hover/tab", c.picker_hover, c.tab),
        ("picker_hover/tab_hover", c.picker_hover, c.tab_hover),
        // A selected header or row in a card, over the card's body and its
        // header strip.
        ("selection/card", c.selection, c.card),
        ("selection/card_header", c.selection, c.card_header),
        // A hovered row in a card, on the card's body, and apart from a
        // selected row's fill.
        ("card_hover/card", c.card_hover, c.card),
        ("card_hover/card_header", c.card_hover, c.card_header),
        // The activity panel's "N commands" pill on the panel.
        ("pill/menu_bar", c.pill, c.menu_bar),
        ("button/popup", c.button, c.popup),
        // A framed button can sit on the bar.
        ("button/well", c.button, c.well),
        ("field/well", c.field, c.well),
        ("card/well", c.card, c.well),
        ("popup/terminal", c.popup, bg),
        // The settings pane in its dialog; a dialog over the Overview sheet.
        ("well/popup", c.well, c.popup),
        // A field in a dialog: the name dialog's, the settings search.
        ("field/popup", c.field, c.popup),
        // A hovered Overview row off a card, on the sheet.
        ("hover/well", c.hover, c.well),
        ("scroll_thumb/scroll_track", c.scroll_thumb, c.scroll_track),
        // A scroll bar's track on the settings pane and the Overview sheet,
        // a dialog, the activity panel, a menu's list and an output's box.
        ("scroll_track/well", c.scroll_track, c.well),
        ("scroll_track/popup", c.scroll_track, c.popup),
        ("scroll_track/menu_bar", c.scroll_track, c.menu_bar),
        ("scroll_track/menu", c.scroll_track, c.menu),
        ("scroll_track/field", c.scroll_track, c.field),
        // The accent on a dialog (a primary button), the well (a switch
        // that is on) and a field (the selected segment).
        ("accent/popup", c.accent, c.popup),
        ("accent/well", c.accent, c.well),
        ("accent/field", c.accent, c.field),
        // The Overview sheet against the window dimmed behind it: the
        // terminal, the tab bar, and the menu bar and activity panel
        // (`menu_bar`) under the scrim.
        ("well/scrimmed terminal", c.well, scrimmed(c, bg)),
        ("well/scrimmed well", c.well, scrimmed(c, c.well)),
        ("well/scrimmed menu_bar", c.well, scrimmed(c, c.menu_bar)),
    ]
}

/// `under` beneath `c`'s scrim (premultiplied black), blended as egui blends
/// on its (non-sRGB) framebuffer, per gamma-encoded channel.
fn scrimmed(c: &ChromeColors, under: Color32) -> Color32 {
    let keep = f32::from(255 - c.scrim.a()) / 255.0;
    // A byte scaled by at most 1, so the cast cannot truncate.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let ch = |v: u8| (f32::from(v) * keep).round() as u8;
    Color32::from_rgb(ch(under.r()), ch(under.g()), ch(under.b()))
}

/// Each edge with the fill inside it and the surface outside it.
fn edge_pairs(c: &ChromeColors, bg: Color32) -> Vec<(&'static str, Color32, Color32)> {
    vec![
        ("tab_edge/well", c.tab_edge, c.well),
        ("tab_hover_edge/well", c.tab_hover_edge, c.well),
        ("tab_active_edge/well", c.tab_active_edge, c.well),
        ("picker_edge/picker", c.picker_edge, c.picker),
        ("picker_edge/picker_hover", c.picker_edge, c.picker_hover),
        ("picker_edge/well", c.picker_edge, c.well),
        ("button_edge/button", c.button_edge, c.button),
        ("button_edge/popup", c.button_edge, c.popup),
        ("button_edge/menu_bar", c.button_edge, c.menu_bar),
        ("button_edge/button_hover", c.button_edge, c.button_hover),
        // A pressed framed button, an open drop-down.
        ("button_edge/active", c.button_edge, c.active),
        ("button_edge/well", c.button_edge, c.well),
        ("field_edge/field", c.field_edge, c.field),
        ("field_edge/well", c.field_edge, c.well),
        ("field_edge/popup", c.field_edge, c.popup),
        ("card_edge/card", c.card_edge, c.card),
        ("card_edge/card_header", c.card_edge, c.card_header),
        ("card_edge/well", c.card_edge, c.well),
        // A selected workspace header's border, over its fill.
        ("card_edge/selection", c.card_edge, c.selection),
        ("preview_edge/terminal", c.preview_edge, bg),
        ("preview_edge/well", c.preview_edge, c.well),
    ]
}

/// The quiet edges, each with the fill inside it: a tab's border sits close
/// to its own fill (it keeps the full gap from the bar, in [`edge_pairs`]),
/// and each tab state's border a step past the one before.
fn quiet_edge_pairs(c: &ChromeColors) -> Vec<(&'static str, Color32, Color32)> {
    vec![
        ("tab_edge/tab", c.tab_edge, c.tab),
        ("tab_hover_edge/tab_hover", c.tab_hover_edge, c.tab_hover),
        ("tab_hover_edge/tab_edge", c.tab_hover_edge, c.tab_edge),
        (
            "tab_active_edge/tab_active",
            c.tab_active_edge,
            c.tab_active,
        ),
        (
            "tab_active_edge/tab_hover_edge",
            c.tab_active_edge,
            c.tab_hover_edge,
        ),
    ]
}

/// Each text colour with every fill it is drawn on: `(what, text, fills)`.
fn text_matrix(c: &ChromeColors) -> Vec<(&'static str, Color32, Vec<Color32>)> {
    vec![
        (
            "strong",
            c.strong,
            vec![
                c.menu_bar,
                c.well,
                c.field,
                c.tab,
                // The selected tab.
                c.tab_active,
                // The workspace picker's name and arrow.
                c.picker,
                c.picker_hover,
                // A selected Overview header or row off a card.
                c.selection,
                c.pill,
                c.pill_hover,
                c.popup,
                c.hover,
                c.active,
                c.popup_hover,
                c.button,
                c.button_hover,
                c.card,
                c.card_header,
                // A hovered row in a card.
                c.card_hover,
                c.menu,
                c.menu_hover,
                c.hint_lit,
                // The × glyph under the pointer.
                c.close_hover,
            ],
        ),
        (
            "text",
            c.text,
            vec![
                c.menu_bar,
                c.well,
                c.field,
                c.tab,
                // The × glyph at rest on a hovered tab and on a dragged
                // tab's floating copy.
                c.tab_hover,
                // A selected Overview header or row off a card.
                c.selection,
                c.pill,
                c.pill_hover,
                c.hover,
                c.popup,
                c.active,
                c.popup_hover,
                c.button,
                c.button_hover,
                c.card,
                c.card_header,
                // A hovered row in a card.
                c.card_hover,
                c.menu,
                c.menu_hover,
                c.pill_on,
            ],
        ),
        // A field's placeholder: the Overview's search box.
        (
            "dim",
            c.dim,
            vec![c.menu_bar, c.well, c.popup, c.menu, c.field],
        ),
        // A tab's title, and the activity panel's "N commands" pill.
        (
            "tab_text",
            c.tab_text,
            vec![c.tab, c.tab_hover, c.pill, c.pill_hover],
        ),
        // The selected tab's branch label and ×.
        ("tab_active_text", c.tab_active_text, vec![c.tab_active]),
        // A card's rows at rest, hovered and selected, and a selected header.
        (
            "card_dim",
            c.card_dim,
            vec![c.card, c.card_header, c.card_hover, c.selection],
        ),
        ("accent_text", c.accent_text, vec![c.accent]),
        ("scope_text", c.scope_text, vec![c.scope_fill]),
    ]
}

fn assert_surfaces_keep_their_gap(name: &str, c: &ChromeColors, bg: Color32) {
    for (what, a, b) in surface_pairs(c, bg) {
        let d = gap(a, b);
        assert!(d >= MIN_SURFACE_GAP, "{name}: {what} ΔL {d:.4}");
    }
}

fn assert_edges_stand_off(name: &str, c: &ChromeColors, bg: Color32) {
    for (what, a, b) in edge_pairs(c, bg) {
        let d = gap(a, b);
        assert!(d >= MIN_EDGE_GAP, "{name}: {what} ΔL {d:.4}");
    }
}

fn assert_quiet_edges_stand_off(name: &str, c: &ChromeColors) {
    for (what, a, b) in quiet_edge_pairs(c) {
        let d = gap(a, b);
        assert!(d >= QUIET_EDGE_GAP, "{name}: {what} ΔL {d:.4}");
    }
}

fn assert_text_reads(name: &str, c: &ChromeColors) {
    for (what, text, fills) in text_matrix(c) {
        for fill in fills {
            let r = contrast32(text, fill);
            assert!(r >= MIN_CONTRAST, "{name}: {what} on {fill:?} is {r:.2}");
        }
    }
}

#[test]
fn adjacent_surfaces_keep_their_gap() {
    for (name, s) in all_schemes() {
        let c = chrome_colors(&s);
        assert_surfaces_keep_their_gap(&name, &c, color32(s.background));
    }
}

#[test]
fn edges_stand_off_both_sides() {
    for (name, s) in all_schemes() {
        let c = chrome_colors(&s);
        assert_edges_stand_off(&name, &c, color32(s.background));
        assert_quiet_edges_stand_off(&name, &c);
    }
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

/// Whether the selected tab folded on `s`: the roles were shifted for
/// their text (a mid tone) and it lies under every other tab fill and the
/// bar (see `the_active_tab_is_the_brightest_tab`).
fn active_tab_folds(s: &ColorScheme, c: &ChromeColors) -> bool {
    let lowest = [c.tab, c.tab_hover, c.well]
        .map(l)
        .into_iter()
        .fold(f32::INFINITY, f32::min);
    roles::roles(s.background).shifted && l(c.tab_active) < lowest
}

#[test]
fn the_picker_is_the_strongest_fill_on_the_bar() {
    // Lighter than the selected tab, and lighter again hovered or open, on
    // dark and light schemes alike: where white leaves no room on a light
    // scheme, the tab fills step down instead. Only where the selected tab
    // folds (a few dark mid tones) may the picker fold too.
    let greys = (0..=255_u8).map(|g| (format!("#{g:02x}{g:02x}{g:02x}"), on(Rgb(g, g, g))));
    let (mut checked, mut folds, mut misses) = (0, 0, Vec::new());
    for (name, s) in all_schemes().into_iter().chain(greys) {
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
    let greys = (0..=255_u8).map(|g| (format!("#{g:02x}{g:02x}{g:02x}"), on(Rgb(g, g, g))));
    let (mut checked, mut folds, mut misses) = (0, Vec::new(), Vec::new());
    for (name, s) in all_schemes().into_iter().chain(greys) {
        let c = chrome_colors(&s);
        let (active, hover) = (l(c.tab_active), l(c.tab_hover));
        let under_white = hover + MIN_SURFACE_GAP < 1.0 - 0.005;
        if !under_white {
            continue;
        }
        let others = [c.tab, c.tab_hover, c.well].map(l);
        let lowest = others.iter().copied().fold(f32::INFINITY, f32::min);
        let highest = others.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        if roles::roles(s.background).shifted && active < lowest {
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
fn the_overview_selection_keeps_its_colour() {
    // The Overview's selected header and rows: a step past the pill's
    // hover on the unpainted recess, which the bar shade does not move.
    for (name, want) in [("crisp-dark", "#37383a"), ("crisp-light", "#ffffff")] {
        let c = chrome_colors(&scheme(name).unwrap());
        assert_eq!(c.selection, Color32::from_hex(want).unwrap(), "{name}");
    }
}

#[test]
fn the_activity_pill_keeps_its_colour() {
    // A resting and a hovered tab's fills before the tab bar's retune: the
    // "N commands" pill keeps them, but for crisp-light's, a byte lighter
    // (#e4e4e3 and #ececeb before) to keep its gap from the panel.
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
    let greys = (0..=255_u8).map(|g| (format!("#{g:02x}{g:02x}{g:02x}"), on(Rgb(g, g, g))));
    let (mut checked, mut misses) = (0, Vec::new());
    for (name, s) in all_schemes().into_iter().chain(greys) {
        let c = chrome_colors(&s);
        for (what, state, rest) in [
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
        ] {
            let d = gap(state, rest);
            if d < MIN_SURFACE_GAP {
                misses.push(format!("{name}: {what} ΔL {d:.4}"));
            }
        }
        checked += 1;
    }
    assert!(checked >= 268, "checked {checked} schemes");
    assert!(misses.is_empty(), "{} misses: {misses:#?}", misses.len());
}

#[test]
fn chrome_text_is_readable_on_every_fill() {
    for (name, s) in all_schemes() {
        assert_text_reads(&name, &chrome_colors(&s));
    }
}

#[test]
fn roles_hold_on_synthetic_extremes() {
    for (name, bg) in EXTREMES {
        let s = on(bg);
        let c = chrome_colors(&s);
        assert_eq!(c, chrome_colors(&s), "{name}: not deterministic");
        let bg = color32(bg);
        assert_surfaces_keep_their_gap(name, &c, bg);
        assert_edges_stand_off(name, &c, bg);
        assert_quiet_edges_stand_off(name, &c);
        assert_text_reads(name, &c);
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

/// The approved mockups' ΔL from the terminal background (spec "Roles and
/// calibration", and the tab bar feedback design's Goal 1 for the bar shade,
/// the menu bar, the tabs, the workspace picker and the dialog fill):
/// `(role, colour, dark, light)`. On white the tab fills step down from
/// white, so the picker stays the lightest fill on the bar with its hover
/// at white.
type Calibration = (&'static str, fn(&ChromeColors) -> Color32, f32, f32);

const CALIBRATION: [Calibration; 20] = [
    ("menu bar", |c| c.menu_bar, 0.080, -0.030),
    ("tab bar", |c| c.well, 0.045, -0.100),
    // On white the tab ramp's fills sit a step apart under white.
    ("tab at rest", |c| c.tab, 0.070, -0.080),
    ("tab edge", |c| c.tab_edge, 0.090, -0.150),
    // The active tab a 0.075 step past a hovered one (+0.135 off the bar);
    // on white two steps under white. Its edge is quiet against it.
    ("active tab", |c| c.tab_active, 0.180, -0.040),
    ("active tab edge", |c| c.tab_active_edge, 0.200, -0.220),
    // Past the active tab; on white a step under white.
    ("workspace picker", |c| c.picker, 0.200, -0.020),
    ("workspace picker edge", |c| c.picker_edge, 0.290, -0.220),
    ("× hover", |c| c.close_hover, 0.224, -0.124),
    ("dialog fill", |c| c.popup, 0.080, -0.039),
    ("settings pane", |c| c.well, 0.045, -0.100),
    ("Overview sheet", |c| c.well, 0.045, -0.100),
    // Raised a step on the bar shade (the design's "cards stay raised on the
    // sheet"), still under the selection.
    ("Overview card", |c| c.card, 0.065, 0.000),
    ("card header", |c| c.card_header, 0.085, -0.020),
    ("field", |c| c.field, 0.000, 0.000),
    ("field edge", |c| c.field_edge, 0.165, -0.186),
    ("framed button", |c| c.button, 0.094, 0.000),
    ("button edge", |c| c.button_edge, 0.187, -0.195),
    // Past the bar shade toward the text on a light scheme (it keeps its gap there).
    ("scroll track", |c| c.scroll_track, 0.069, -0.120),
    ("scroll thumb", |c| c.scroll_thumb, 0.255, -0.265),
];

/// How far a role may land from its mockup value.
const CALIBRATION_TOLERANCE: f32 = 0.025;

#[test]
fn calibration_matches_the_mockups() {
    let mut night = scheme("crisp-dark").unwrap();
    night.background = Rgb(0x1d, 0x1f, 0x21);
    night.foreground = Rgb(0xc5, 0xc8, 0xc6);
    let mut day = scheme("crisp-light").unwrap();
    day.background = Rgb(0xff, 0xff, 0xff);
    day.foreground = Rgb(0x4d, 0x4d, 0x4c);
    let mut misses = Vec::new();
    for (s, dark) in [(night, true), (day, false)] {
        let c = chrome_colors(&s);
        assert_eq!(c.dark, dark);
        let lb = lightness(s.background);
        for (what, role, d, li) in CALIBRATION {
            let want = if dark { d } else { li };
            let got = l(role(&c)) - lb;
            if (got - want).abs() > CALIBRATION_TOLERANCE {
                misses.push(format!("{what} ({dark}): {got:+.3}, want {want:+.3}"));
            }
        }
    }
    assert!(misses.is_empty(), "{misses:#?}");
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
fn a_hovered_menu_row_stands_out_like_a_hovered_title() {
    for name in SCHEME_NAMES {
        let c = chrome_colors(&scheme(name).unwrap());
        let row = contrast32(c.menu_hover, c.menu);
        let title = contrast32(c.hover, c.menu_bar);
        assert!(row >= title, "{name}: row {row:.3} < title {title:.3}");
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
        assert_text_reads(&name, &c);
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
