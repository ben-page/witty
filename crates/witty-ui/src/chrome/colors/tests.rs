//! Tests for the chrome colours, with the fixtures they share. `surfaces` holds
//! the fills, edges and pointer states, `tab_ramp` the tab and picker fills,
//! `text` the text roles, `calibration` the mockup values and `pinned` the
//! bundled schemes' colours.

use std::sync::LazyLock;

use super::super::contrast::{MIN_FILL_STEP, contrast, contrast32, outread};
use super::super::oklab::lightness;
use super::super::roles::{MIN_EDGE_GAP, MIN_SURFACE_GAP, QUIET_EDGE_GAP};
use super::inks::egui_visuals;
use super::*;
use crate::scrollbar::TRACK_ALPHA;
use witty_config::{SCHEME_NAMES, scheme};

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

/// crisp-dark on each of the 256 greys, `#000000` to `#ffffff`.
fn greys() -> impl Iterator<Item = (String, ColorScheme)> {
    (0..=255_u8).map(|g| (format!("#{g:02x}{g:02x}{g:02x}"), on(Rgb(g, g, g))))
}

/// crisp-dark on each colour of a coarse RGB grid: every mix of nine values a
/// channel, from 0 to 255 (729 colours).
fn grid() -> impl Iterator<Item = (String, ColorScheme)> {
    const STEPS: [u8; 9] = [0, 32, 64, 96, 128, 160, 192, 224, 255];
    let channel = |r| STEPS.map(|g| STEPS.map(|b| Rgb(r, g, b)));
    STEPS
        .into_iter()
        .flat_map(channel)
        .flatten()
        .map(|c| (format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2), on(c)))
}

/// A named scheme with the chrome colours built from it.
struct Built {
    name: String,
    bg: Color32,
    c: ChromeColors,
}

/// [`all_schemes`], [`greys`] and [`grid`] with their colours, built once for
/// every test that runs over them all.
static EVERY: LazyLock<Vec<Built>> = LazyLock::new(|| {
    let schemes = all_schemes().into_iter().chain(greys()).chain(grid());
    let every: Vec<Built> = schemes
        .map(|(name, s)| Built {
            name,
            bg: color32(s.background),
            c: chrome_colors(&s),
        })
        .collect();
    assert_eq!(every.len(), all_schemes().len() + 256 + 729);
    every
});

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
        ("picker/tab_active", c.picker, c.tab_active),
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
        ("git_panel/field", c.git_panel, c.field),
        ("git_panel/well", c.git_panel, c.well),
        ("git_panel/hover", c.git_panel, c.hover),
        ("git_panel/active", c.git_panel, c.active),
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

/// The terminal's scroll bar track as it shows: `scroll_track` at
/// [`TRACK_ALPHA`] over the terminal's background `bg`, blended as egui
/// blends on its (non-sRGB) framebuffer, the gamma-encoded premultiplied bytes.
fn terminal_track(c: &ChromeColors, bg: Color32) -> Color32 {
    bg.blend(c.scroll_track.gamma_multiply(TRACK_ALPHA))
}

