//! The colours that sit off the role table: the scope pill's fill and text,
//! and the hint badges' and pill's fills.

use egui::Visuals;
use jetty_config::Rgb;

use super::super::contrast::{MIN_CONTRAST, contrast, ensure_contrast, mix, rgb};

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
/// The lit border steps from `bar` toward the accent egui's visuals give selected text, as
/// [`link_colors`] does; the lit and pill fills toward the saturated blue egui fills a selection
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
