//! The accent, and the gamut fit that paints it and every role at an exact
//! `OKLab` lightness.

use jetty_config::Rgb;

use super::super::contrast::{MIN_CONTRAST, contrast};
use super::super::oklab::{Oklab, from_oklab, in_gamut, lightness, to_oklab};
use super::{MIN_SURFACE_GAP, SLACK};

/// The colour at lightness `l` with `chroma` of `base`'s hue and chroma, the
/// chroma reduced until it is an sRGB colour, so the lightness is kept.
pub(crate) fn fitted(l: f32, base: Oklab, chroma: f32) -> Rgb {
    let at = |k: f32| Oklab {
        l,
        a: base.a * k,
        b: base.b * k,
    };
    if in_gamut(at(chroma)) {
        return from_oklab(at(chroma));
    }
    let (mut lo, mut hi) = (0.0, chroma);
    for _ in 0..12 {
        let mid = f32::midpoint(lo, hi);
        if in_gamut(at(mid)) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    from_oklab(at(lo))
}

/// Whether `c` is at least `gap` in `OKLab` lightness from every one of
/// `surfaces`.
pub(crate) fn stands_off(c: Rgb, surfaces: &[Rgb], gap: f32) -> bool {
    let l = lightness(c);
    surfaces.iter().all(|&s| (l - lightness(s)).abs() >= gap)
}

/// The accent and the text on it: the scheme's blue (`blues[0]`, else
/// `blues[1]` where only it carries white or black text at
/// [`MIN_CONTRAST`]), moved in lightness, its chroma kept, until white or
/// black text on it (whichever reads better) reaches [`MIN_CONTRAST`] and it
/// keeps [`MIN_SURFACE_GAP`] from every one of `surfaces` it is drawn on.
pub(crate) fn accent(blues: [Rgb; 2], surfaces: &[Rgb]) -> (Rgb, Rgb) {
    let (white, black) = (Rgb(255, 255, 255), Rgb(0, 0, 0));
    let reads = |c: Rgb| contrast(c, white).max(contrast(c, black)) >= MIN_CONTRAST;
    let blue = if reads(blues[0]) || !reads(blues[1]) {
        blues[0]
    } else {
        blues[1]
    };
    let lab = to_oklab(blue);
    let mut texts = [white, black];
    if contrast(blue, black) > contrast(blue, white) {
        texts.reverse();
    }
    for text in texts {
        // Away from the text: darker under white, lighter under black.
        let away = if text == white { -1.0 } else { 1.0 };
        for k in 0..=200_u8 {
            let l = lab.l + away * f32::from(k) * 0.005;
            if !(0.0..=1.0).contains(&l) {
                break;
            }
            let c = fitted(l, lab, 1.0);
            if contrast(text, c) >= MIN_CONTRAST && stands_off(c, surfaces, MIN_SURFACE_GAP + SLACK)
            {
                return (c, text);
            }
        }
    }
    // Unreachable in practice: black under white text always reads and is a
    // gap from any surface not near black, and white under black likewise.
    (black, white)
}