/// Each edge with the fill inside it and the surface outside it, and the
/// terminal's scroll bar with what is under it.
fn edge_pairs(c: &ChromeColors, bg: Color32) -> Vec<(&'static str, Color32, Color32)> {
    vec![
        ("divider/git_panel", c.divider, c.git_panel),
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
        // Split panes' separators and the scratch terminal's edge, the
        // activity panel's edge on the terminal's side, and the separators in
        // menus and dialogs.
        ("divider/terminal", c.divider, bg),
        ("divider/menu_bar", c.divider, c.menu_bar),
        ("divider/menu", c.divider, c.menu),
        ("divider/popup", c.divider, c.popup),
        // The terminal's scroll bar: the thumb over the terminal, and over
        // its track while the pointer is on the bar.
        ("scroll_thumb/terminal", c.scroll_thumb, bg),
        (
            "scroll_thumb/terminal's track",
            c.scroll_thumb,
            terminal_track(c, bg),
        ),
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

/// Each text colour with every fill it is drawn on: `(what, text, fills)`. The
/// text with a hue of its own is in [`ink_matrix`].
fn text_matrix(c: &ChromeColors) -> Vec<(&'static str, Color32, Vec<Color32>)> {
    vec![
        (
            "strong",
            c.strong,
            vec![
                c.menu_bar,
                c.well,
                c.field,
                c.git_panel,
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
                c.git_panel,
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
                // Every other row of the Keyboard Shortcuts dialog.
                c.popup.blend(egui_visuals(c.dark).faint_bg_color),
            ],
        ),
        // A field's placeholder, and all of egui's weak text: hints, notes
        // and a menu row's shortcut, at rest and hovered.
        (
            "dim",
            c.dim,
            vec![
                c.menu_bar,
                c.well,
                c.popup,
                c.menu,
                c.menu_hover,
                c.field,
                c.git_panel,
            ],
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

/// The text with a hue of its own, in [`text_matrix`]'s form.
fn ink_matrix(c: &ChromeColors) -> Vec<(&'static str, Color32, Vec<Color32>)> {
    // A row's or heading's fills, off a card and in one.
    let rows = [
        c.git_panel,
        c.field,
        c.well,
        c.hover,
        c.selection,
        c.card,
        c.card_header,
        c.card_hover,
        c.menu_bar,
    ];
    let s = &c.status_text;
    vec![
        ("needs you", s.needs_you, rows.to_vec()),
        ("failed", s.failed, rows.to_vec()),
        ("done", s.done, rows.to_vec()),
        ("gone quiet", s.gone_quiet, rows.to_vec()),
        ("working", s.working, rows.to_vec()),
        ("new output", s.new_output, rows.to_vec()),
        (
            "warn_text",
            c.warn_text,
            vec![c.well, c.hover, c.selection, c.popup, c.git_panel, c.field],
        ),
        (
            "error_text",
            c.error_text,
            vec![c.well, c.popup, c.field, c.git_panel],
        ),
        (
            "link_text",
            c.link_text,
            vec![c.well, c.popup, c.field, c.git_panel],
        ),
        ("highlight_text", c.highlight_text, vec![c.highlight]),
    ]
}

/// The pairs of `pairs` closer than `least`, each as a line.
fn gap_misses(
    name: &str,
    pairs: Vec<(&'static str, Color32, Color32)>,
    least: f32,
) -> impl Iterator<Item = String> {
    pairs.into_iter().filter_map(move |(what, a, b)| {
        let d = gap(a, b);
        (d < least).then(|| format!("{name}: {what} ΔL {d:.4}"))
    })
}

/// The surfaces of `c` that miss their gap.
fn surface_misses(name: &str, c: &ChromeColors, bg: Color32) -> Vec<String> {
    gap_misses(name, surface_pairs(c, bg), MIN_SURFACE_GAP).collect()
}

/// The edges of `c`, quiet ones included, that miss their gap.
fn edge_misses(name: &str, c: &ChromeColors, bg: Color32) -> Vec<String> {
    gap_misses(name, edge_pairs(c, bg), MIN_EDGE_GAP)
        .chain(gap_misses(name, quiet_edge_pairs(c), QUIET_EDGE_GAP))
        .collect()
}

/// The text of `c` that reads under [`MIN_CONTRAST`] on a fill it is drawn on.
fn text_misses(name: &str, c: &ChromeColors) -> Vec<String> {
    misses_of(name, text_matrix(c))
}

/// The text of `matrix` that reads under [`MIN_CONTRAST`] on one of its fills.
fn misses_of(name: &str, matrix: Vec<(&'static str, Color32, Vec<Color32>)>) -> Vec<String> {
    let mut misses = Vec::new();
    for (what, text, fills) in matrix {
        for fill in fills {
            let r = contrast32(text, fill);
            if r < MIN_CONTRAST {
                misses.push(format!("{name}: {what} on {fill:?} is {r:.2}"));
            }
        }
    }
    misses
}

/// Fails with every line of `misses`, if there is one.
#[track_caller]
fn assert_none(misses: impl IntoIterator<Item = String>) {
    let misses: Vec<String> = misses.into_iter().collect();
    assert!(misses.is_empty(), "{} misses: {misses:#?}", misses.len());
}

mod calibration;
mod pinned;
mod surfaces;
mod tab_ramp;
mod text;
