//! The colour helpers the chrome's modules share: mixing, WCAG contrast, the
//! guards that keep text readable on its fills and the conversions to egui's
//! `Color32`. A leaf: it imports nothing from `chrome`.

use egui::Color32;
use witty_config::Rgb;

/// Minimum WCAG contrast ratio of chrome text against the chrome fills.
pub(crate) const MIN_CONTRAST: f32 = 4.5;

/// The WCAG contrast a mark that is not text keeps against its background.
pub(super) const MIN_MARK_CONTRAST: f32 = 3.0;

/// Per channel `round(a + (b - a) * t)`: `a` moved the fraction `t` toward `b`.
#[must_use]
pub(super) fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let ch = |x: u8, y: u8| {
        let v = f32::from(x) + (f32::from(y) - f32::from(x)) * t;
        // Clamped to a byte, so the cast cannot truncate.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let b = v.round().clamp(0.0, 255.0) as u8;
        b
    };
    Rgb(ch(a.0, b.0), ch(a.1, b.1), ch(a.2, b.2))
}

pub(super) fn linear(v: u8) -> f32 {
    let s = f32::from(v) / 255.0;
    if s <= 0.03928 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

/// WCAG relative luminance.
fn luminance(c: Rgb) -> f32 {
    0.2126 * linear(c.0) + 0.7152 * linear(c.1) + 0.0722 * linear(c.2)
}

/// WCAG contrast ratio, 1.0 to 21.0.
pub(super) fn contrast(a: Rgb, b: Rgb) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// `color`, moved toward white (`dark` chrome) or black (light chrome) in
/// half-percent steps until its contrast against every fill is at least
/// `min`; unchanged when it already is.
///
/// A scheme's own colours do not always read on its chrome: solarized-dark's
/// bright black is its background, so the dim text would vanish. The guard
/// keeps the scheme's hue and moves as little as it can.
pub(super) fn ensure_contrast(color: Rgb, fills: &[Rgb], min: f32, dark: bool) -> Rgb {
    toward_extreme(color, dark, |c| {
        fills.iter().all(|&f| contrast(c, f) >= min)
    })
}

/// `color`, moved toward white (`dark` chrome) or black (light chrome) in
/// half-percent steps until it reads at least as strongly as `than` on every
/// fill; unchanged when it already does.
pub(super) fn outread(color: Rgb, than: Rgb, fills: &[Rgb], dark: bool) -> Rgb {
    toward_extreme(color, dark, |c| {
        fills.iter().all(|&f| contrast(c, f) >= contrast(than, f))
    })
}

/// `color` if `ok` holds for it, else the first half-percent step from it
/// toward white (`dark` chrome) or black (light chrome) for which `ok` holds;
/// the extreme itself when none does. Half-percent steps land close to the
/// floor: two colours guarded on the same fill (`text`, `card_dim`) then read
/// level instead of one a whole step stronger.
fn toward_extreme(color: Rgb, dark: bool, ok: impl Fn(Rgb) -> bool) -> Rgb {
    if ok(color) {
        return color;
    }
    let target = if dark {
        Rgb(255, 255, 255)
    } else {
        Rgb(0, 0, 0)
    };
    (1u8..=200)
        .map(|k| mix(color, target, f32::from(k) / 200.0))
        .find(|&c| ok(c))
        .unwrap_or(target)
}

/// De-emphasised text on `fills`: the scheme's bright black, guarded to
/// [`MIN_CONTRAST`], when it reads weaker than `text` on `bar`. Where it reads
/// stronger (solarized-light's bright black is its darkest colour), `text`
/// moved toward `bg` in 1% steps as far as [`MIN_CONTRAST`] on every fill
/// allows: the faintest readable colour on that line, so the step down from
/// `text` is as large as the floor permits.
pub(super) fn dim_text(
    bright_black: Rgb,
    text: Rgb,
    (bar, bg): (Rgb, Rgb),
    fills: &[Rgb],
    dark: bool,
) -> Rgb {
    if contrast(bright_black, bar) <= contrast(text, bar) {
        return ensure_contrast(bright_black, fills, MIN_CONTRAST, dark);
    }
    let ok = |c: Rgb| fills.iter().all(|&f| contrast(c, f) >= MIN_CONTRAST);
    (1u8..=100)
        .map(|k| mix(text, bg, f32::from(k) / 100.0))
        .take_while(|&c| ok(c))
        .last()
        .unwrap_or(text)
}

/// A scheme colour as egui's.
pub(crate) fn color32(c: Rgb) -> Color32 {
    Color32::from_rgb(c.0, c.1, c.2)
}

/// An egui colour as a scheme's (alpha ignored).
pub(super) fn rgb(c: Color32) -> Rgb {
    Rgb(c.r(), c.g(), c.b())
}

/// The least contrast between a hovered or framed fill and the surface under it: the quietest
/// step in the bundled schemes (ayu-dark's) measures 1.105, and it shows.
#[cfg(test)]
pub(crate) const MIN_FILL_STEP: f32 = 1.10;

/// [`contrast`] of two egui colours (alpha ignored).
pub(crate) fn contrast32(a: Color32, b: Color32) -> f32 {
    contrast(rgb(a), rgb(b))
}
