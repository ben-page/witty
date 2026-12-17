//! The colours with a hue of their own, which sit off the role table: the
//! scope pill's fill and text, the hint badges' and pill's fills, status words,
//! warnings, errors and links, and the highlighted row's fill and text. Each
//! starts from a fixed colour; as text it is guarded on every fill it is drawn
//! on.

use egui::Visuals;
use witty_config::Rgb;

use super::super::contrast::{MIN_CONTRAST, color32, contrast, ensure_contrast, mix, rgb};
use super::super::oklab::to_oklab;
use super::super::roles::{MIN_SURFACE_GAP, fitted, stands_off};
use crate::status::StatusInks;

/// Error text on a dark chrome.
const ERROR_ON_DARK: Rgb = Rgb(0xf0, 0x6b, 0x6b);
/// Error text on a light chrome: darker, so it reads.
const ERROR_ON_LIGHT: Rgb = Rgb(0xb0, 0x1e, 0x1e);
/// How far the highlight moves in `OKLab` lightness at each try.
const HIGHLIGHT_STEP: f32 = 0.005;

/// egui's own visuals for a chrome that is `dark` or light: where the colours
/// egui gives a hue start from.
pub(super) fn egui_visuals(dark: bool) -> Visuals {
    if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    }
}

/// How far the scope pill's fill moves from the well toward its amber, in
/// percent, at most.
const SCOPE_TINT: u8 = 16;

/// The scope pill's fill and text on `well`: the fill moved from `well`
/// toward `amber` by [`SCOPE_TINT`] percent, or less where white (`dark`
/// chrome) or black text would not read on it (on a mid grey well, a step
/// toward a bright amber would leave no room); the text `amber` guarded on
/// the fill by [`ensure_contrast`].
pub(super) fn scope_colors(well: Rgb, amber: Rgb, dark: bool) -> (Rgb, Rgb) {
    let extreme = if dark {
        Rgb(255, 255, 255)
    } else {
        Rgb(0, 0, 0)
    };
    let fill = (0..=SCOPE_TINT)
        .rev()
        .map(|k| mix(well, amber, f32::from(k) / 100.0))
        .find(|&f| contrast(extreme, f) >= MIN_CONTRAST)
        .unwrap_or(well);
    (fill, ensure_contrast(amber, &[fill], MIN_CONTRAST, dark))
}

/// The hint badges' and pill's fills on `bar`: `(hint_lit, hint_lit_edge, pill_on)`.
/// The lit border steps from `bar` toward the accent egui's visuals give selected text, the one
/// [`armed_link`] starts from; the lit and pill fills toward the saturated blue egui fills a selection
/// with, after a step toward the text so the fill reads lit, not dark: the pale accent would mostly lighten.
pub(super) fn hint_fills(bar: Rgb, fg: Rgb, dark: bool) -> (Rgb, Rgb, Rgb) {
    let sel = egui_visuals(dark).selection;
    let (accent, tint) = (rgb(sel.stroke.color), rgb(sel.bg_fill));
    (
        mix(mix(bar, fg, 0.10), tint, 0.14),
        mix(bar, accent, 0.62),
        mix(mix(bar, fg, 0.08), tint, 0.10),
    )
}

/// The status words' colours: each marker's, guarded on `rows`, the fills an
/// Overview row or heading is drawn on.
pub(super) fn status_text(rows: &[Rgb], dark: bool) -> StatusInks {
    StatusInks::from_markers(|c| color32(ensure_contrast(rgb(c), rows, MIN_CONTRAST, dark)))
}

/// A warning's text: egui's warning colour, guarded on `fills`.
pub(super) fn warn_text(fills: &[Rgb], dark: bool) -> Rgb {
    let warn = rgb(egui_visuals(dark).warn_fg_color);
    ensure_contrast(warn, fills, MIN_CONTRAST, dark)
}

/// An error's text, guarded on `fills`.
pub(super) fn error_text(fills: &[Rgb], dark: bool) -> Rgb {
    let error = if dark { ERROR_ON_DARK } else { ERROR_ON_LIGHT };
    ensure_contrast(error, fills, MIN_CONTRAST, dark)
}

/// A link's text: egui's link colour, guarded on `fills`.
pub(super) fn link_text(fills: &[Rgb], dark: bool) -> Rgb {
    let link = rgb(egui_visuals(dark).hyperlink_color);
    ensure_contrast(link, fills, MIN_CONTRAST, dark)
}

/// An armed link's text and underline in the terminal: the accent egui's
/// visuals give selected text, guarded on the `terminal`'s background.
pub(super) fn armed_link(terminal: Rgb, dark: bool) -> Rgb {
    let accent = rgb(egui_visuals(dark).selection.stroke.color);
    ensure_contrast(accent, &[terminal], MIN_CONTRAST, dark)
}

/// The highlighted row's fill and the text on it, which selected text takes
/// too: egui's selection blue and the colour egui draws on it. A fill within
/// [`MIN_SURFACE_GAP`] of one of `surfaces` moves in lightness, its hue kept, to
/// the nearest lightness clear of them all (on a tie, away from its text); the
/// text is then guarded on it.
pub(super) fn highlight(surfaces: &[Rgb], dark: bool) -> (Rgb, Rgb) {
    let sel = egui_visuals(dark).selection;
    let (blue, text) = (rgb(sel.bg_fill), rgb(sel.stroke.color));
    let clear = |c: &Rgb| stands_off(*c, surfaces, MIN_SURFACE_GAP);
    let fill = if clear(&blue) {
        blue
    } else {
        let lab = to_oklab(blue);
        let away = if dark {
            -HIGHLIGHT_STEP
        } else {
            HIGHLIGHT_STEP
        };
        (1..=200_u8)
            .flat_map(|k| [away, -away].map(|step| lab.l + step * f32::from(k)))
            .filter(|l| (0.0..=1.0).contains(l))
            .map(|l| fitted(l, lab, 1.0))
            .find(clear)
            // Unreachable: each surface rules out a band of lightness 0.03
            // wide, and a few of those cannot cover the whole range.
            .unwrap_or(blue)
    };
    (fill, ensure_contrast(text, &[fill], MIN_CONTRAST, dark))
}
